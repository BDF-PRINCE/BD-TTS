"""Process entry point for the PySide6 frontend."""

from __future__ import annotations

import os
import sys

from PySide6.QtCore import QThreadPool
from PySide6.QtWidgets import QApplication

from .main_window import MainWindow
from .theme import apply_theme


def main() -> int:
    app = QApplication(sys.argv)
    app.setApplicationName("BD-TTS")
    app.setApplicationDisplayName("BD-TTS — Kokoro Studio")
    app.setOrganizationName("BD-TTS")
    app.setDesktopFileName("bd-tts")
    apply_theme(app)
    threads = max(2, min(4, (os.cpu_count() or 2)))
    QThreadPool.globalInstance().setMaxThreadCount(threads)
    window = MainWindow()
    window.show()
    return app.exec()


if __name__ == "__main__":
    raise SystemExit(main())
