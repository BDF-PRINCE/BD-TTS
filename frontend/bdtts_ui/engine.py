"""QProcess client for the Rust JSON-lines engine bridge.

All synthesis lives in that child process. This object only writes commands and
turns stdout lines into Qt signals, so even a book-length export cannot stall
the frame clock.
"""

from __future__ import annotations

import json
import uuid
from typing import Any

from PySide6.QtCore import QObject, QProcess, QTimer, Signal

from . import paths


class EngineProcess(QObject):
    ready = Signal(dict)
    event = Signal(dict)
    failed = Signal(str)
    state = Signal(str, str)  # tone, text

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._process: QProcess | None = None
        self._buffer = b""
        self._hello: dict[str, Any] | None = None
        self._closing = False
        self._restarting = False
        self._last_stderr = ""
        self._job_counter = 0

    # -- lifecycle ---------------------------------------------------------

    @property
    def running(self) -> bool:
        return self._process is not None and self._process.state() != QProcess.ProcessState.NotRunning

    @property
    def hello(self) -> dict[str, Any] | None:
        return self._hello

    @property
    def binary(self):
        return paths.engine_binary()

    def new_job_id(self, prefix: str = "job") -> str:
        self._job_counter += 1
        return f"{prefix}-{uuid.uuid4().hex[:8]}-{self._job_counter}"

    def start(self) -> None:
        if self.running:
            return
        binary = paths.engine_binary()
        if binary is None or not binary.is_file():
            self.state.emit("error", "Engine binary not found")
            self.failed.emit(
                "The Rust engine bridge was not found. " + paths.engine_hint()
            )
            return
        process = QProcess(self)
        process.setProgram(str(binary))
        process.setArguments(["--engine-bridge"])
        process.setProcessChannelMode(QProcess.ProcessChannelMode.SeparateChannels)
        process.started.connect(self._on_started)
        process.readyReadStandardOutput.connect(self._on_stdout)
        process.readyReadStandardError.connect(self._on_stderr)
        process.errorOccurred.connect(self._on_error)
        process.finished.connect(self._on_finished)
        self._process = process
        self._buffer = b""
        self._hello = None
        self._closing = False
        self._restarting = False
        self.state.emit("processing", "Starting engine…")
        # No waitForStarted: Qt reports readiness and failures asynchronously,
        # so even process startup never blocks the frame clock.
        process.start()

    def stop(self, block_ms: int = 0) -> None:
        self._closing = True
        process = self._process
        if process is None:
            return
        if process.state() != QProcess.ProcessState.NotRunning:
            self._send_raw({"cmd": "shutdown"})
            try:
                process.closeWriteChannel()
            except RuntimeError:
                pass
            if block_ms > 0:
                if not process.waitForFinished(block_ms):
                    process.kill()
                    process.waitForFinished(250)
            else:
                QTimer.singleShot(1_500, self._terminate_if_running)
        self.state.emit("offline", "Engine stopped")

    def restart(self) -> None:
        self._restarting = True
        old = self._process
        if old is not None and old.state() != QProcess.ProcessState.NotRunning:
            old.kill()
        self._process = None
        self._hello = None
        QTimer.singleShot(150, self._start_after_restart)

    def _start_after_restart(self) -> None:
        self._restarting = False
        self._closing = False
        self.start()

    def _terminate_if_running(self) -> None:
        if self._closing and self._process is not None and self.running:
            self._process.kill()

    # -- commands ----------------------------------------------------------

    def send(self, payload: dict[str, Any]) -> bool:
        if not self.running:
            return False
        return self._send_raw(payload)

    def _send_raw(self, payload: dict[str, Any]) -> bool:
        process = self._process
        if process is None or process.state() == QProcess.ProcessState.NotRunning:
            return False
        data = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8") + b"\n"
        return process.write(data) >= 0

    def generate(self, request: dict[str, Any], job_id: str | None = None) -> str | None:
        if not self.running:
            return None
        identifier = job_id or self.new_job_id()
        if not self.send({"cmd": "generate", "job_id": identifier, "request": request}):
            return None
        return identifier

    def cancel(self) -> None:
        self.send({"cmd": "cancel"})

    def rescan(self) -> None:
        self.send({"cmd": "rescan"})

    # -- QProcess slots ----------------------------------------------------

    def _on_started(self) -> None:
        self.state.emit("processing", "Loading engine…")

    def _on_stdout(self) -> None:
        process = self._process
        if process is None:
            return
        chunk = bytes(process.readAllStandardOutput())
        if not chunk:
            return
        self._buffer += chunk
        while b"\n" in self._buffer:
            line, self._buffer = self._buffer.split(b"\n", 1)
            self._consume_line(line)

    def _consume_line(self, line: bytes) -> None:
        text = line.decode("utf-8", errors="replace").strip()
        if not text:
            return
        try:
            payload = json.loads(text)
        except ValueError:
            return
        if not isinstance(payload, dict):
            return
        event = payload.get("event")
        if event == "hello":
            self._hello = payload
            models = payload.get("models") or []
            self.state.emit("ready" if models else "error", "Ready" if models else "No model found")
            self.ready.emit(payload)
        elif event == "bye":
            return
        else:
            self.event.emit(payload)

    def _on_stderr(self) -> None:
        process = self._process
        if process is None:
            return
        text = bytes(process.readAllStandardError()).decode("utf-8", errors="replace").strip()
        if text:
            self._last_stderr = text[-4_000:]

    def _on_error(self, error: QProcess.ProcessError) -> None:
        if self._closing or self._restarting:
            return
        if error == QProcess.ProcessError.FailedToStart:
            self.state.emit("error", "Engine failed to start")
            self.failed.emit("The engine bridge could not start. " + paths.engine_hint())
        elif error == QProcess.ProcessError.Crashed:
            self.state.emit("error", "Engine crashed")
            self.failed.emit(self._last_stderr or "The engine process crashed.")

    def _on_finished(self, exit_code: int, _status) -> None:
        process = self._process
        if self._restarting:
            return
        if process is not None:
            try:
                self._on_stdout()
            except RuntimeError:
                pass
        if self._closing:
            self.state.emit("offline", "Engine stopped")
            return
        self.state.emit("error", "Engine stopped")
        self.failed.emit(
            self._last_stderr
            or f"The engine stopped unexpectedly (exit code {exit_code}). Reopen BD-TTS to restart it."
        )
