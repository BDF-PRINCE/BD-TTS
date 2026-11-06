"""Launch the PySide6 frontend from a source checkout."""

from __future__ import annotations

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from bdtts_ui.app import main  # noqa: E402

if __name__ == "__main__":
    raise SystemExit(main())
