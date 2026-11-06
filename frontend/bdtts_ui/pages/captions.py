"""Captions editor: background waveform decode, instant seeking, virtual cues."""

from __future__ import annotations

import time
from pathlib import Path
from typing import Any

from PySide6.QtCore import QSize, QThreadPool, QTimer, QUrl, Qt, Signal
from PySide6.QtMultimedia import QAudioOutput, QMediaPlayer
from PySide6.QtWidgets import (
    QAbstractItemView,
    QFileDialog,
    QHBoxLayout,
    QLabel,
    QListView,
    QPushButton,
    QSplitter,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from .. import paths
from ..models import (
    CaptionListModel,
    ManifestSnapshot,
    format_clock,
    load_latest_manifest,
    load_manifest,
    manifest_cues,
    srt_document,
)
from ..theme import IconCache
from ..widgets import (
    CaptionDelegate,
    Card,
    IconButton,
    PageHeader,
    WaveformWidget,
    text_label,
)
from ..workers import Task, WaveformWorker


class CaptionsPage(QWidget):
    manifest_loaded = Signal(object)

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._snapshot: ManifestSnapshot | None = None
        self._load_token = 0
        self._duration_ms = 0
        self._last_position_draw = 0.0
        self._waveforms: set[WaveformWorker] = set()
        self._tasks: set[Task] = set()
        self._export_notice = QTimer(self)
        self._export_notice.setSingleShot(True)
        self._export_notice.timeout.connect(self._refresh_cue_count)

        root = QVBoxLayout(self)
        root.setContentsMargins(24, 24, 24, 24)
        root.setSpacing(24)
        self.header = PageHeader(
            "Captions Editor",
            "The newest export loads immediately. Click a cue or the waveform to seek.",
        )
        self.refresh_button = QPushButton("Load latest")
        self.refresh_button.setIcon(IconCache.icon("refresh", None, 16))
        self.refresh_button.clicked.connect(self.refresh_latest)
        self.header.add_action(self.refresh_button)
        root.addWidget(self.header)

        self.splitter = QSplitter(Qt.Orientation.Vertical)
        self.splitter.setChildrenCollapsible(False)
        self.splitter.setHandleWidth(12)
        root.addWidget(self.splitter, 1)

        self.player_card = Card(
            "Audio preview",
            "",
            self.splitter,
        )
        self.audio_badge = text_label("No export loaded", "CueCount")
        self.player_card.add_action(self.audio_badge)
        self.waveform = WaveformWidget()
        self.player_card.add_body(self.waveform, 1)
        transport = QHBoxLayout()
        transport.setContentsMargins(0, 0, 0, 0)
        transport.setSpacing(8)
        self.play_button = QPushButton()
        self.play_button.setObjectName("TransportButton")
        self.play_button.setIcon(IconCache.icon("play", None, 16))
        self.play_button.setIconSize(QSize(16, 16))
        self.play_button.setToolTip("Play / pause")
        self.play_button.setAccessibleName("Play or pause audio")
        self.play_button.clicked.connect(self._toggle_play)
        self.stop_button = QPushButton()
        self.stop_button.setObjectName("TransportButton")
        self.stop_button.setIcon(IconCache.icon("stop", None, 14))
        self.stop_button.setIconSize(QSize(14, 14))
        self.stop_button.setToolTip("Stop and return to the beginning")
        self.stop_button.clicked.connect(self._stop)
        self.time_label = text_label("00:00 / 00:00", "Timecode")
        self.meta_label = text_label("", "Muted")
        transport.addWidget(self.play_button)
        transport.addWidget(self.stop_button)
        transport.addSpacing(4)
        transport.addWidget(self.time_label)
        transport.addStretch(1)
        transport.addWidget(self.meta_label)
        self.player_card.body.addLayout(transport)
        self.splitter.addWidget(self.player_card)

        self.cues_card = Card(
            "Subtitle cues",
            "Double-click a row to edit its timestamps and text inline.",
            self.splitter,
        )
        self.cue_count = text_label("0 cues", "CueCount")
        self.cues_card.add_action(self.cue_count)
        self.export_button = QPushButton("Export SRT")
        self.export_button.setIcon(IconCache.icon("download", None, 15))
        self.export_button.setEnabled(False)
        self.export_button.clicked.connect(self._export_srt)
        self.cues_card.add_action(self.export_button)

        self.cue_view = QListView()
        self.cue_view.setObjectName("CueList")
        self.cue_view.setUniformItemSizes(True)
        self.cue_view.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        self.cue_view.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        self.cue_view.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.cue_view.setEditTriggers(
            QAbstractItemView.EditTrigger.DoubleClicked
            | QAbstractItemView.EditTrigger.EditKeyPressed
        )
        self.cue_view.setMouseTracking(True)
        self.cue_model = CaptionListModel(parent=self.cue_view)
        self.cue_delegate = CaptionDelegate(self.cue_view)
        self.cue_view.setModel(self.cue_model)
        self.cue_view.setItemDelegate(self.cue_delegate)
        self.cue_view.clicked.connect(self._cue_clicked)
        self.cue_model.edited.connect(self._cues_edited)

        self.empty_widget = QWidget()
        empty_layout = QVBoxLayout(self.empty_widget)
        empty_layout.setContentsMargins(24, 24, 24, 24)
        empty_layout.setSpacing(8)
        empty_layout.addStretch(1)
        empty_title = text_label("No caption project yet", "ProgressMeta")
        empty_title.setAlignment(Qt.AlignmentFlag.AlignCenter)
        empty_hint = text_label(
            "Generate speech in the Generator. The newest exported audio and its timed transcript appear here automatically.",
            "EmptyState",
            wrap=True,
        )
        empty_hint.setAlignment(Qt.AlignmentFlag.AlignCenter)
        empty_layout.addWidget(empty_title)
        empty_layout.addWidget(empty_hint)
        empty_layout.addStretch(2)
        self.cue_stack = QStackedWidget()
        self.cue_stack.addWidget(self.empty_widget)
        self.cue_stack.addWidget(self.cue_view)
        self.cue_stack.setCurrentIndex(0)
        self.cues_card.add_body(self.cue_stack, 1)
        self.splitter.addWidget(self.cues_card)
        self.splitter.setStretchFactor(0, 0)
        self.splitter.setStretchFactor(1, 1)
        self.splitter.setSizes([300, 380])

        self.waveform.seek_requested.connect(self._seek_from_waveform)

        media_ready = True
        try:
            self.audio_output = QAudioOutput(self)
            self.audio_output.setVolume(0.9)
            self.player = QMediaPlayer(self)
            self.player.setAudioOutput(self.audio_output)
        except Exception as error:
            media_ready = False
            self.player = None
            self.audio_output = None
            self.audio_badge.setText("Media unavailable")
            self.audio_badge.setToolTip(str(error))
        if media_ready and self.player is not None:
            self.player.positionChanged.connect(self._on_position_changed)
            self.player.durationChanged.connect(self._on_duration_changed)
            self.player.playbackStateChanged.connect(self._on_playback_state)
            self.player.mediaStatusChanged.connect(self._on_media_status)
            self.player.errorOccurred.connect(self._on_media_error)
            self.play_button.setEnabled(False)
            self.stop_button.setEnabled(False)
        else:
            self.play_button.setEnabled(False)
            self.stop_button.setEnabled(False)
        self._media_ready = media_ready

        QTimer.singleShot(0, self.refresh_latest)

    # -- loading -----------------------------------------------------------

    def refresh_latest(self) -> None:
        self.load_from_path(None)

    def load_from_path(self, path: Path | str | None) -> None:
        self._load_token += 1
        token = self._load_token
        selected = Path(path) if path else None
        if selected is None:
            self.audio_badge.setText("Finding latest export…")
        else:
            self.audio_badge.setText("Loading export…")

        def work():
            snapshot = load_manifest(selected) if selected else load_latest_manifest()
            if snapshot is None:
                return None
            return snapshot, manifest_cues(snapshot)

        def success(result) -> None:
            if token != self._load_token:
                return
            self._apply_manifest(result)

        def failure(message: str) -> None:
            if token != self._load_token:
                return
            self.audio_badge.setText("Manifest unreadable")
            self.audio_badge.setToolTip(message)
            self.empty_widget.setToolTip(message)

        self._start_task(work, success, failure)

    def _start_task(self, work, on_success, on_failure) -> None:
        task = Task(work)
        self._tasks.add(task)

        def succeed(result) -> None:
            self._tasks.discard(task)
            on_success(result)

        def fail(message: str) -> None:
            self._tasks.discard(task)
            on_failure(message)

        task.signals.succeeded.connect(succeed)
        task.signals.failed.connect(fail)
        QThreadPool.globalInstance().start(task)

    def _apply_manifest(self, result: Any) -> None:
        if result is None:
            self._snapshot = None
            self._duration_ms = 0
            self.cue_model.set_cues([])
            self.waveform.clear()
            self.cue_stack.setCurrentIndex(0)
            self.cue_count.setText("0 cues")
            self.export_button.setEnabled(False)
            self.audio_badge.setText("No export loaded")
            self.audio_badge.setToolTip("")
            self.meta_label.setText("")
            self.time_label.setText("00:00 / 00:00")
            self._clear_player()
            self.manifest_loaded.emit(None)
            return

        snapshot, cues = result
        self._snapshot = snapshot
        self._duration_ms = max(int(round(snapshot.duration_s * 1000)), 0)
        self.cue_model.set_cues(cues)
        self.waveform.set_cues(cues)
        self.waveform.set_selected(-1)
        self.waveform.set_position(0)
        self.cue_stack.setCurrentIndex(1 if cues else 0)
        self.export_button.setEnabled(bool(cues))
        self.audio_badge.setText(snapshot.audio.name if snapshot.audio else "No audio")
        self.audio_badge.setToolTip(str(snapshot.audio))
        self.meta_label.setText(
            " · ".join(
                part
                for part in (
                    snapshot.voice,
                    f"{snapshot.speed:.2f}×" if snapshot.speed else "",
                    f"{len(cues):,} cues",
                )
                if part
            )
        )
        self._refresh_cue_count()
        self.time_label.setText(f"00:00 / {format_clock(self._duration_ms / 1000.0)}")
        if snapshot.audio.is_file():
            # The waveform is decoded independently from the media backend, so
            # a machine with no audio output still gets the editor picture.
            self._start_waveform(snapshot.audio)
            if self._media_ready and self.player is not None:
                self.player.stop()
                self.player.setSource(QUrl.fromLocalFile(str(snapshot.audio)))
                self.play_button.setEnabled(True)
                self.stop_button.setEnabled(True)
            else:
                self._clear_player()
        else:
            self._clear_player()
            self.waveform.clear()
            self.waveform.set_cues(cues)
            self.audio_badge.setText("Audio file missing")
            self.audio_badge.setToolTip(str(snapshot.audio))
        self.manifest_loaded.emit(snapshot)

    def _clear_player(self) -> None:
        if self._media_ready and self.player is not None:
            self.player.stop()
            self.player.setSource(QUrl())
        self.play_button.setEnabled(False)
        self.stop_button.setEnabled(False)
        self.play_button.setIcon(IconCache.icon("play", None, 16))

    def _start_waveform(self, audio: Path) -> None:
        for worker in list(self._waveforms):
            if worker.isRunning():
                worker.requestInterruption()
        worker = WaveformWorker(audio, self)
        self._waveforms.add(worker)
        worker.done.connect(self._waveform_done)
        worker.failed.connect(self._waveform_failed)
        worker.finished.connect(lambda: self._waveform_finished(worker))
        worker.start()

    def _waveform_finished(self, worker: WaveformWorker) -> None:
        self._waveforms.discard(worker)
        worker.deleteLater()

    def _waveform_done(self, path: str, peaks: list[float], duration_s: float) -> None:
        if self._snapshot is None or Path(path) != self._snapshot.audio:
            return
        effective = self._duration_ms or int(round(duration_s * 1000))
        self.waveform.set_peaks(peaks, effective / 1000.0)

    def _waveform_failed(self, path: str, message: str) -> None:
        if self._snapshot is not None and Path(path) == self._snapshot.audio:
            self.audio_badge.setToolTip(message)
            self.audio_badge.setText("Waveform unavailable")

    # -- playback ----------------------------------------------------------

    def _toggle_play(self) -> None:
        if self.player is None or self._snapshot is None:
            return
        if self.player.playbackState() == QMediaPlayer.PlaybackState.PlayingState:
            self.player.pause()
        else:
            if self.player.source().isEmpty():
                self.player.setSource(QUrl.fromLocalFile(str(self._snapshot.audio)))
            self.player.play()

    def _stop(self) -> None:
        if self.player is None:
            return
        self.player.stop()
        if self._snapshot is not None:
            self.player.setPosition(0)
        self.waveform.set_position(0)
        self._update_time_label(0)

    def _on_playback_state(self, state: QMediaPlayer.PlaybackState) -> None:
        playing = state == QMediaPlayer.PlaybackState.PlayingState
        self.play_button.setIcon(
            IconCache.icon("pause" if playing else "play", None, 16)
        )

    def _on_media_status(self, status: QMediaPlayer.MediaStatus) -> None:
        if status == QMediaPlayer.MediaStatus.EndOfMedia:
            self.play_button.setIcon(IconCache.icon("play", None, 16))
            self.waveform.set_position(self._duration_ms)
            self._update_time_label(self._duration_ms)

    def _on_media_error(self, _error, message: str) -> None:
        if message:
            self.audio_badge.setText("Playback error")
            self.audio_badge.setToolTip(message)

    def _on_position_changed(self, position: int) -> None:
        self._update_time_label(position)
        now = time.monotonic()
        if now - self._last_position_draw >= 1.0 / 30.0:
            self._last_position_draw = now
            self.waveform.set_position(position)

    def _on_duration_changed(self, duration: int) -> None:
        if duration > 0 and self._duration_ms <= 0:
            self._duration_ms = duration
            self.waveform.set_peaks(self.waveform._peaks, duration / 1000.0)
        self._update_time_label(self.player.position() if self.player else 0)

    def _update_time_label(self, position: int) -> None:
        total = self._duration_ms
        if self.player is not None and self.player.duration() > 0:
            total = self.player.duration()
        self.time_label.setText(
            f"{format_clock(position / 1000.0)} / {format_clock(total / 1000.0)}"
        )

    def _seek_from_waveform(self, position: int) -> None:
        self._seek(position)
        if self._snapshot is not None and self.cue_model.rowCount():
            row = self.cue_model.cue_index_at(position)
            if row >= 0:
                self.cue_view.setCurrentIndex(self.cue_model.index(row, 0))
                self.waveform.set_selected(row)

    def _cue_clicked(self, index) -> None:
        cue = self.cue_model.cue(index.row())
        if cue is None:
            return
        self.waveform.set_selected(index.row())
        self._seek(cue.start_ms)

    def _seek(self, position_ms: int) -> None:
        position = max(0, int(position_ms))
        if self.player is not None and not self.player.source().isEmpty():
            self.player.setPosition(position)
        self.waveform.set_position(position)
        self._update_time_label(position)

    # -- cue edits and export ---------------------------------------------

    def _cues_edited(self) -> None:
        self.waveform.set_cues(self.cue_model.cues())
        self.cue_count.setText(f"{self.cue_model.rowCount()} cues · edited")
        self.export_button.setEnabled(self.cue_model.rowCount() > 0)

    def _refresh_cue_count(self) -> None:
        count = self.cue_model.rowCount()
        self.cue_count.setText(f"{count:,} cues")
        self.export_button.setEnabled(count > 0)

    def _export_srt(self) -> None:
        cues = self.cue_model.cues()
        if not cues:
            return
        start = Path.home()
        suggested = "captions.srt"
        if self._snapshot is not None:
            start = self._snapshot.audio.parent
            suggested = self._snapshot.audio.stem + ".srt"
        destination, _filter = QFileDialog.getSaveFileName(
            self,
            "Export subtitles",
            str(start / suggested),
            "SubRip subtitles (*.srt)",
        )
        if not destination:
            return
        try:
            Path(destination).write_text(srt_document(cues), encoding="utf-8")
        except OSError as error:
            self.cue_count.setText("Could not export")
            self.cue_count.setToolTip(str(error))
            return
        self.cue_count.setText(f"Exported {len(cues)} cues")
        self._export_notice.start(3_000)

    # -- teardown ----------------------------------------------------------

    def shutdown(self) -> None:
        self._load_token += 1
        if self.player is not None:
            self.player.stop()
            # Make Windows release its read handle on the exported WAV before
            # the caller closes the project or the application exits.
            self.player.setSource(QUrl())
            self.player.setAudioOutput(None)
        for worker in list(self._waveforms):
            worker.requestInterruption()
            if not worker.wait(350):
                worker.quit()
        self._waveforms.clear()
