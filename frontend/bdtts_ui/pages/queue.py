"""Production Queue: add scripts, run them sequentially off the GUI thread."""

from __future__ import annotations

from pathlib import Path
from typing import Any, Iterable

from PySide6.QtCore import QModelIndex, QTimer, QUrl, Qt, Signal
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (
    QAbstractItemView,
    QComboBox,
    QFileDialog,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QPushButton,
    QSizePolicy,
    QTableView,
    QVBoxLayout,
    QWidget,
)

from .. import paths
from ..models import QueueTableModel, short_group_label
from ..theme import IconCache
from ..widgets import Card, IconButton, PageHeader, text_label


def _field(label: str, widget: QWidget, parent: QWidget) -> QWidget:
    holder = QWidget(parent)
    column = QVBoxLayout(holder)
    column.setContentsMargins(0, 0, 0, 0)
    column.setSpacing(5)
    column.addWidget(text_label(label.upper(), "FieldLabel"))
    column.addWidget(widget)
    return holder


class ProductionQueuePage(QWidget):
    run_requested = Signal(dict, int, str)
    cancel_requested = Signal()

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._models_by_id: dict[str, dict[str, Any]] = {}
        self._defaults: dict[str, Any] = {}
        self._running = False
        self._active_row = -1
        self._pause_after_cancel = False
        self._folder_was_edited = False

        root = QVBoxLayout(self)
        root.setContentsMargins(16, 16, 16, 8)
        root.setSpacing(8)
        self.header = PageHeader(
            "Production Queue",
            "Queue scripts once; each export starts only after the previous one has finished.",
        )
        self.queue_badge = text_label("0 queued", "CueCount")
        self.header.add_action(self.queue_badge)
        root.addWidget(self.header)

        self.add_card = Card(
            "Add scripts",
            "Separate jobs with a blank line. Each block becomes one queue item.",
            self,
        )
        editor_row = QHBoxLayout()
        editor_row.setContentsMargins(0, 0, 0, 0)
        editor_row.setSpacing(16)
        self.text_edit = QPlainTextEdit()
        self.text_edit.setPlaceholderText(
            "Paste a batch of scripts here.\n\n"
            "A blank line separates one job from the next."
        )
        self.text_edit.setMinimumHeight(112)
        editor_row.addWidget(self.text_edit, 3)

        settings = QVBoxLayout()
        settings.setContentsMargins(0, 0, 0, 0)
        settings.setSpacing(8)
        self.model_combo = QComboBox()
        self.model_combo.setMinimumContentsLength(10)
        self.model_combo.setMinimumWidth(0)
        self.model_combo.setSizePolicy(self.model_combo.sizePolicy().horizontalPolicy(), self.model_combo.sizePolicy().verticalPolicy())
        self.model_combo.setSizeAdjustPolicy(QComboBox.SizeAdjustPolicy.AdjustToMinimumContentsLengthWithIcon)
        self.model_combo.currentIndexChanged.connect(self._populate_voices)
        self.voice_combo = QComboBox()
        self.voice_combo.setMinimumContentsLength(10)
        self.voice_combo.setMinimumWidth(0)
        settings.addWidget(_field("Model", self.model_combo, self))
        settings.addWidget(_field("Voice", self.voice_combo, self))
        folder_widget = QWidget(self)
        folder_row = QHBoxLayout(folder_widget)
        folder_row.setContentsMargins(0, 0, 0, 0)
        folder_row.setSpacing(6)
        self.folder_edit = QLineEdit()
        self.folder_edit.setPlaceholderText("Output folder")
        self.folder_edit.textEdited.connect(self._mark_folder_edited)
        folder_button = IconButton("folder", "Choose the queue output folder", size=16, button_size=32)
        folder_button.clicked.connect(self._browse_folder)
        folder_row.addWidget(self.folder_edit, 1)
        folder_row.addWidget(folder_button)
        settings.addWidget(_field("Export folder", folder_widget, self))
        settings.addStretch(1)
        self.add_button = QPushButton("Add to queue")
        self.add_button.setProperty("variant", "primary")
        self.add_button.setIcon(IconCache.icon("plus", "#11111b", 15))
        self.add_button.setEnabled(False)
        self.add_button.clicked.connect(self._add_scripts)
        settings.addWidget(self.add_button)
        editor_row.addLayout(settings, 2)
        self.add_card.body.addLayout(editor_row)
        self.add_card.enforce_content_minimum()
        self.add_card.setSizePolicy(
            QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Fixed
        )
        root.addWidget(self.add_card)

        self.queue_card = Card(
            "Queue",
            "The engine handles one job at a time; completed files keep their own manifests.",
            self,
        )
        self.start_button = QPushButton("Start queue")
        self.start_button.setProperty("variant", "primary")
        self.start_button.setIcon(IconCache.icon("play", "#11111b", 14))
        self.start_button.clicked.connect(self.start_queue)
        self.pause_button = QPushButton("Pause")
        self.pause_button.setIcon(IconCache.icon("pause", None, 14))
        self.pause_button.setEnabled(False)
        self.pause_button.clicked.connect(self.pause_queue)
        self.remove_button = QPushButton("Remove")
        self.remove_button.setProperty("variant", "ghost")
        self.remove_button.setToolTip("Remove the selected jobs")
        self.remove_button.clicked.connect(self._remove_selected)
        self.clear_button = QPushButton("Clear")
        self.clear_button.setProperty("variant", "ghost")
        self.clear_button.setToolTip("Remove every finished, failed or paused job")
        self.clear_button.clicked.connect(self._clear_finished)
        self.queue_card.add_action(self.start_button)
        self.queue_card.add_action(self.pause_button)
        self.queue_card.add_action(self.remove_button)
        self.queue_card.add_action(self.clear_button)

        self.model = QueueTableModel(self)
        self.model.counts_changed.connect(self._update_counts)
        self.table = QTableView()
        self.table.setModel(self.model)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.setShowGrid(False)
        self.table.setAlternatingRowColors(False)
        self.table.verticalHeader().setVisible(False)
        self.table.verticalHeader().setDefaultSectionSize(42)
        header = self.table.horizontalHeader()
        header.setStretchLastSection(False)
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        header.setSectionResizeMode(1, QHeaderView.ResizeMode.Fixed)
        header.setSectionResizeMode(2, QHeaderView.ResizeMode.Fixed)
        header.setSectionResizeMode(3, QHeaderView.ResizeMode.Fixed)
        header.setSectionResizeMode(4, QHeaderView.ResizeMode.Fixed)
        header.resizeSection(1, 112)
        header.resizeSection(2, 94)
        header.resizeSection(3, 58)
        header.resizeSection(4, 190)
        self.table.setMinimumHeight(100)
        self.queue_card.add_body(self.table, 1)
        self.empty_label = text_label("The queue is empty. Add scripts above to begin.", "EmptyState")
        self.empty_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.queue_card.body.addWidget(self.empty_label)
        root.addWidget(self.queue_card, 1)

        self._update_buttons()
        self._update_counts()

    # -- catalogue ---------------------------------------------------------

    def resizeEvent(self, event) -> None:  # noqa: N802
        super().resizeEvent(event)
        QTimer.singleShot(0, self._fit_queue_card)

    def showEvent(self, event) -> None:  # noqa: N802
        super().showEvent(event)
        QTimer.singleShot(0, self._fit_queue_card)

    def _fit_queue_card(self) -> None:
        """Cap the stretchable table card to the page's remaining height.

        Without this, the fixed Add scripts form and the table's preferred height
        can sum above a compact page, causing the two cards to overlap. The table
        is allowed to take all spare height back when the window grows.
        """
        if self.height() < 100:
            return
        margins = self.layout().contentsMargins()
        header_height = max(self.header.height(), self.header.sizeHint().height())
        add_height = max(
            self.add_card.minimumSizeHint().height(),
            self.add_card.sizeHint().height(),
        )
        target = (
            self.height()
            - margins.top()
            - margins.bottom()
            - header_height
            - (2 * self.layout().spacing())
            - add_height
        )
        target = max(target, self.queue_card.minimumSizeHint().height())
        if target > 0 and self.queue_card.maximumHeight() != target:
            self.queue_card.setMaximumHeight(target)

    def set_catalog(self, hello: dict[str, Any]) -> None:
        self._defaults = dict(hello.get("defaults") or {})
        self._models_by_id = {
            str(model.get("id", "")): model
            for model in hello.get("models", [])
            if isinstance(model, dict)
        }
        previous_model = self.model_combo.currentData()
        previous_voice = self.voice_combo.currentData()
        self.model_combo.blockSignals(True)
        self.model_combo.clear()
        for model in hello.get("models", []):
            if isinstance(model, dict):
                self.model_combo.addItem(str(model.get("display", "Kokoro")), model.get("id"))
        self.model_combo.blockSignals(False)
        self.model_combo.setCurrentIndex(
            max(self.model_combo.findData(previous_model), 0) if self.model_combo.count() else -1
        )
        self._populate_voices(preferred=previous_voice)
        default_folder = str(hello.get("export_dir") or paths.export_dir())
        if not self._folder_was_edited or not self.folder_edit.text().strip():
            self.folder_edit.setText(default_folder)
        if not hello.get("models"):
            self.model_combo.addItem("No Kokoro model found", None)
            self.voice_combo.addItem("Install a model to continue", None)
            self.add_button.setEnabled(False)
            self.start_button.setEnabled(False)
            self.queue_badge.setText("No model")
            self.queue_badge.setProperty("tone", "error")
        else:
            self.add_button.setEnabled(True)
        self._update_buttons()

    def update_models(self, models: list[dict[str, Any]]) -> None:
        self.set_catalog({"models": models, "defaults": self._defaults, "export_dir": self.folder_edit.text()})

    def _populate_voices(self, _index=None, preferred: str | None = None) -> None:
        model = self._models_by_id.get(str(self.model_combo.currentData() or ""))
        previous = preferred or self.voice_combo.currentData()
        self.voice_combo.clear()
        if model is None:
            self.voice_combo.addItem("Choose a model first", None)
            return
        for voice in model.get("voices", []):
            if not isinstance(voice, dict):
                continue
            label = str(voice.get("label", voice.get("id", "Voice")))
            group = str(voice.get("group", ""))
            short_group = short_group_label(group)
            self.voice_combo.addItem(f"{short_group} · {label}" if short_group else label, voice.get("id"))
        index = self.voice_combo.findData(previous or self._defaults.get("voice"))
        self.voice_combo.setCurrentIndex(max(index, 0))

    def _mark_folder_edited(self, _text: str) -> None:
        self._folder_was_edited = True

    def _browse_folder(self) -> None:
        chosen = QFileDialog.getExistingDirectory(
            self,
            "Choose the queue output folder",
            self.folder_edit.text().strip() or str(paths.export_dir()),
        )
        if chosen:
            self._folder_was_edited = True
            self.folder_edit.setText(chosen)

    # -- queue editing -----------------------------------------------------

    def _add_scripts(self) -> None:
        raw = self.text_edit.toPlainText().strip()
        if not raw:
            self.queue_badge.setText("Nothing to add")
            QTimer.singleShot(1_800, self._update_counts)
            return
        blocks = [block.strip() for block in raw.replace("\r\n", "\n").split("\n\n")]
        blocks = [block for block in blocks if block]
        model_id = self.model_combo.currentData()
        model = self._models_by_id.get(str(model_id or ""))
        if model is None or not model_id:
            self.queue_badge.setText("No model available")
            return
        voice = self.voice_combo.currentData()
        if not voice:
            self.queue_badge.setText("Choose a voice")
            return
        folder = Path(self.folder_edit.text().strip() or paths.export_dir()).expanduser()
        added = self.model.add_jobs(
            blocks,
            str(model_id),
            str(model.get("display", "Kokoro")),
            str(voice),
            folder,
        )
        if added:
            self.text_edit.clear()
            self._update_counts()
            self._update_buttons()

    def _remove_selected(self) -> None:
        if self._running:
            self.queue_badge.setText("Pause before editing")
            return
        rows = {index.row() for index in self.table.selectionModel().selectedRows()}
        self.model.remove_rows(rows)
        self._update_buttons()

    def _clear_finished(self) -> None:
        if self._running and self._active_row >= 0:
            self.queue_badge.setText("Pause before clearing")
            return
        self.model.clear_finished()
        self._update_buttons()

    def _update_counts(self) -> None:
        counts = self.model.counts()
        active = "running" if self._running else "queued"
        if counts["Running"]:
            active = "running"
        self.queue_badge.setText(
            f"{counts['Queued']} queued · {counts['Done']} done"
            + (f" · {counts['Failed']} failed" if counts["Failed"] else "")
            + (f" · {active}" if counts["Running"] else "")
        )
        self.empty_label.setVisible(self.model.rowCount() == 0)
        self._update_buttons()

    def _update_buttons(self) -> None:
        has_pending = self.model.next_queued() >= 0
        self.start_button.setEnabled(has_pending and not self._running and self._active_row < 0)
        self.pause_button.setEnabled(self._running)
        self.add_button.setEnabled(bool(self._models_by_id))

    # -- queue execution ---------------------------------------------------

    def start_queue(self) -> None:
        if self._running or self._active_row >= 0:
            return
        if self.model.next_queued() < 0:
            self.queue_badge.setText("Nothing queued")
            return
        self._running = True
        self._pause_after_cancel = False
        self._update_buttons()
        self._emit_next()

    def _emit_next(self) -> None:
        if not self._running:
            return
        row = self.model.next_queued()
        if row < 0:
            self._running = False
            self._active_row = -1
            self.queue_badge.setText("Queue complete")
            self._update_buttons()
            return
        job = self.model.jobs[row]
        self.model.set_status(row, "Running", increment_try=True)
        self._active_row = row
        self._update_buttons()
        request = {
            "text": job.text,
            "model_id": job.model_id,
            "voice": job.voice,
            "folder": str(job.folder),
            "format": str(self._defaults.get("format", "wav")),
            "bitrate": int(self._defaults.get("bitrate", 192) or 192),
            "sample_rate": int(self._defaults.get("sample_rate", 24_000) or 24_000),
            "normalize": bool(self._defaults.get("normalize", True)),
            "target_lufs": float(self._defaults.get("target_lufs", -16.0) or -16.0),
            "sentence_pause_ms": int(self._defaults.get("sentence_pause_ms", 250) or 250),
            "paragraph_pause_ms": int(self._defaults.get("paragraph_pause_ms", 600) or 600),
            "speed": 1.0,
            "pitch": float(self._defaults.get("pitch", 0.0) or 0.0),
            "dynamics": float(self._defaults.get("dynamics", 1.0) or 1.0),
        }
        self.run_requested.emit(request, row, job.id)

    def mark_finished(self, job_id: str, event: dict[str, Any]) -> None:
        row = self._row_for(job_id)
        if row < 0:
            return
        self.model.set_status(row, "Done", output=str(event.get("path", "")))
        self._active_row = -1
        self._update_buttons()
        QTimer.singleShot(220, self._emit_next)

    def mark_failed(self, job_id: str, message: str) -> None:
        row = self._row_for(job_id)
        if row >= 0:
            self.model.set_status(row, "Failed", error=message)
        self._running = False
        self._active_row = -1
        self.queue_badge.setText("Paused after an error")
        self._update_buttons()

    def mark_cancelled(self, job_id: str) -> None:
        row = self._row_for(job_id)
        if row >= 0:
            self.model.set_status(row, "Paused")
        self._running = False
        self._active_row = -1
        self._pause_after_cancel = False
        self.queue_badge.setText("Paused")
        self._update_buttons()

    def deny_start(self, message: str) -> None:
        if self._active_row >= 0:
            self.model.set_status(self._active_row, "Queued")
        self._running = False
        self._active_row = -1
        self.queue_badge.setText(message)
        self._update_buttons()

    def pause_queue(self) -> None:
        if not self._running:
            return
        self._pause_after_cancel = True
        self._running = False
        self.queue_badge.setText("Pausing after this chunk…")
        self._update_buttons()
        self.cancel_requested.emit()

    def _row_for(self, job_id: str) -> int:
        for row, job in enumerate(self.model.jobs):
            if job.id == job_id:
                return row
        return -1

    @property
    def running(self) -> bool:
        return self._running

    @property
    def active_job_id(self) -> str | None:
        if self._active_row < 0 or self._active_row >= len(self.model.jobs):
            return None
        return self.model.jobs[self._active_row].id

    @property
    def active_job(self):
        if self._active_row < 0 or self._active_row >= len(self.model.jobs):
            return None
        return self.model.jobs[self._active_row]

    def set_engine_available(self, available: bool) -> None:
        self.add_button.setEnabled(available and bool(self._models_by_id))
        if not available:
            self.start_button.setEnabled(False)
        else:
            self._update_buttons()
