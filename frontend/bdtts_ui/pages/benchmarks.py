"""Benchmarks: measured runs, live sparklines, virtualized history."""

from __future__ import annotations

import json
import threading
from datetime import datetime
from pathlib import Path
from typing import Any

from PySide6.QtCore import QThreadPool, QTimer, Qt
from PySide6.QtWidgets import (
    QAbstractItemView,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLabel,
    QPushButton,
    QScrollArea,
    QSizePolicy,
    QTableView,
    QVBoxLayout,
    QWidget,
)

from .. import paths
from ..models import BenchmarkTableModel, load_benchmark_runs
from ..widgets import Card, MetricPlot, PageHeader, text_label
from ..workers import Task

_SAVE_LOCK = threading.Lock()


def _write_history(path: Path, runs: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(runs, indent=2, ensure_ascii=False), encoding="utf-8")
    temporary.replace(path)


class BenchmarksPage(QWidget):
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self._cpu_samples: list[float] = []
        self._save_tasks: set[Task] = set()
        self._save_timer = QTimer(self)
        self._save_timer.setSingleShot(True)
        self._save_timer.setInterval(450)
        self._save_timer.timeout.connect(self._save_async)
        self._history_path = paths.benchmark_history_path()

        root = QVBoxLayout(self)
        root.setContentsMargins(24, 24, 24, 24)
        root.setSpacing(24)
        self.header = PageHeader(
            "Benchmarks",
            "Every number is measured by the engine. Live plots update once per completed chunk.",
        )
        self.run_badge = text_label("No runs", "CueCount")
        self.header.add_action(self.run_badge)
        self.clear_button = QPushButton("Clear history")
        self.clear_button.setProperty("variant", "ghost")
        self.clear_button.clicked.connect(self._clear_history)
        self.header.add_action(self.clear_button)
        root.addWidget(self.header)

        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.Shape.NoFrame)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarPolicy.ScrollBarAlwaysOff)
        root.addWidget(self.scroll, 1)

        content = QWidget()
        content.setSizePolicy(QSizePolicy.Policy.Expanding, QSizePolicy.Policy.Preferred)
        self.content_layout = QVBoxLayout(content)
        self.content_layout.setContentsMargins(0, 0, 8, 0)
        self.content_layout.setSpacing(24)
        self.scroll.setWidget(content)

        tiles = QHBoxLayout()
        tiles.setContentsMargins(0, 0, 0, 0)
        tiles.setSpacing(16)
        rtf_tile, self.rtf_value = self._tile("REALTIME FACTOR", "Generated audio per synthesis second")
        cps_tile, self.cps_value = self._tile("THROUGHPUT", "Characters per synthesis second")
        cpu_tile, self.cpu_value = self._tile("CPU LOAD", "Average while the last export ran")
        tiles.addWidget(rtf_tile, 1)
        tiles.addWidget(cps_tile, 1)
        tiles.addWidget(cpu_tile, 1)
        self.content_layout.addLayout(tiles)

        self.plot_card = Card("Live telemetry", "Updates from each measured export progress event.", content)
        plots = QHBoxLayout()
        plots.setContentsMargins(0, 0, 0, 0)
        plots.setSpacing(24)
        self.throughput_plot = MetricPlot("Characters / second", "", "accent")
        self.realtime_plot = MetricPlot("Realtime factor", "×", "green")
        plots.addWidget(self.throughput_plot, 1)
        plots.addWidget(self.realtime_plot, 1)
        self.plot_card.body.addLayout(plots)
        self.content_layout.addWidget(self.plot_card)

        self.history_card = Card(
            "Run history",
            "The latest fifty exports measured by this frontend, newest first.",
            content,
        )
        self._history_model = BenchmarkTableModel(load_benchmark_runs(self._history_path), self)
        self.history = self._history_model
        self.table = QTableView()
        self.table.setModel(self.history)
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.setShowGrid(False)
        self.table.setWordWrap(False)
        self.table.verticalHeader().setVisible(False)
        self.table.verticalHeader().setDefaultSectionSize(38)
        self.table.setHorizontalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        header = self.table.horizontalHeader()
        header.setStretchLastSection(False)
        header.setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        for column in range(1, 8):
            header.setSectionResizeMode(column, QHeaderView.ResizeMode.Fixed)
        for column, width in ((1, 106), (2, 86), (3, 72), (4, 76), (5, 80), (6, 92), (7, 138)):
            header.resizeSection(column, width)
        self.table.setMinimumHeight(248)
        self.history_card.add_body(self.table, 1)
        self.history_empty = text_label(
            "No exports measured yet. Finish a generation and its real numbers appear here.",
            "EmptyState",
        )
        self.history_empty.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.history_card.body.addWidget(self.history_empty)
        self.content_layout.addWidget(self.history_card)
        self.content_layout.addStretch(1)

        self._refresh_history_state()
        if self.history.runs:
            self._show_summary(self.history.runs[0])

    @staticmethod
    def _tile(label: str, detail: str) -> tuple[QFrame, QLabel]:
        frame = QFrame()
        frame.setObjectName("StatTile")
        column = QVBoxLayout(frame)
        column.setContentsMargins(16, 14, 16, 14)
        column.setSpacing(4)
        column.addWidget(text_label(label, "TileLabel"))
        value = text_label("—", "TileValue")
        column.addWidget(value)
        hint = text_label(detail, "TileDetail", wrap=True)
        column.addWidget(hint)
        return frame, value

    def _refresh_history_state(self) -> None:
        count = len(self.history.runs)
        self.run_badge.setText("No runs" if count == 0 else f"{count} run{'s' if count != 1 else ''}")
        self.history_empty.setVisible(count == 0)
        self.table.setVisible(count > 0)

    def _show_summary(self, run: dict[str, Any]) -> None:
        self.rtf_value.setText(f"{float(run.get('realtime_factor', 0.0)):.2f}×")
        self.cps_value.setText(f"{float(run.get('chars_per_second', 0.0)):.0f}")
        cpu = run.get("cpu_percent")
        self.cpu_value.setText("—" if cpu is None else f"{float(cpu):.0f}%")

    def begin_job(self) -> None:
        self._cpu_samples.clear()
        self.throughput_plot.clear()
        self.realtime_plot.clear()
        self.run_badge.setText("Measuring…")
        self.clear_button.setEnabled(True)

    def on_progress(self, event: dict[str, Any]) -> None:
        cps = event.get("chars_per_second")
        if cps is not None:
            self.throughput_plot.append(float(cps))
        rtf = event.get("realtime_factor")
        if rtf is not None:
            self.realtime_plot.append(float(rtf))
        cpu = event.get("cpu_percent")
        if cpu is not None:
            self._cpu_samples.append(float(cpu))

    def on_finished(self, stats: dict[str, Any], voice: str, model: str) -> None:
        cpu = stats.get("cpu_percent")
        if cpu is None and self._cpu_samples:
            cpu = sum(self._cpu_samples) / len(self._cpu_samples)
        run = {
            "when": datetime.now().strftime("%Y-%m-%d %H:%M"),
            "voice": voice,
            "model": model,
            "chars": int(stats.get("chars", 0) or 0),
            "chunks": int(stats.get("chunks", 0) or 0),
            "audio_seconds": float(stats.get("audio_seconds", 0.0) or 0.0),
            "generation_seconds": float(stats.get("generation_seconds", 0.0) or 0.0),
            "realtime_factor": float(stats.get("realtime_factor", 0.0) or 0.0),
            "chars_per_second": float(stats.get("chars_per_second", 0.0) or 0.0),
            "cpu_percent": None if cpu is None else float(cpu),
            "configuration": str(stats.get("configuration", "")),
        }
        self.history.add_run(run)
        self._refresh_history_state()
        self._show_summary(run)
        self._save_timer.start()

    def _clear_history(self) -> None:
        self.history.set_runs([])
        self._refresh_history_state()
        self.rtf_value.setText("—")
        self.cps_value.setText("—")
        self.cpu_value.setText("—")
        self.throughput_plot.clear()
        self.realtime_plot.clear()
        self._save_timer.start()

    def _save_async(self) -> None:
        snapshot = [dict(run) for run in self.history.runs]
        path = self._history_path

        def work() -> None:
            with _SAVE_LOCK:
                _write_history(path, snapshot)

        task = Task(work)
        self._save_tasks.add(task)
        task.signals.succeeded.connect(lambda _result: self._save_tasks.discard(task))
        task.signals.failed.connect(lambda _message: self._save_tasks.discard(task))
        QThreadPool.globalInstance().start(task)

    def save_now(self) -> None:
        """Called on close so a just-finished run is never lost."""
        snapshot = [dict(run) for run in self.history.runs]
        try:
            with _SAVE_LOCK:
                _write_history(self._history_path, snapshot)
        except OSError:
            pass
