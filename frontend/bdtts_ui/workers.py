"""Background work for the frontend.

Nothing expensive is called from a paint or button handler. Waveform decoding
owns a QThread, manifest parsing uses QThreadPool, and the system meter uses the
Windows API directly so the status bar needs no heavyweight dependency.
"""

from __future__ import annotations

import ctypes
import os
import struct
import sys
import wave
from pathlib import Path
from typing import Any, Callable

from PySide6.QtCore import QObject, QRunnable, QThread, QTimer, Signal, Slot


class TaskSignals(QObject):
    succeeded = Signal(object)
    failed = Signal(str)


class Task(QRunnable):
    """A one-shot callable on the global thread pool."""

    def __init__(self, function: Callable[[], Any]) -> None:
        super().__init__()
        self.function = function
        self.signals = TaskSignals()
        self.setAutoDelete(False)

    @Slot()
    def run(self) -> None:
        try:
            result = self.function()
        except Exception as error:  # background boundary: report, never print
            self.signals.failed.emit(str(error))
        else:
            self.signals.succeeded.emit(result)


# ---------------------------------------------------------------------------
# Waveform decoding


def _reduce_peaks(peaks: list[float], limit: int = 1_600) -> list[float]:
    if len(peaks) <= limit:
        return peaks
    bucket = (len(peaks) + limit - 1) // limit
    reduced: list[float] = []
    for start in range(0, len(peaks), bucket):
        part = peaks[start : start + bucket]
        if part:
            reduced.append(max(part))
    return reduced


def _normalise(peaks: list[float]) -> list[float]:
    if not peaks:
        return []
    top = max(peaks)
    if top <= 0:
        return [0.015] * len(peaks)
    return [min(1.0, (value / top) ** 0.72) for value in peaks]


def _decode_with_soundfile(path: Path, interrupted: Callable[[], bool]) -> tuple[list[float], float]:
    import soundfile  # local import keeps startup light and fallback possible

    peaks: list[float] = []
    with soundfile.SoundFile(str(path), "r") as handle:
        rate = int(handle.samplerate)
        frames = int(handle.frames)
        if rate <= 0 or frames <= 0:
            return [], 0.0
        while True:
            if interrupted():
                return [], 0.0
            block = handle.read(16_384, dtype="float32", always_2d=True)
            if block is None or len(block) == 0:
                break
            # One peak per ~43 ms at 24 kHz. Measuring one peak per 16k-frame
            # block would reduce a four-second export to only six bars.
            frame_peaks = abs(block).max(axis=1)
            for start in range(0, len(frame_peaks), 1_024):
                peaks.append(float(frame_peaks[start : start + 1_024].max()))
        duration = frames / float(rate)
    return _normalise(_reduce_peaks(peaks)), duration


def _decode_wave(path: Path, interrupted: Callable[[], bool]) -> tuple[list[float], float]:
    with wave.open(str(path), "rb") as handle:
        channels = handle.getnchannels()
        width = handle.getsampwidth()
        rate = handle.getframerate()
        frames = handle.getnframes()
        if width != 2 and width != 1:
            raise RuntimeError(
                "This WAV uses a sample width the built-in reader does not handle. "
                "Install 'soundfile' for 24/32-bit previews."
            )
        if channels < 1 or rate <= 0 or frames <= 0:
            return [], 0.0
        peaks: list[float] = []
        while True:
            if interrupted():
                return [], 0.0
            raw = handle.readframes(16_384)
            if not raw:
                break
            if width == 1:
                samples = struct.unpack(f"{len(raw)}B", raw)
                levels = [abs(value - 128) / 128.0 for value in samples]
            else:
                samples = struct.unpack(f"<{len(raw) // 2}h", raw)
                levels = [abs(value) / 32768.0 for value in samples]
            group = 1_024 * channels
            for start in range(0, len(levels), group):
                peaks.append(min(1.0, max(levels[start : start + group], default=0.0)))
        duration = frames / float(rate)
    return _normalise(_reduce_peaks(peaks)), duration


