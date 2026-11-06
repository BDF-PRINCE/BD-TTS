"""Plain data plus the virtual item models.

Caption cues are built from the same measured manifest windows the Rust app
writes. A QAbstractListModel and a QStyledItemDelegate render them, so a
thousand-cue transcript still has no per-row widgets and scrolls at native
speed.
"""

from __future__ import annotations

import bisect
import json
import re
import uuid
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Any, Iterable

from PySide6.QtCore import QAbstractListModel, QAbstractTableModel, QModelIndex, Qt, Signal
from PySide6.QtGui import QColor

from . import theme
from .paths import latest_manifest_path

# ---------------------------------------------------------------------------
# Caption timing


@dataclass(slots=True)
class Chunk:
    text: str
    start_s: float
    end_s: float
    paragraph_end: bool


@dataclass(slots=True)
class ManifestSnapshot:
    path: Path
    audio: Path
    text: str
    voice: str
    speed: float
    duration_s: float
    created: str
    chunks: list[Chunk]

    def raw_text(self) -> str:
        if self.text.strip():
            return self.text
        return " ".join(chunk.text for chunk in self.chunks)


@dataclass(frozen=True, slots=True)
class Cue:
    start_ms: int
    end_ms: int
    text: str


@dataclass(frozen=True, slots=True)
class CueSettings:
    max_line_chars: int = 42
    max_lines: int = 2
    min_cue_ms: int = 1_000
    split_at_sentences: bool = True
    offset_ms: int = 0


@dataclass(slots=True)
class CueWord:
    text: str
    start_ms: int
    end_ms: int
    sentence_end: bool
    paragraph_end: bool


def ends_sentence(word: str) -> bool:
    return word.rstrip("\"'\u201d\u2019)]").endswith((".", "!", "?", "\u2026"))


def chunk_words(chunk: Chunk) -> list[CueWord]:
    parts = chunk.text.split()
    if not parts:
        return []
    weights = [len(word) + 1 for word in parts]
    total = max(sum(weights), 1)
    start_ms = max(round(chunk.start_s * 1000), 0)
    end_ms = max(round(chunk.end_s * 1000), 0)
    span = max(end_ms - start_ms, len(parts))
    out: list[CueWord] = []
    consumed = 0
    for index, (word, weight) in enumerate(zip(parts, weights)):
        before = consumed
        consumed += weight
        word_start = start_ms + int(span * before / total)
        if index == len(parts) - 1:
            word_end = end_ms
        else:
            word_end = start_ms + int(span * consumed / total)
        word_end = max(word_end, word_start + 1)
        out.append(
            CueWord(
                text=word,
                start_ms=word_start,
                end_ms=word_end,
                sentence_end=ends_sentence(word),
                paragraph_end=chunk.paragraph_end and index == len(parts) - 1,
            )
        )
    return out


def _greedy_lines(text: str, max_chars: int) -> list[str]:
    lines: list[str] = []
    current = ""
    for word in text.split():
        if not current:
            current = word
        elif len(current) + 1 + len(word) <= max_chars:
            current += " " + word
        else:
            lines.append(current)
            current = word
    if current:
        lines.append(current)
    return lines


def lines_needed(text: str, max_chars: int) -> int:
    return len(_greedy_lines(text, max_chars))


def wrap_text(text: str, max_chars: int, max_lines: int) -> str:
    lines = _greedy_lines(text, max_chars)
    if len(lines) > max_lines:
        tail = " ".join(lines[max_lines - 1 :])
        lines = lines[: max_lines - 1] + [tail]
    return "\n".join(lines)


