"""The application shell: sidebar, four pages and the fixed status bar."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from PySide6.QtCore import QSize, QTimer, Qt
from PySide6.QtGui import QColor, QCloseEvent, QKeySequence, QPixmap, QShortcut
from PySide6.QtWidgets import (
    QApplication,
    QButtonGroup,
    QFrame,
    QHBoxLayout,
    QLabel,
    QMainWindow,
    QStackedWidget,
    QToolButton,
    QVBoxLayout,
    QWidget,
)

from . import paths
from .engine import EngineProcess
from .pages import BenchmarksPage, CaptionsPage, GeneratorPage, ProductionQueuePage
from .theme import TOKENS, IconCache
from .widgets import GlobalStatusBar, text_label
from .workers import SystemSampler

NAVIGATION = (
    ("generator", "Generator", "generator"),
    ("captions", "Captions Editor", "captions"),
    ("queue", "Production Queue", "queue"),
    ("benchmarks", "Benchmarks", "benchmark"),
)


class MainWindow(QMainWindow):
    def __init__(self, *, start_engine: bool = True, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setWindowTitle("BD-TTS — Kokoro Studio")
        self.setMinimumSize(1080, 720)
        self._engine_ready = False
        self._active: dict[str, Any] | None = None
        self._start_engine = start_engine
        self._page_index = 0

        screen = QApplication.primaryScreen()
        if screen is not None:
            available = screen.availableGeometry()
            width = min(1420, max(1080, available.width() - 80))
            height = min(900, max(700, available.height() - 80))
            self.resize(width, height)
        else:
            self.resize(1380, 880)

        root = QWidget()
        root.setObjectName("AppRoot")
        self.setCentralWidget(root)
        root_layout = QVBoxLayout(root)
        root_layout.setContentsMargins(0, 0, 0, 0)
        root_layout.setSpacing(0)

        body = QWidget()
        body_layout = QHBoxLayout(body)
        body_layout.setContentsMargins(0, 0, 0, 0)
        body_layout.setSpacing(0)
        root_layout.addWidget(body, 1)

        self.sidebar = QFrame()
        self.sidebar.setObjectName("Sidebar")
        self.sidebar.setFixedWidth(224)
        sidebar = QVBoxLayout(self.sidebar)
        sidebar.setContentsMargins(16, 24, 16, 20)
        sidebar.setSpacing(8)
        brand_row = QHBoxLayout()
        brand_row.setContentsMargins(0, 0, 0, 0)
        brand_row.setSpacing(10)
        logo = QFrame()
        logo.setObjectName("Logo")
        logo.setFixedSize(38, 38)
        logo_layout = QHBoxLayout(logo)
        logo_layout.setContentsMargins(6, 6, 6, 6)
        logo_mark = QLabel()
        logo_mark.setPixmap(IconCache._pixmap("generator", QColor(TOKENS["accent"]), 26))
        logo_mark.setFixedSize(26, 26)
        logo_layout.addWidget(logo_mark)
        brand_row.addWidget(logo)
        brand_text = QVBoxLayout()
        brand_text.setContentsMargins(0, 0, 0, 0)
        brand_text.setSpacing(0)
        brand_text.addWidget(text_label("BD-TTS", "Brand"))
        brand_text.addWidget(text_label("KOKORO STUDIO", "BrandSub"))
        brand_row.addLayout(brand_text, 1)
        sidebar.addLayout(brand_row)
        sidebar.addSpacing(20)
        sidebar.addWidget(text_label("WORKSPACE", "Kicker"))
        sidebar.addSpacing(2)

        self.nav_group = QButtonGroup(self)
        self.nav_group.setExclusive(True)
        self.nav_buttons: list[QToolButton] = []
        for index, (key, label, icon) in enumerate(NAVIGATION):
            button = QToolButton()
            button.setObjectName("NavButton")
            button.setText(label)
            button.setToolButtonStyle(Qt.ToolButtonStyle.ToolButtonTextBesideIcon)
            button.setIcon(IconCache.icon(icon, TOKENS["faint"], 18))
            button.setIconSize(QSize(18, 18))
            button.setCheckable(True)
            button.setCursor(Qt.CursorShape.PointingHandCursor)
            button.setSizePolicy(button.sizePolicy().horizontalPolicy(), button.sizePolicy().verticalPolicy())
            button.setMinimumHeight(44)
            if index == 0:
                button.setChecked(True)
            self.nav_group.addButton(button, index)
            self.nav_buttons.append(button)
            sidebar.addWidget(button)
            button.toggled.connect(self._nav_icon_handler(button, icon))
            shortcut = QShortcut(QKeySequence(f"Ctrl+{index + 1}"), self)
            shortcut.activated.connect(lambda idx=index: self.navigate(idx))
        self.nav_group.idClicked.connect(self.navigate)
        sidebar.addStretch(1)
        sidebar.addWidget(text_label("LOCAL ENGINE", "Kicker"))
        self.sidebar_state = text_label("Starting…", "StatusDetail")
        sidebar.addWidget(self.sidebar_state)
        sidebar.addSpacing(4)
        sidebar.addWidget(text_label("BD-TTS 0.4.0 · PySide6", "StatusDetail"))
        body_layout.addWidget(self.sidebar)

        self.stack = QStackedWidget()
        self.generator = GeneratorPage()
        self.captions = CaptionsPage()
        self.queue = ProductionQueuePage()
        self.benchmarks = BenchmarksPage()
        for page in (self.generator, self.captions, self.queue, self.benchmarks):
            self.stack.addWidget(page)
        body_layout.addWidget(self.stack, 1)

        self.status_bar = GlobalStatusBar()
        root_layout.addWidget(self.status_bar)

        self.engine = EngineProcess(self)
        self.sampler = SystemSampler(self)
        self.engine.ready.connect(self._on_engine_ready)
        self.engine.event.connect(self._on_engine_event)
        self.engine.failed.connect(self._on_engine_failed)
        self.engine.state.connect(self._on_engine_state)
        self.sampler.sampled.connect(self.status_bar.set_metrics)
        self.status_bar.restart_requested.connect(self._restart_engine)

        self.generator.generate_requested.connect(self._start_generator)
        self.generator.cancel_requested.connect(self._cancel_active)
        self.queue.run_requested.connect(self._start_queue_job)
        self.queue.cancel_requested.connect(self._cancel_active)

        self.stack.setCurrentIndex(0)
        QTimer.singleShot(0, self._startup)

    def _nav_icon_handler(self, button: QToolButton, name: str):
        def update(checked: bool) -> None:
            button.setIcon(IconCache.icon(name, TOKENS["accent"] if checked else TOKENS["faint"], 18))

        return update

    def _startup(self) -> None:
        self.sampler.start()
        self.status_bar.set_status("processing", "Starting engine…")
        self.sidebar_state.setText("Starting…")
        if self._start_engine:
            self.engine.start()
        else:
            self.status_bar.set_status("offline", "Engine disabled")
            self.sidebar_state.setText("Engine disabled")

    def navigate(self, index: int) -> None:
        if not 0 <= index < self.stack.count():
            return
        self._page_index = index
        self.stack.setCurrentIndex(index)
        button = self.nav_buttons[index]
        if not button.isChecked():
            button.setChecked(True)
        self._update_window_title()

    def _update_window_title(self) -> None:
        label = NAVIGATION[self._page_index][1] if 0 <= self._page_index < len(NAVIGATION) else ""
        self.setWindowTitle(f"BD-TTS — {label}")

    # -- engine lifecycle --------------------------------------------------

    def _on_engine_ready(self, hello: dict[str, Any]) -> None:
        self._engine_ready = True
        version = str(hello.get("version", "0.4.0"))
        self.status_bar.set_engine_version(version)
        self.status_bar.set_engine_detail("LOCAL ENGINE")
        self.sidebar_state.setText("Connected")
        self.generator.set_catalog(hello)
        self.queue.set_catalog(hello)
        models = hello.get("models") or []
        if models:
            self.status_bar.set_status("ready", "Ready", version)
            self.generator.set_engine_available(True)
            self.queue.set_engine_available(True)
        else:
            self.status_bar.set_status("error", "No Kokoro model found", version)
            self.generator.set_engine_available(False)
            self.queue.set_engine_available(False)
        default_folder = str(hello.get("export_dir") or paths.export_dir())
        if default_folder:
            self.generator.folder_edit.setPlaceholderText(default_folder)
        manifest = hello.get("latest_manifest")
        if isinstance(manifest, dict):
            path = manifest.get("path")
            if path:
                self.captions.load_from_path(Path(str(path)))
        self._update_window_title()

    def _on_engine_state(self, tone: str, text: str) -> None:
        self.sidebar_state.setText(text)
        if self._active is not None and tone in ("processing", "ready"):
            return
        if tone == "ready":
            self.status_bar.set_status("ready", "Ready")
        elif tone == "processing":
            self.status_bar.set_status("processing", text)
        elif tone == "error":
            self.status_bar.set_status("error", text)
        elif tone == "offline":
            self.status_bar.set_status("offline", text)

    def _on_engine_failed(self, message: str) -> None:
        self._engine_ready = False
        self.status_bar.set_status("error", "Engine offline")
        self.status_bar.set_engine_detail("OFFLINE")
        self.generator.set_engine_available(False, message)
        self.queue.set_engine_available(False)
        if self._active is not None:
            source = self._active.get("source")
            if source == "queue":
                self.queue.mark_failed(str(self._active.get("queue_job_id", "")), message)
            else:
                self.generator.fail_job(message)
            self._active = None
        self.sidebar_state.setText("Engine offline")

    def _restart_engine(self) -> None:
        if self._active is not None:
            source = self._active.get("source")
            if source == "queue":
                self.queue.mark_failed(str(self._active.get("queue_job_id", "")), "Engine restarting.")
            else:
                self.generator.fail_job("Engine restarting.")
            self._active = None
        self._engine_ready = False
        self.status_bar.set_status("processing", "Restarting engine…")
        self.sidebar_state.setText("Restarting…")
        self.engine.restart()

    # -- job orchestration -------------------------------------------------

    def _model_label(self, model_id: str) -> str:
        hello = self.engine.hello or {}
        for model in hello.get("models", []):
            if isinstance(model, dict) and str(model.get("id", "")) == str(model_id):
                return str(model.get("display", "Kokoro"))
        return "Kokoro"

    def _start_generator(self, request: dict[str, Any]) -> None:
        if self._active is not None:
            self.generator.set_error("Another export is already running.")
            return
        if self.queue.running:
            self.generator.set_error("Pause the Production Queue before generating a single script.")
            return
        if not self._engine_ready or not self.engine.running:
            message = "The local engine is offline. Restart it from the status bar."
            self.generator.fail_job(message)
            self.status_bar.set_status("error", "Engine offline")
            return
        job_id = self.engine.new_job_id("generator")
        started = self.engine.generate(request, job_id)
        if not started:
            self.generator.fail_job("The engine did not accept the job.")
            return
        self._active = {
            "source": "generator",
            "job_id": started,
            "voice": str(request.get("voice", "")),
            "model": self._model_label(str(request.get("model_id", ""))),
        }
        self.generator.begin_job()
        self.benchmarks.begin_job()
        self.status_bar.set_status("processing", "Processing 0%")

    def _start_queue_job(self, request: dict[str, Any], row: int, queue_job_id: str) -> None:
        if self._active is not None:
            self.queue.deny_start("Another export is already running")
            return
        if not self._engine_ready or not self.engine.running:
            self.queue.deny_start("Engine offline")
            self.status_bar.set_status("error", "Engine offline")
            return
        engine_job_id = self.engine.new_job_id("queue")
        started = self.engine.generate(request, engine_job_id)
        if not started:
            self.queue.mark_failed(queue_job_id, "The engine did not accept the job.")
            self.status_bar.set_status("error", "Engine did not accept the job")
            return
        self._active = {
            "source": "queue",
            "job_id": started,
            "queue_job_id": queue_job_id,
            "row": row,
            "voice": str(request.get("voice", "")),
            "model": self._model_label(str(request.get("model_id", ""))),
        }
        self.benchmarks.begin_job()
        self.status_bar.set_status("processing", "Processing 0%")

    def _cancel_active(self) -> None:
        if self._active is None:
            return
        self.status_bar.set_status("processing", "Cancelling…")
        self.engine.cancel()

    def _on_engine_event(self, event: dict[str, Any]) -> None:
        name = str(event.get("event", ""))
        if name == "models":
            models = [model for model in event.get("models", []) if isinstance(model, dict)]
            self.generator.update_models(models)
            self.queue.update_models(models)
            return
        if name == "loading":
            if self._active is None:
                return
            self.status_bar.set_status("processing", "Loading model…")
            return
        if self._active is None:
            return
        if str(event.get("job_id", "")) != str(self._active.get("job_id", "")):
            return
        if name == "job_started":
            self.status_bar.set_status("processing", "Processing 0%")
        elif name == "progress":
            if self._active.get("source") == "generator":
                self.generator.apply_progress(event)
            self.benchmarks.on_progress(event)
            percent = float(event.get("percent", 0.0) or 0.0) * 100.0
            self.status_bar.set_status("processing", f"Processing {percent:.0f}%")
        elif name == "finished":
            voice = str(self._active.get("voice", ""))
            model = str(self._active.get("model", "Kokoro"))
            source = self._active.get("source")
            if source == "queue":
                self.queue.mark_finished(str(self._active.get("queue_job_id", "")), event)
            else:
                self.generator.finish_job(event)
            output = str(event.get("path", ""))
            if output:
                self.generator.show_last_export_from(output)
            stats = event.get("stats") if isinstance(event.get("stats"), dict) else {}
            self.benchmarks.on_finished(stats, voice, model)
            manifest_path = event.get("manifest_path")
            if manifest_path:
                self.captions.load_from_path(Path(str(manifest_path)))
            else:
                self.captions.refresh_latest()
            self._active = None
            self.status_bar.set_status("ready", "Ready")
        elif name == "cancelled":
            source = self._active.get("source")
            if source == "queue":
                self.queue.mark_cancelled(str(self._active.get("queue_job_id", "")))
            else:
                self.generator.cancelled()
            self._active = None
            self.status_bar.set_status("ready", "Cancelled")
        elif name == "failed":
            message = str(event.get("message", "The export failed."))
            source = self._active.get("source")
            if source == "queue":
                self.queue.mark_failed(str(self._active.get("queue_job_id", "")), message)
            else:
                self.generator.fail_job(message)
            self._active = None
            self.status_bar.set_status("error", "Generation failed")
        elif name == "bye":
            if not self._active:
                self._engine_ready = False

    def shutdown(self) -> None:
        self.sampler.stop()
        self.captions.shutdown()
        self.benchmarks.save_now()
        self.engine.stop(block_ms=700)

    def closeEvent(self, event: QCloseEvent) -> None:  # noqa: N802
        self.shutdown()
        event.accept()