class WaveformWorker(QThread):
    """Streams peaks from an audio file without touching the GUI thread."""

    done = Signal(str, object, float)
    failed = Signal(str, str)

    def __init__(self, path: Path, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self.path = path
        self.setObjectName("WaveformWorker")

    def run(self) -> None:
        path = self.path
        interrupted = self.isInterruptionRequested
        errors: list[str] = []
        try:
            peaks, duration = _decode_with_soundfile(path, interrupted)
            if not self.isInterruptionRequested():
                self.done.emit(str(path), peaks, duration)
            return
        except Exception as error:
            errors.append(str(error))
        try:
            peaks, duration = _decode_wave(path, interrupted)
        except Exception as error:
            errors.append(str(error))
            if not self.isInterruptionRequested():
                self.failed.emit(str(path), "; ".join(errors))
            return
        if not self.isInterruptionRequested():
            self.done.emit(str(path), peaks, duration)


# ---------------------------------------------------------------------------
# System metrics


class _WindowsMetrics:
    class FILETIME(ctypes.Structure):
        _fields_ = [
            ("dwLowDateTime", ctypes.c_uint32),
            ("dwHighDateTime", ctypes.c_uint32),
        ]

    class MEMORYSTATUSEX(ctypes.Structure):
        _fields_ = [
            ("dwLength", ctypes.c_ulong),
            ("dwMemoryLoad", ctypes.c_ulong),
            ("ullTotalPhys", ctypes.c_ulonglong),
            ("ullAvailPhys", ctypes.c_ulonglong),
            ("ullTotalPageFile", ctypes.c_ulonglong),
            ("ullAvailPageFile", ctypes.c_ulonglong),
            ("ullTotalVirtual", ctypes.c_ulonglong),
            ("ullAvailVirtual", ctypes.c_ulonglong),
            ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
        ]

    def __init__(self) -> None:
        self.kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        self.kernel32.GetSystemTimes.argtypes = [
            ctypes.POINTER(self.FILETIME),
            ctypes.POINTER(self.FILETIME),
            ctypes.POINTER(self.FILETIME),
        ]
        self.kernel32.GetSystemTimes.restype = ctypes.c_int
        self.kernel32.GlobalMemoryStatusEx.argtypes = [ctypes.POINTER(self.MEMORYSTATUSEX)]
        self.kernel32.GlobalMemoryStatusEx.restype = ctypes.c_int
        self._previous: tuple[int, int] | None = None

    @staticmethod
    def _value(stamp: " _WindowsMetrics.FILETIME") -> int:
        return (int(stamp.dwHighDateTime) << 32) | int(stamp.dwLowDateTime)

    def cpu(self) -> float | None:
        idle = self.FILETIME()
        kernel = self.FILETIME()
        user = self.FILETIME()
        if not self.kernel32.GetSystemTimes(
            ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)
        ):
            return None
        idle_value = self._value(idle)
        total = self._value(kernel) + self._value(user)
        if self._previous is None:
            self._previous = (total, idle_value)
            return None
        previous_total, previous_idle = self._previous
        self._previous = (total, idle_value)
        total_delta = total - previous_total
        idle_delta = idle_value - previous_idle
        if total_delta <= 0:
            return None
        return max(0.0, min(100.0, (1.0 - idle_delta / total_delta) * 100.0))

    def memory(self) -> tuple[float | None, float | None]:
        status = self.MEMORYSTATUSEX()
        status.dwLength = ctypes.sizeof(self.MEMORYSTATUSEX)
        if not self.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
            return None, None
        gib = 1024.0**3
        return (status.ullTotalPhys - status.ullAvailPhys) / gib, status.ullTotalPhys / gib


class _LinuxMetrics:
    def __init__(self) -> None:
        self._previous: tuple[int, int] | None = None

    def cpu(self) -> float | None:
        try:
            first = Path("/proc/stat").read_text(encoding="ascii").splitlines()[0]
            values = [int(value) for value in first.split()[1:]]
        except (OSError, ValueError, IndexError):
            return None
        total = sum(values)
        idle = values[3] + (values[4] if len(values) > 4 else 0)
        if self._previous is None:
            self._previous = (total, idle)
            return None
        previous_total, previous_idle = self._previous
        self._previous = (total, idle)
        delta = total - previous_total
        if delta <= 0:
            return None
        return max(0.0, min(100.0, (1.0 - (idle - previous_idle) / delta) * 100.0))

    def memory(self) -> tuple[float | None, float | None]:
        try:
            fields = {}
            for line in Path("/proc/meminfo").read_text(encoding="ascii").splitlines():
                name, _, rest = line.partition(":")
                fields[name] = int(rest.strip().split()[0])
            total = fields["MemTotal"]
            available = fields.get("MemAvailable", fields.get("MemFree", 0))
        except (OSError, ValueError, KeyError, IndexError):
            return None, None
        gib = 1024.0**2
        return (total - available) / gib, total / gib


class SystemSampler(QObject):
    sampled = Signal(object, object, object)

    def __init__(self, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self._timer = QTimer(self)
        self._timer.setInterval(1_000)
        self._timer.timeout.connect(self.sample)
        self._backend: Any = None
        self._psutil = None
        try:
            import psutil  # type: ignore

            self._psutil = psutil
        except Exception:
            self._psutil = None
        if sys.platform == "win32":
            try:
                self._backend = _WindowsMetrics()
            except Exception:
                self._backend = None
        elif sys.platform.startswith("linux"):
            self._backend = _LinuxMetrics()

    def start(self) -> None:
        self._timer.start()
        QTimer.singleShot(120, self.sample)

    def stop(self) -> None:
        self._timer.stop()

    def sample(self) -> None:
        if self._psutil is not None:
            try:
                cpu = self._psutil.cpu_percent(interval=None)
                memory = self._psutil.virtual_memory()
                used = (memory.total - memory.available) / 1024.0**3
                self.sampled.emit(cpu, used, memory.total / 1024.0**3)
                return
            except Exception:
                self._psutil = None
        if self._backend is None:
            self.sampled.emit(None, None, None)
            return
        try:
            cpu = self._backend.cpu()
            used, total = self._backend.memory()
        except Exception:
            cpu, used, total = None, None, None
        self.sampled.emit(cpu, used, total)