def build_cues(words: list[CueWord], audio_ms: int, settings: CueSettings) -> list[Cue]:
    limit = max(audio_ms, 1)
    cues: list[Cue] = []
    index = 0
    while index < len(words):
        take = 1
        candidate = words[index].text
        while index + take < len(words):
            previous = words[index + take - 1]
            if previous.paragraph_end or (settings.split_at_sentences and previous.sentence_end):
                break
            following = words[index + take]
            if following.start_ms - previous.end_ms > 400:
                break
            longer = f"{candidate} {following.text}"
            if lines_needed(longer, settings.max_line_chars) > settings.max_lines:
                break
            candidate = longer
            take += 1
            if following.paragraph_end or (settings.split_at_sentences and following.sentence_end):
                break
        group = words[index : index + take]
        start = group[0].start_ms
        end = max(group[-1].end_ms, start + 1)
        cues.append(Cue(start, min(end, limit), wrap_text(candidate, settings.max_line_chars, settings.max_lines)))
        index += take

    for position, cue in enumerate(cues):
        ceiling = cues[position + 1].start_ms if position + 1 < len(cues) else limit
        ceiling = min(ceiling, limit)
        if cue.end_ms - cue.start_ms < settings.min_cue_ms:
            widened = min(cue.start_ms + settings.min_cue_ms, ceiling)
            cues[position] = replace(cue, end_ms=max(widened, cue.start_ms + 1))

    for position in range(len(cues) - 1):
        cue = cues[position]
        following = cues[position + 1]
        if cue.end_ms > following.start_ms:
            cues[position] = replace(cue, end_ms=following.start_ms)
        if cues[position].end_ms <= cue.start_ms:
            cues[position] = replace(cue, end_ms=cue.start_ms + 1)

    cues = [cue for cue in cues if cue.text.strip() and cue.end_ms > cue.start_ms]
    if settings.offset_ms:
        if settings.offset_ms > 0:
            delta = settings.offset_ms
            cues = [replace(cue, start_ms=cue.start_ms + delta, end_ms=cue.end_ms + delta) for cue in cues]
        else:
            earliest = min((cue.start_ms for cue in cues), default=0)
            delta = min(abs(settings.offset_ms), earliest)
            cues = [replace(cue, start_ms=cue.start_ms - delta, end_ms=cue.end_ms - delta) for cue in cues]
    return cues


def manifest_cues(snapshot: ManifestSnapshot, settings: CueSettings | None = None) -> list[Cue]:
    settings = settings or CueSettings()
    words: list[CueWord] = []
    for chunk in snapshot.chunks:
        words.extend(chunk_words(chunk))
    return build_cues(words, max(round(snapshot.duration_s * 1000), 0), settings)


def load_manifest(path: Path) -> ManifestSnapshot:
    data = json.loads(path.read_text(encoding="utf-8"))
    version = int(data.get("version", 0))
    if version not in (1, 2):
        raise ValueError(f"Unsupported manifest version {version}.")
    chunks: list[Chunk] = []
    for raw in data.get("chunks", []):
        if not isinstance(raw, dict):
            continue
        chunks.append(
            Chunk(
                text=str(raw.get("text", "")),
                start_s=float(raw.get("start_s", 0.0)),
                end_s=float(raw.get("end_s", 0.0)),
                paragraph_end=bool(raw.get("paragraph_end", False)),
            )
        )
    audio = Path(str(data["audio"]))
    if not audio.is_absolute():
        audio = (path.parent / audio).resolve()
    return ManifestSnapshot(
        path=path,
        audio=audio,
        text=str(data.get("text", "") or ""),
        voice=str(data.get("voice", "") or ""),
        speed=float(data.get("speed", 1.0) or 1.0),
        duration_s=float(data.get("duration_s", 0.0) or 0.0),
        created=str(data.get("created", "")),
        chunks=chunks,
    )


def load_latest_manifest() -> ManifestSnapshot | None:
    path = latest_manifest_path()
    if path is None:
        return None
    return load_manifest(path)


def format_clock(seconds: float) -> str:
    if not seconds or seconds < 0 or seconds != seconds:
        seconds = 0
    total = int(round(seconds))
    hours, remainder = divmod(total, 3600)
    minutes, secs = divmod(remainder, 60)
    if hours:
        return f"{hours}:{minutes:02d}:{secs:02d}"
    return f"{minutes:02d}:{secs:02d}"


def format_timecode(ms: int, comma: bool = True) -> str:
    ms = max(int(ms), 0)
    hours, remainder = divmod(ms, 3_600_000)
    minutes, remainder = divmod(remainder, 60_000)
    seconds, millis = divmod(remainder, 1_000)
    separator = "," if comma else "."
    return f"{hours:02d}:{minutes:02d}:{seconds:02d}{separator}{millis:03d}"


_TIMECODE = re.compile(r"^\s*(?:(\d+):)?(?:(\d+):)?(\d+)(?:[,.](\d{1,3}))?\s*$")


def parse_timecode(value: str) -> int | None:
    match = _TIMECODE.match(value)
    if not match:
        return None
    first, second, third, fraction = match.groups()
    if first is not None and second is not None:
        hours, minutes, seconds = int(first), int(second), int(third)
    elif first is not None:
        hours, minutes, seconds = 0, int(first), int(third)
    else:
        hours, minutes, seconds = 0, 0, int(third)
    if minutes > 59 or seconds > 59:
        return None
    millis = int((fraction or "0").ljust(3, "0")[:3])
    return ((hours * 60 + minutes) * 60 + seconds) * 1000 + millis


