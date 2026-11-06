"""Generator: compose a script, choose Kokoro, and watch measured progress."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from PySide6.QtCore import QTimer, QUrl, Qt, Signal
from PySide6.QtGui import QDesktopServices
from PySide6.QtWidgets import (
    QComboBox,
    QFileDialog,
    QFrame,
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QPushButton,
    QSizePolicy,
    QSlider,
    QVBoxLayout,
    QWidget,
)

from .. import paths
from ..models import format_clock, short_group_label
from ..theme import IconCache
from ..widgets import (
    Card,
    IconButton,
    PageHeader,
    ProgressPanel,
    horizontal_rule,
    text_label,
)


def _field(label: str, widget: QWidget, parent: QWidget) -> QWidget:
    holder = QWidget(parent)
    column = QVBoxLayout(holder)
    column.setContentsMargins(0, 0, 0, 0)
    column.setSpacing(5)
    column.addWidget(text_label(label.upper(), "FieldLabel"))
    column.addWidget(widget)
    return holder


class GeneratorPage(QWidget):
    generate_requested = Signal(dict)
    cancel_requested = Signal()

    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._models: list[dict[str, Any]] = []
        self._models_by_id: dict[str, dict[str, Any]] = {}
        self._defaults: dict[str, Any] = {}
        self._busy = False
        self._folder_was_edited = False

        root = QVBoxLayout(self)
        root.setContentsMargins(16, 16, 16, 8)
        root.setSpacing(16)

        self.header = PageHeader(
            "Generator",
            "Write once, hear it immediately. Kokoro synthesis runs off the paint thread.",
        )
        self.engine_badge = text_label("Starting engine…", "CueCount", tone="processing")
        self.header.add_action(self.engine_badge)
        root.addWidget(self.header)

        body = QHBoxLayout()
        body.setContentsMargins(0, 0, 0, 0)
        body.setSpacing(16)
        root.addLayout(body, 1)

        left = QVBoxLayout()
        left.setContentsMargins(0, 0, 0, 0)
        left.setSpacing(16)
        self.left_column = left
        body.addLayout(left, 3)

        self.script_card = Card("Script", "Paragraph pauses are measured automatically.", self)
        self.clear_button = QPushButton("Clear")
        self.clear_button.setProperty("variant", "ghost")
        self.clear_button.setCursor(Qt.CursorShape.PointingHandCursor)
        self.script_card.add_action(self.clear_button)
        self.text_edit = QPlainTextEdit()
        self.text_edit.setPlaceholderText(
            "Type or paste the narration here.\n\n"
            "Leave a blank line between paragraphs and the engine will add a measured pause."
        )
        self.text_edit.setMinimumHeight(112)
        self.text_edit.setTabChangesFocus(True)
        self.script_card.add_body(self.text_edit, 1)
        count_row = QHBoxLayout()
        count_row.setContentsMargins(0, 0, 0, 0)
        self.count_label = text_label("0 characters · 0 words", "Muted")
        self.count_label.setSizePolicy(QSizePolicy.Policy.Ignored, QSizePolicy.Policy.Preferred)
        self.pause_hint = text_label("Blank lines become paragraph pauses", "Muted")
        self.pause_hint.hide()
        count_row.addWidget(self.count_label)
        count_row.addStretch(1)
        self.script_card.body.addLayout(count_row)
        left.addWidget(self.script_card, 1)

        self.settings_card = Card("Voice & delivery", "Applies to the next run only.", self)
        grid = QGridLayout()
        grid.setContentsMargins(0, 0, 0, 0)
        grid.setHorizontalSpacing(8)
        grid.setVerticalSpacing(10)
        grid.setColumnStretch(0, 1)
        grid.setColumnStretch(1, 1)

        self.model_combo = QComboBox()
        self.model_combo.setMinimumContentsLength(8)
        self.model_combo.setMinimumWidth(0)
        self.model_combo.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        self.model_combo.setSizeAdjustPolicy(QComboBox.SizeAdjustPolicy.AdjustToMinimumContentsLengthWithIcon)
        self.model_combo.currentIndexChanged.connect(self._populate_voices)
        grid.addWidget(_field("Model", self.model_combo, self), 0, 0, 1, 2)

        self.voice_combo = QComboBox()
        self.voice_combo.setMinimumContentsLength(8)
        self.voice_combo.setMinimumWidth(0)
        self.voice_combo.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        grid.addWidget(_field("Voice", self.voice_combo, self), 1, 0)

        self.format_combo = QComboBox()
        self.format_combo.setMinimumWidth(0)
        self.format_combo.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Fixed)
        for label, value in (
            ("WAV · lossless", "wav"),
            ("MP3 · 192 kbps", "mp3"),
            ("FLAC · lossless", "flac"),
            ("OGG · Vorbis", "ogg"),
        ):
            self.format_combo.addItem(label, value)
        grid.addWidget(_field("Format", self.format_combo, self), 1, 1)

        speed_holder = QWidget(self)
        speed_row = QHBoxLayout(speed_holder)
        speed_row.setContentsMargins(0, 0, 0, 0)
        speed_row.setSpacing(12)
        self.speed_slider = QSlider(Qt.Orientation.Horizontal)
        self.speed_slider.setRange(50, 200)
        self.speed_slider.setSingleStep(5)
        self.speed_slider.setPageStep(10)
        self.speed_slider.setValue(100)
        self.speed_value = text_label("1.00×", "MetricValue")
        self.speed_value.setMinimumWidth(52)
        self.speed_value.setAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
        speed_row.addWidget(self.speed_slider, 1)
        speed_row.addWidget(self.speed_value)
        self.speed_slider.valueChanged.connect(self._update_speed_label)
        grid.addWidget(_field("Speed", speed_holder, self), 2, 0)

        self.folder_edit = QLineEdit()
        self.folder_edit.setPlaceholderText("Output folder")
        self.folder_edit.setClearButtonEnabled(False)
        self.folder_edit.textEdited.connect(self._mark_folder_edited)
        folder_widget = QWidget(self)
        folder_row = QHBoxLayout(folder_widget)
        folder_row.setContentsMargins(0, 0, 0, 0)
        folder_row.setSpacing(8)
        folder_row.addWidget(self.folder_edit, 1)
        self.browse_button = IconButton("folder", "Choose the export folder", size=17, button_size=34)
        self.browse_button.clicked.connect(self._browse_folder)
        folder_row.addWidget(self.browse_button)
        grid.addWidget(_field("Output", folder_widget, self), 2, 1)

        self.settings_card.body.addLayout(grid)
        left.addWidget(self.settings_card)

        # Form errors are shown in the progress card, which already reserves
        # space for a message; adding a conditional banner here would reflow the
        # card and could push the button out of the minimum window.
        self.error_label = QLabel()
        self.error_label.setObjectName("ErrorText")
        self.error_label.hide()
        self.settings_card.body.addWidget(horizontal_rule())

        actions = QHBoxLayout()
        actions.setContentsMargins(0, 0, 0, 0)
        actions.setSpacing(8)
        actions.addStretch(1)
        self.cancel_button = QPushButton("Cancel")
        self.cancel_button.setProperty("variant", "danger")
        self.cancel_button.setCursor(Qt.CursorShape.PointingHandCursor)
        self.cancel_button.hide()
        self.generate_button = QPushButton("Generate speech")
        self.generate_button.setProperty("variant", "primary")
        self.generate_button.setIcon(IconCache.icon("spark", "#11111b", 17))
        self.generate_button.setCursor(Qt.CursorShape.PointingHandCursor)
        self.generate_button.setMinimumHeight(38)
        self.generate_button.setMinimumWidth(168)
        self.generate_button.setEnabled(False)
        self.generate_button.clicked.connect(self._request_generation)
        self.cancel_button.clicked.connect(self.cancel_requested)
        actions.addWidget(self.cancel_button)
        actions.addWidget(self.generate_button)
        self.settings_card.body.addLayout(actions)
        self.settings_card.enforce_content_minimum()
        self.settings_card.setSizePolicy(
            QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Fixed
        )

        right = QVBoxLayout()
        right.setContentsMargins(0, 0, 0, 0)
        right.setSpacing(16)
        body.addLayout(right, 2)

        self.progress_panel = ProgressPanel(self)
        right.addWidget(self.progress_panel)

        self.last_card = Card("Latest export", "The newest finished audio stays one click away.", self)
        self.last_name = text_label("No exports yet", "ProgressMeta")
        self.last_path = text_label("Your finished audio will appear here.", "OutputPath", wrap=True)
        self.last_path.setSizePolicy(QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Preferred)
        self.last_card.body.addWidget(self.last_name)
        self.last_card.body.addWidget(self.last_path)
        self.open_folder_button = QPushButton("Open output folder")
        self.open_folder_button.setIcon(IconCache.icon("folder", None, 16))
        self.open_folder_button.setEnabled(False)
        self.open_folder_button.clicked.connect(self._open_output_folder)
        self.last_card.body.addWidget(self.open_folder_button)
        right.addWidget(self.last_card)
        right.addStretch(1)

        self._count_timer = QTimer(self)
        self._count_timer.setSingleShot(True)
        self._count_timer.setInterval(110)
        self._count_timer.timeout.connect(self._update_counts)
        self.text_edit.textChanged.connect(self._schedule_counts)
        self.clear_button.clicked.connect(self.text_edit.clear)
        self._last_folder = ""

    # -- catalogue ---------------------------------------------------------

    def resizeEvent(self, event) -> None:  # noqa: N802
        super().resizeEvent(event)
        QTimer.singleShot(0, self._fit_script_card)

    def showEvent(self, event) -> None:  # noqa: N802
        super().showEvent(event)
        QTimer.singleShot(0, self._fit_script_card)

    def _fit_script_card(self) -> None:
        """Give the form its native height and let the script absorb the rest.

        QBoxLayout keeps a stretch item at its preferred height when the form
        beside it has a hard content minimum; on compact windows that pushed the
        Generate button below the page. Constraining the stretch card to the
        measured remainder keeps both cards fully inside the page and lets the
        editor grow again when the window is enlarged.
        """
        if self.height() < 100:
            return
        margins = self.layout().contentsMargins()
        header_height = max(self.header.height(), self.header.sizeHint().height())
        body_height = (
            self.height()
            - margins.top()
            - margins.bottom()
            - header_height
            - self.layout().spacing()
        )
        settings_height = max(
            self.settings_card.minimumSizeHint().height(),
            self.settings_card.sizeHint().height(),
        )
        target = body_height - settings_height - self.left_column.spacing()
        target = max(target, self.script_card.minimumSizeHint().height())
        if target > 0 and self.script_card.maximumHeight() != target:
            self.script_card.setMaximumHeight(target)

    def set_catalog(self, hello: dict[str, Any]) -> None:
        self._defaults = dict(hello.get("defaults") or {})
        models = [model for model in hello.get("models", []) if isinstance(model, dict)]
        self._models = models
        self._models_by_id = {str(model.get("id", "")): model for model in models}
        current_model = self.model_combo.currentData()
        current_voice = self.voice_combo.currentData()
        self.model_combo.blockSignals(True)
        self.model_combo.clear()
        for model in models:
            self.model_combo.addItem(str(model.get("display", model.get("title", "Kokoro"))), model.get("id"))
        self.model_combo.blockSignals(False)
        if not models:
            self.model_combo.addItem("No Kokoro model found", None)
            self.voice_combo.clear()
            self.voice_combo.addItem("Install a model to continue", None)
            self.generate_button.setEnabled(False)
            self.engine_badge.setText("No model")
            self.engine_badge.setProperty("tone", "error")
            self.set_error(
                "No Kokoro model was found. Put an .onnx and its voices .bin in "
                f"{hello.get('models_dir') or paths.models_dir()}."
            )
            return
        self.generate_button.setEnabled(not self._busy)
        preferred = current_model if current_model in self._models_by_id else None
        index = self.model_combo.findData(preferred) if preferred else 0
        self.model_combo.setCurrentIndex(max(index, 0))
        self._populate_voices(preferred_voice=current_voice)
        defaults = self._defaults
        wanted_format = str(defaults.get("format", "wav")).lower()
        format_index = self.format_combo.findData(wanted_format)
        if format_index >= 0:
            self.format_combo.setCurrentIndex(format_index)
        speed = float(defaults.get("speed", 1.0) or 1.0)
        self.speed_slider.setValue(int(round(speed * 100)))
        folder = str(hello.get("export_dir") or defaults.get("export_dir") or paths.export_dir())
        if not self._folder_was_edited or not self.folder_edit.text().strip():
            self.folder_edit.setText(folder)
            self._last_folder = folder
        self.engine_badge.setText("Kokoro ready")
        self.engine_badge.setProperty("tone", "ready")
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)
        self.set_error("")

    def update_models(self, models: list[dict[str, Any]]) -> None:
        hello = dict(self._defaults)
        _ = hello
        self.set_catalog(
            {
                "models": models,
                "defaults": self._defaults,
                "export_dir": self.folder_edit.text() or str(paths.export_dir()),
                "models_dir": str(paths.models_dir()),
            }
        )

    def _populate_voices(self, _index: int | None = None, preferred_voice: str | None = None) -> None:
        model = self._models_by_id.get(str(self.model_combo.currentData() or ""))
        previous = preferred_voice or self.voice_combo.currentData()
        self.voice_combo.blockSignals(True)
        self.voice_combo.clear()
        if model is None:
            self.voice_combo.addItem("Choose a model first", None)
            self.voice_combo.blockSignals(False)
            return
        for voice in model.get("voices", []):
            if not isinstance(voice, dict):
                continue
            label = str(voice.get("label", voice.get("id", "Voice")))
            group = str(voice.get("group", ""))
            short_group = short_group_label(group)
            self.voice_combo.addItem(f"{short_group} · {label}" if short_group else label, voice.get("id"))
        self.voice_combo.blockSignals(False)
        preferred = previous or self._defaults.get("voice")
        index = self.voice_combo.findData(preferred)
        self.voice_combo.setCurrentIndex(max(index, 0))
        if model.get("voices_error"):
            self.set_error(str(model["voices_error"]))

    def _update_speed_label(self, value: int) -> None:
        self.speed_value.setText(f"{value / 100.0:.2f}×")

    def _mark_folder_edited(self, _text: str) -> None:
        self._folder_was_edited = True

    def _browse_folder(self) -> None:
        start = self.folder_edit.text().strip() or str(paths.export_dir())
        chosen = QFileDialog.getExistingDirectory(self, "Choose the export folder", start)
        if chosen:
            self._folder_was_edited = True
            self.folder_edit.setText(chosen)

    # -- text counts -------------------------------------------------------

    def _schedule_counts(self) -> None:
        self._count_timer.start()

    def _update_counts(self) -> None:
        text = self.text_edit.toPlainText()
        chars = len(text)
        words = len(text.split())
        self.count_label.setText(f"{chars:,} characters · {words:,} words")

    # -- generation --------------------------------------------------------

    def build_request(self) -> dict[str, Any]:
        defaults = self._defaults
        folder = self.folder_edit.text().strip() or str(paths.export_dir())
        return {
            "text": self.text_edit.toPlainText(),
            "model_id": self.model_combo.currentData(),
            "voice": self.voice_combo.currentData(),
            "folder": folder,
            "format": self.format_combo.currentData() or "wav",
            "bitrate": int(defaults.get("bitrate", 192) or 192),
            "sample_rate": int(defaults.get("sample_rate", 24_000) or 24_000),
            "normalize": bool(defaults.get("normalize", True)),
            "target_lufs": float(defaults.get("target_lufs", -16.0) or -16.0),
            "sentence_pause_ms": int(defaults.get("sentence_pause_ms", 250) or 250),
            "paragraph_pause_ms": int(defaults.get("paragraph_pause_ms", 600) or 600),
            "speed": self.speed_slider.value() / 100.0,
            "pitch": float(defaults.get("pitch", 0.0) or 0.0),
            "dynamics": float(defaults.get("dynamics", 1.0) or 1.0),
        }

    def _request_generation(self) -> None:
        if self._busy:
            return
        self.set_error("")
        if not self.text_edit.toPlainText().strip():
            self.set_error("Write a script before generating speech.")
            self.text_edit.setFocus()
            return
        if self.model_combo.currentData() is None:
            self.set_error("No Kokoro model is available.")
            return
        if self.voice_combo.currentData() is None:
            self.set_error("Choose a voice before generating.")
            return
        self.generate_requested.emit(self.build_request())

    def begin_job(self) -> None:
        self._busy = True
        self.set_error("")
        self.progress_panel.begin()
        self.generate_button.setEnabled(False)
        self.cancel_button.show()
        self.engine_badge.setText("Generating")
        self.engine_badge.setProperty("tone", "processing")
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)

    def apply_progress(self, event: dict[str, Any]) -> None:
        self.progress_panel.apply_event(event)

    def finish_job(self, event: dict[str, Any]) -> None:
        self._busy = False
        self.generate_button.setEnabled(True)
        self.cancel_button.hide()
        output = str(event.get("path", ""))
        self.progress_panel.finish(f"Saved {Path(output).name}" if output else "Export complete")
        if output:
            path = Path(output)
            self.last_name.setText(path.name)
            self.last_path.setText(str(path))
            self.last_path.setToolTip(str(path))
            self.open_folder_button.setEnabled(True)
            self._last_folder = str(path.parent)
        self.engine_badge.setText("Kokoro ready")
        self.engine_badge.setProperty("tone", "ready")
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)

    def fail_job(self, message: str) -> None:
        self._busy = False
        self.generate_button.setEnabled(self.model_combo.currentData() is not None)
        self.cancel_button.hide()
        self.progress_panel.fail(message)
        self.set_error(message)
        self.engine_badge.setText("Needs attention")
        self.engine_badge.setProperty("tone", "error")
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)

    def cancelled(self) -> None:
        self._busy = False
        self.generate_button.setEnabled(self.model_combo.currentData() is not None)
        self.cancel_button.hide()
        self.progress_panel.reset()
        self.progress_panel.phase_label.setText("Generation cancelled")
        self.engine_badge.setText("Kokoro ready")
        self.engine_badge.setProperty("tone", "ready")
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)

    def set_engine_available(self, available: bool, message: str = "") -> None:
        if available:
            self.engine_badge.setText("Kokoro ready")
            self.engine_badge.setProperty("tone", "ready")
            self.generate_button.setEnabled(not self._busy and self.model_combo.currentData() is not None)
        else:
            self.engine_badge.setText("Engine offline")
            self.engine_badge.setProperty("tone", "error")
            self.generate_button.setEnabled(False)
            if message:
                self.set_error(message)
        style = self.engine_badge.style()
        style.unpolish(self.engine_badge)
        style.polish(self.engine_badge)

    def set_error(self, message: str) -> None:
        if message:
            self.error_label.setText(message)
            if hasattr(self, "progress_panel"):
                self.progress_panel.show_notice(message)
        elif hasattr(self, "progress_panel"):
            self.error_label.clear()
            self.progress_panel.clear_notice()

    def _open_output_folder(self) -> None:
        folder = self._last_folder or self.folder_edit.text().strip()
        if folder:
            QDesktopServices.openUrl(QUrl.fromLocalFile(folder))

    def show_last_export_from(self, path_text: str) -> None:
        path = Path(path_text)
        self.last_name.setText(path.name)
        self.last_path.setText(str(path))
        self.last_path.setToolTip(str(path))
        self.open_folder_button.setEnabled(True)
        self._last_folder = str(path.parent)
