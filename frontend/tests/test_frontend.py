"""Offscreen acceptance tests for the PySide6 frontend.

Run with:
    .venv/Scripts/python -m unittest discover -s frontend/tests -v
"""

from __future__ import annotations

import json
import math
import os
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import wave
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

FRONTEND = Path(__file__).resolve().parents[1]
if str(FRONTEND) not in sys.path:
    sys.path.insert(0, str(FRONTEND))

from PySide6.QtCore import QEventLoop, QThreadPool, QTimer  # noqa: E402
from PySide6.QtWidgets import QApplication, QListView  # noqa: E402

from bdtts_ui import paths  # noqa: E402
from bdtts_ui.models import (  # noqa: E402
    CaptionListModel,
    Chunk,
    Cue,
    CueSettings,
    ManifestSnapshot,
    build_cues,
    chunk_words,
    load_manifest,
    parse_timecode,
)
from bdtts_ui.pages.captions import CaptionsPage  # noqa: E402
from bdtts_ui.theme import TOKENS, Theme, apply_theme  # noqa: E402
from bdtts_ui.widgets import ProgressPanel  # noqa: E402
from bdtts_ui.workers import Task  # noqa: E402


def _write_wav(path: Path, duration_s: float = 2.0, rate: int = 24_000) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    samples = bytearray()
    for index in range(int(duration_s * rate)):
        value = int(8_000 * math.sin(2 * math.pi * 220 * index / rate))
        samples.extend(struct.pack("<h", value))
    with wave.open(str(path), "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(rate)
        handle.writeframes(bytes(samples))


def _write_manifest(
    manifest_dir: Path,
    audio: Path,
    created: str,
    text: str = "Hello there. This is the newest export.",
) -> Path:
    manifest_dir.mkdir(parents=True, exist_ok=True)
    payload = {
        "version": 2,
        "audio": str(audio),
        "sample_rate": 24_000,
        "duration_s": 2.0,
        "text_hash": "0000000000000000",
        "text": text,
        "voice": "af_alloy",
        "speed": 1.0,
        "text_path": "",
        "created": created,
        "chunks": [
            {"text": "Hello there.", "start_s": 0.0, "end_s": 0.9, "paragraph_end": False},
            {"text": "This is the newest export.", "start_s": 1.0, "end_s": 2.0, "paragraph_end": True},
        ],
    }
    target = manifest_dir / f"{audio.stem}-{created}.json"
    target.write_text(json.dumps(payload), encoding="utf-8")
    return target


class DataTests(unittest.TestCase):
    def test_theme_is_one_cached_stylesheet_with_required_palette(self) -> None:
        self.assertEqual(TOKENS["bg"], "#1e1e2e")
        self.assertEqual(TOKENS["surface"], "#313244")
        self.assertEqual(TOKENS["text"], "#cdd6f4")
        self.assertEqual(TOKENS["accent"], "#89b4fa")
        qss = Theme.qss()
        for token in ("#1e1e2e", "#313244", "#cdd6f4", "#89b4fa"):
            self.assertIn(token, qss)
        self.assertNotIn("@", qss)
        self.assertIs(qss, Theme.qss())
        self.assertIn("QFrame#Card", qss)
        self.assertIn("QToolButton#NavButton", qss)

    def test_cue_builder_uses_measured_windows(self) -> None:
        chunk = Chunk("One. Two, three.", 0.0, 3.0, True)
        cues = build_cues(chunk_words(chunk), 3_000, CueSettings())
        self.assertEqual(cues[0].start_ms, 0)
        self.assertEqual(cues[-1].end_ms, 3_000)
        self.assertIn("One.", cues[0].text)
        self.assertTrue(all(cue.end_ms > cue.start_ms for cue in cues))

    def test_manifest_parser_and_timestamp_round_trip(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            audio = Path(temp) / "voice.wav"
            _write_wav(audio)
            path = _write_manifest(Path(temp) / "manifests", audio, "20261105-100000")
            snapshot = load_manifest(path)
            self.assertIsInstance(snapshot, ManifestSnapshot)
            self.assertEqual(snapshot.voice, "af_alloy")
            self.assertEqual(parse_timecode("00:00:01,250"), 1_250)
            self.assertEqual(parse_timecode("1:02"), 62_000)
            self.assertIsNone(parse_timecode("not a time"))

    def test_caption_model_edits_text_and_both_timestamps_atomically(self) -> None:
        model = CaptionListModel([Cue(0, 1_000, "First"), Cue(1_100, 2_000, "Second")])
        row = model.index(0, 0)
        self.assertEqual(model.rowCount(), 2)
        self.assertTrue(model.update_cue(0, 250, 1_500, "Revised"))
        self.assertEqual(model.cue(0), Cue(250, 1_500, "Revised"))
        self.assertFalse(model.update_cue(0, 2_000, 1_000, "Bad"))
        self.assertEqual(model.cue_index_at(800), 0)
        self.assertEqual(model.cue_index_at(2_000), 1)
        self.assertEqual(row.row(), 0)

    def test_latest_manifest_uses_creation_timestamp_not_directory_order(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            audio = root / "voice.wav"
            _write_wav(audio)
            manifests = root / "manifests"
            _write_manifest(manifests, audio, "20260101-000000")
            newer = _write_manifest(manifests, audio, "20261105-120000")
            self.assertEqual(paths.latest_manifest_path(manifests), newer)


class QtTests(unittest.TestCase):
    app: QApplication

    @classmethod
    def setUpClass(cls) -> None:
        cls.app = QApplication.instance() or QApplication([])
        apply_theme(cls.app)

    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(
            prefix="bdtts-ui-test-", ignore_cleanup_errors=True
        )
        root = Path(self.temp.name)
        self.root = root
        self._saved_env: dict[str, str | None] = {}
        overrides = {
            "BD_TTS_DATA_DIR": str(root / "data"),
            "BD_TTS_CACHE_DIR": str(root / "cache"),
            "BD_TTS_EXPORT_DIR": str(root / "exports"),
            "BD_TTS_MODELS": str(root / "models"),
            "BD_TTS_BENCHMARKS": str(root / "data" / "benchmarks.json"),
        }
        for key, value in overrides.items():
            self._saved_env[key] = os.environ.get(key)
            os.environ[key] = value
        if "BD_TTS_ENGINE" in os.environ:
            self._saved_env["BD_TTS_ENGINE"] = os.environ.pop("BD_TTS_ENGINE")
        (root / "cache" / "manifests").mkdir(parents=True, exist_ok=True)
        (root / "exports").mkdir(parents=True, exist_ok=True)
        (root / "data").mkdir(parents=True, exist_ok=True)

    def tearDown(self) -> None:
        self._drain_events(0.05)
        for key, previous in self._saved_env.items():
            if previous is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = previous
        self.temp.cleanup()

    def _drain_events(self, duration: float = 0.12) -> None:
        deadline = time.monotonic() + duration
        while time.monotonic() < deadline:
            self.app.processEvents()
            time.sleep(0.005)

    def _wait_until(self, predicate, timeout: float = 4.0) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.app.processEvents()
            if predicate():
                return True
            time.sleep(0.01)
        return bool(predicate())

    def test_progress_card_recomputes_eta_per_completed_chunk(self) -> None:
        panel = ProgressPanel()
        panel.apply_event(
            {
                "stage": "Synthesising speech",
                "done": 11,
                "total": 17,
                "percent": 11 / 17,
                "elapsed_s": 42.0,
                "remaining_s": 18.4,
                "chars_per_second": 118.0,
                "realtime_factor": 1.7,
            }
        )
        self.assertEqual(panel.percent_label.text(), "65%")
        self.assertEqual(panel.chunk_label.text(), "11 / 17 chunks")
        self.assertEqual(panel.eta_value.text(), "00:18")
        self.assertEqual(panel.elapsed_value.text(), "00:42")
        self.assertIn("118", panel.speed_value.text())
        panel.apply_event(
            {
                "stage": "Synthesising speech",
                "done": 12,
                "total": 17,
                "percent": 12 / 17,
                "elapsed_s": 48.0,
                "remaining_s": 31.0,
                "chars_per_second": 101.0,
            }
        )
        self.assertEqual(panel.eta_value.text(), "00:31")
        panel.deleteLater()

    def test_window_navigation_geometry_and_status_centering(self) -> None:
        from bdtts_ui.main_window import MainWindow

        window = MainWindow(start_engine=False)
        window.resize(1080, 720)
        window.show()
        self._drain_events(0.2)
        self.assertEqual(window.stack.count(), 4)
        for index in range(4):
            window.navigate(index)
            self._drain_events(0.05)
            page = window.stack.currentWidget()
            minimum = page.layout().minimumSize() if page.layout() else page.minimumSizeHint()
            self.assertLessEqual(minimum.width(), page.width(), f"page {index} clips horizontally")
            self.assertLessEqual(minimum.height(), page.height(), f"page {index} clips vertically")
            self.assertLessEqual(page.height(), window.stack.height(), f"page {index} overflows the stack")
            self.assertLessEqual(page.width(), window.stack.width(), f"page {index} overflows the stack")
        self.assertLessEqual(window.minimumSizeHint().height(), 720)
        generator = window.generator
        self.assertGreaterEqual(generator.settings_card.height(), generator.settings_card.minimumSizeHint().height())
        self.assertGreaterEqual(generator.folder_edit.height(), generator.folder_edit.minimumSizeHint().height())
        settings_bottom = generator.settings_card.mapTo(
            generator, generator.settings_card.rect().bottomLeft()
        ).y()
        button_bottom = generator.generate_button.mapTo(
            generator, generator.generate_button.rect().bottomLeft()
        ).y()
        self.assertLessEqual(settings_bottom, generator.height(), "settings card runs below the page")
        self.assertLessEqual(button_bottom, generator.height(), "generate button is clipped")
        queue = window.queue
        self.assertGreaterEqual(queue.add_card.height(), queue.add_card.minimumSizeHint().height())
        self.assertGreaterEqual(queue.folder_edit.height(), queue.folder_edit.minimumSizeHint().height())
        self.assertLessEqual(
            queue.add_card.geometry().bottom(),
            queue.queue_card.geometry().top(),
            "queue cards overlap",
        )
        for width in (1080, 1280, 1600):
            window.resize(width, 760)
            self._drain_events(0.05)
            bar = window.status_bar
            center = bar.center_widget.mapTo(bar, bar.center_widget.rect().center())
            dot = bar.dot.mapTo(bar, bar.dot.rect().center())
            self.assertLessEqual(abs(center.x() - bar.width() / 2.0), 1.0)
            self.assertLessEqual(abs(dot.y() - bar.height() / 2.0), 1.5)
        window.close()
        window.deleteLater()
        self._drain_events(0.1)

    def test_latest_manifest_loads_and_cue_click_seeks(self) -> None:
        audio = self.root / "exports" / "latest.wav"
        _write_wav(audio)
        path = _write_manifest(self.root / "cache" / "manifests", audio, "20261105-153000")
        page = CaptionsPage()
        page.resize(1000, 700)
        page.show()
        page.load_from_path(path)
        loaded = self._wait_until(lambda: page.cue_model.rowCount() > 0, timeout=4.0)
        self.assertTrue(loaded, "caption model did not load")
        self.assertEqual(page.cue_model.rowCount(), 2)
        self.assertIsInstance(page.cue_view, QListView)
        self.assertTrue(page.cue_view.uniformItemSizes())
        self.assertIs(page.cue_view.model(), page.cue_model)
        self.assertTrue(self._wait_until(lambda: bool(page.waveform._peaks), timeout=4.0))
        self.assertGreaterEqual(len(page.waveform._peaks), 20, "waveform is too sparse to be useful")
        page.cue_view.setCurrentIndex(page.cue_model.index(1, 0))
        page._cue_clicked(page.cue_model.index(1, 0))
        self.assertEqual(page.waveform._selected_row, 1)
        self.assertIn("00:01", page.time_label.text())
        page.shutdown()
        page.close()
        page.deleteLater()
        self._drain_events(0.1)

    def test_thread_pool_work_keeps_the_event_loop_responsive(self) -> None:
        ticks: list[float] = []
        result: list[int] = []

        def work() -> int:
            time.sleep(0.28)
            return threading.get_ident()

        loop = QEventLoop()
        timer = QTimer()
        timer.setInterval(16)
        timer.timeout.connect(lambda: ticks.append(time.monotonic()))
        timer.start()
        task = Task(work)
        task.signals.succeeded.connect(lambda ident: (result.append(ident), loop.quit()))
        task.signals.failed.connect(lambda _message: loop.quit())
        QTimer.singleShot(3_000, loop.quit)
        QThreadPool.globalInstance().start(task)
        loop.exec()
        timer.stop()
        self.assertEqual(len(result), 1)
        self.assertNotEqual(result[0], threading.get_ident())
        self.assertGreaterEqual(len(ticks), 5, "GUI timer starved while worker ran")

    def test_engine_bridge_handshake_when_binary_exists(self) -> None:
        binary = paths.engine_binary()
        if binary is None or not binary.is_file():
            self.skipTest("engine bridge binary has not been built")
        bridge_source = FRONTEND.parent / "src" / "bridge.rs"
        if bridge_source.is_file() and binary.stat().st_mtime < bridge_source.stat().st_mtime:
            self.skipTest("engine binary predates the bridge implementation; rebuild first")
        completed = subprocess.run(
            [str(binary), "--engine-bridge"],
            input='{"cmd":"shutdown"}\n',
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        events = []
        for line in completed.stdout.splitlines():
            try:
                events.append(json.loads(line))
            except ValueError:
                continue
        hello = next((event for event in events if event.get("event") == "hello"), None)
        self.assertIsNotNone(hello, completed.stdout)
        self.assertIn("models", hello)
        self.assertIn("manifest_dir", hello)
        self.assertTrue(any(event.get("event") == "bye" for event in events))


if __name__ == "__main__":
    unittest.main()