def short_group_label(group: str) -> str:
    """Compact voice-family names so narrow combos stay readable."""
    return {
        "American Female": "US Female",
        "American Male": "US Male",
        "British Female": "UK Female",
        "British Male": "UK Male",
    }.get(group, group)


def srt_document(cues: Iterable[Cue]) -> str:
    blocks = []
    for number, cue in enumerate(cues, 1):
        blocks.append(
            f"{number}\n{format_timecode(cue.start_ms)} --> {format_timecode(cue.end_ms)}\n{cue.text}\n"
        )
    return "\n".join(blocks)


# ---------------------------------------------------------------------------
# Caption list model

TEXT_ROLE = int(Qt.ItemDataRole.UserRole) + 1
START_ROLE = int(Qt.ItemDataRole.UserRole) + 2
END_ROLE = int(Qt.ItemDataRole.UserRole) + 3


class CaptionListModel(QAbstractListModel):
    edited = Signal()

    def __init__(self, cues: list[Cue] | None = None, parent=None) -> None:
        super().__init__(parent)
        self._cues: list[Cue] = list(cues or [])
        self._starts = [cue.start_ms for cue in self._cues]

    def rowCount(self, parent: QModelIndex = QModelIndex()) -> int:  # noqa: N802, B008
        return 0 if parent.isValid() else len(self._cues)

    def data(self, index: QModelIndex, role: int = int(Qt.ItemDataRole.DisplayRole)):  # noqa: N802
        if not index.isValid() or not 0 <= index.row() < len(self._cues):
            return None
        cue = self._cues[index.row()]
        if role == int(Qt.ItemDataRole.DisplayRole):
            return cue.text
        if role == int(Qt.ItemDataRole.EditRole):
            return cue.text
        if role == TEXT_ROLE:
            return cue.text
        if role == START_ROLE:
            return cue.start_ms
        if role == END_ROLE:
            return cue.end_ms
        if role == int(Qt.ItemDataRole.ToolTipRole):
            return f"{format_timecode(cue.start_ms)} → {format_timecode(cue.end_ms)}\n{cue.text}"
        return None

    def setData(self, index: QModelIndex, value: Any, role: int = int(Qt.ItemDataRole.EditRole)) -> bool:  # noqa: N802
        if not index.isValid() or not 0 <= index.row() < len(self._cues):
            return False
        cue = self._cues[index.row()]
        if role == int(Qt.ItemDataRole.EditRole):
            text = str(value).strip()
            if not text:
                return False
            self._cues[index.row()] = replace(cue, text=text)
        elif role == START_ROLE:
            start = parse_timecode(str(value)) if isinstance(value, str) else int(value)
            if start is None or start >= cue.end_ms:
                return False
            self._cues[index.row()] = replace(cue, start_ms=max(start, 0))
        elif role == END_ROLE:
            end = parse_timecode(str(value)) if isinstance(value, str) else int(value)
            if end is None or end <= cue.start_ms:
                return False
            self._cues[index.row()] = replace(cue, end_ms=end)
        else:
            return False
        self._starts = [item.start_ms for item in self._cues]
        self.dataChanged.emit(index, index, [role])
        self.edited.emit()
        return True

    def flags(self, index: QModelIndex):  # noqa: N802
        if not index.isValid():
            return Qt.ItemFlag.NoItemFlags
        return (
            Qt.ItemFlag.ItemIsEnabled
            | Qt.ItemFlag.ItemIsSelectable
            | Qt.ItemFlag.ItemIsEditable
        )

    def cues(self) -> list[Cue]:
        return list(self._cues)

    def cue(self, row: int) -> Cue | None:
        if 0 <= row < len(self._cues):
            return self._cues[row]
        return None

    def cue_index_at(self, ms: int) -> int:
        if not self._starts:
            return -1
        position = bisect.bisect_right(self._starts, ms) - 1
        if position < 0:
            return 0
        if self._cues[position].end_ms < ms and position + 1 < len(self._cues):
            return position + 1
        return position

    def update_cue(self, row: int, start_ms: int, end_ms: int, text: str) -> bool:
        """Commits one inline edit as a unit, so moving both edges works."""
        if not 0 <= row < len(self._cues):
            return False
        if end_ms <= start_ms or not text.strip():
            return False
        index = self.index(row, 0)
        self._cues[row] = Cue(max(start_ms, 0), end_ms, text.strip())
        self._starts = [cue.start_ms for cue in self._cues]
        self.dataChanged.emit(index, index, [TEXT_ROLE, START_ROLE, END_ROLE])
        self.edited.emit()
        return True

    def set_cues(self, cues: list[Cue]) -> None:
        self.beginResetModel()
        self._cues = list(cues)
        self._starts = [cue.start_ms for cue in self._cues]
        self.endResetModel()

    def remove_rows(self, rows: Iterable[int]) -> None:
        for row in sorted(set(rows), reverse=True):
            if 0 <= row < len(self._cues):
                self.beginRemoveRows(QModelIndex(), row, row)
                self._cues.pop(row)
                self.endRemoveRows()
        self._starts = [cue.start_ms for cue in self._cues]


# ---------------------------------------------------------------------------
# Production queue


@dataclass(slots=True)
class QueueJob:
    text: str
    model_id: str
    model_label: str
    voice: str
    folder: Path
    status: str = "Queued"
    attempts: int = 0
    output: str = ""
    error: str = ""
    id: str = ""

    def __post_init__(self) -> None:
        if not self.id:
            self.id = uuid.uuid4().hex[:12]

    @property
    def title(self) -> str:
        line = " ".join(self.text.split())
        return line if len(line) <= 110 else line[:107] + "…"


QUEUE_COLUMNS = ("SCRIPT", "VOICE", "STATUS", "TRY", "OUTPUT")


class QueueTableModel(QAbstractTableModel):
    counts_changed = Signal()

    def __init__(self, parent=None) -> None:
        super().__init__(parent)
        self.jobs: list[QueueJob] = []

    def rowCount(self, parent: QModelIndex = QModelIndex()) -> int:  # noqa: N802, B008
        return 0 if parent.isValid() else len(self.jobs)

    def columnCount(self, parent: QModelIndex = QModelIndex()) -> int:  # noqa: N802, B008
        return 0 if parent.isValid() else len(QUEUE_COLUMNS)

    def headerData(self, section: int, orientation: Qt.Orientation, role: int = int(Qt.ItemDataRole.DisplayRole)):  # noqa: N802
        if role == int(Qt.ItemDataRole.DisplayRole) and orientation == Qt.Orientation.Horizontal:
            return QUEUE_COLUMNS[section] if 0 <= section < len(QUEUE_COLUMNS) else None
        return None

    def data(self, index: QModelIndex, role: int = int(Qt.ItemDataRole.DisplayRole)):  # noqa: N802
        if not index.isValid() or not 0 <= index.row() < len(self.jobs):
            return None
        job = self.jobs[index.row()]
        column = index.column()
        if role == int(Qt.ItemDataRole.DisplayRole):
            if column == 0:
                return job.title
            if column == 1:
                return job.voice
            if column == 2:
                return job.status
            if column == 3:
                return str(job.attempts)
            if column == 4:
                return Path(job.output).name if job.output else (job.error or "—")
        if role == int(Qt.ItemDataRole.ToolTipRole):
            if column == 0:
                return job.text
            if column == 4:
                return job.output or job.error
        if role == int(Qt.ItemDataRole.ForegroundRole):
            if column == 2:
                return {
                    "Done": QColor(theme.TOKENS["green"]),
                    "Failed": QColor(theme.TOKENS["red"]),
                    "Running": QColor(theme.TOKENS["yellow"]),
                    "Paused": QColor(theme.TOKENS["yellow"]),
                }.get(job.status)
            if column == 4 and job.error:
                return QColor(theme.TOKENS["red"])
        if role == int(Qt.ItemDataRole.TextAlignmentRole) and column == 3:
            return int(Qt.AlignmentFlag.AlignCenter)
        return None

    def add_jobs(self, scripts: Iterable[str], model_id: str, model_label: str, voice: str, folder: Path) -> int:
        rows = [text.strip() for text in scripts if text.strip()]
        if not rows:
            return 0
        start = len(self.jobs)
        self.beginInsertRows(QModelIndex(), start, start + len(rows) - 1)
        for text in rows:
            self.jobs.append(QueueJob(text=text, model_id=model_id, model_label=model_label, voice=voice, folder=folder))
        self.endInsertRows()
        self.counts_changed.emit()
        return len(rows)

    def set_status(self, row: int, status: str, output: str = "", error: str = "", increment_try: bool = False) -> None:
        if not 0 <= row < len(self.jobs):
            return
        job = self.jobs[row]
        job.status = status
        if output:
            job.output = output
        job.error = error
        if increment_try:
            job.attempts += 1
        left = self.index(row, 0)
        right = self.index(row, len(QUEUE_COLUMNS) - 1)
        self.dataChanged.emit(left, right)
        self.counts_changed.emit()

    def next_queued(self) -> int:
        for row, job in enumerate(self.jobs):
            if job.status == "Queued":
                return row
        return -1

    def remove_rows(self, rows: Iterable[int]) -> int:
        removed = 0
        for row in sorted(set(rows), reverse=True):
            if 0 <= row < len(self.jobs) and self.jobs[row].status != "Running":
                self.beginRemoveRows(QModelIndex(), row, row)
                self.jobs.pop(row)
                self.endRemoveRows()
                removed += 1
        if removed:
            self.counts_changed.emit()
        return removed

    def clear_finished(self) -> None:
        keep = [job for job in self.jobs if job.status not in ("Done", "Failed", "Paused")]
        if len(keep) == len(self.jobs):
            return
        self.beginResetModel()
        self.jobs = keep
        self.endResetModel()
        self.counts_changed.emit()

    def counts(self) -> dict[str, int]:
        counts = {key: 0 for key in ("Queued", "Running", "Done", "Failed", "Paused")}
        for job in self.jobs:
            counts[job.status] = counts.get(job.status, 0) + 1
        return counts


# ---------------------------------------------------------------------------
# Benchmark history

BENCHMARK_COLUMNS = ("RUN", "VOICE", "CHARS", "CHUNKS", "AUDIO", "SYNTH", "REALTIME", "WHEN")


class BenchmarkTableModel(QAbstractTableModel):
    def __init__(self, runs: list[dict[str, Any]] | None = None, parent=None) -> None:
        super().__init__(parent)
        self.runs: list[dict[str, Any]] = list(runs or [])

    def rowCount(self, parent: QModelIndex = QModelIndex()) -> int:  # noqa: N802, B008
        return 0 if parent.isValid() else len(self.runs)

    def columnCount(self, parent: QModelIndex = QModelIndex()) -> int:  # noqa: N802, B008
        return 0 if parent.isValid() else len(BENCHMARK_COLUMNS)

    def headerData(self, section: int, orientation: Qt.Orientation, role: int = int(Qt.ItemDataRole.DisplayRole)):  # noqa: N802
        if role == int(Qt.ItemDataRole.DisplayRole) and orientation == Qt.Orientation.Horizontal:
            return BENCHMARK_COLUMNS[section] if 0 <= section < len(BENCHMARK_COLUMNS) else None
        return None

    def data(self, index: QModelIndex, role: int = int(Qt.ItemDataRole.DisplayRole)):  # noqa: N802
        if not index.isValid() or not 0 <= index.row() < len(self.runs):
            return None
        run = self.runs[index.row()]
        column = index.column()
        if role == int(Qt.ItemDataRole.DisplayRole):
            if column == 0:
                return f"Run {len(self.runs) - index.row():02d}"
            if column == 1:
                return str(run.get("voice", "—"))
            if column == 2:
                return f"{int(run.get('chars', 0)):,}"
            if column == 3:
                return str(run.get("chunks", 0))
            if column == 4:
                return format_clock(float(run.get("audio_seconds", 0.0)))
            if column == 5:
                return f"{float(run.get('generation_seconds', 0.0)):.1f}s"
            if column == 6:
                return f"{float(run.get('realtime_factor', 0.0)):.2f}×"
            if column == 7:
                return str(run.get("when", "—"))
        if role == int(Qt.ItemDataRole.TextAlignmentRole) and column >= 2:
            return int(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        if role == int(Qt.ItemDataRole.ToolTipRole):
            return str(run.get("configuration", ""))
        return None

    def set_runs(self, runs: list[dict[str, Any]]) -> None:
        self.beginResetModel()
        self.runs = list(runs)
        self.endResetModel()

    def add_run(self, run: dict[str, Any], limit: int = 50) -> None:
        self.beginInsertRows(QModelIndex(), 0, 0)
        self.runs.insert(0, run)
        self.endInsertRows()
        if len(self.runs) > limit:
            self.beginRemoveRows(QModelIndex(), limit, len(self.runs) - 1)
            del self.runs[limit:]
            self.endRemoveRows()


# ---------------------------------------------------------------------------
# Helper


def load_benchmark_runs(path: Path) -> list[dict[str, Any]]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    if not isinstance(data, list):
        return []
    return [item for item in data if isinstance(item, dict)]
