"""Filesystem locations used by the PySide6 frontend.

These deliberately match the Rust engine: data in ``%APPDATA%/BD-TTS``, cache
and manifests in ``%LOCALAPPDATA%/BD-TTS`` and models beside the config. The
frontend only reads paths the engine already owns; it never invents a second
project format. Environment overrides make the UI testable in a temporary
folder without touching the user's real exports.
"""

from __future__ import annotations

import os
import re
import sys
from pathlib import Path

APP_DIR_NAME = "BD-TTS"
_CREATED_IN_NAME = re.compile(r"(?P<created>20\d{6}-\d{6})(?:-(?P<serial>\d+))?")


def _env_path(name: str) -> Path | None:
    value = os.environ.get(name)
    if value and value.strip():
        return Path(value.strip()).expanduser()
    return None


def data_dir() -> Path:
    override = _env_path("BD_TTS_DATA_DIR")
    if override is not None:
        return override
    if sys.platform == "win32":
        root = os.environ.get("APPDATA")
        if root:
            return Path(root) / APP_DIR_NAME
    elif sys.platform == "darwin":
        return Path.home() / "Library" / "Application Support" / APP_DIR_NAME
    else:
        root = os.environ.get("XDG_DATA_HOME")
        if root:
            return Path(root) / APP_DIR_NAME
    return Path.home() / APP_DIR_NAME


def cache_dir() -> Path:
    override = _env_path("BD_TTS_CACHE_DIR")
    if override is not None:
        return override
    if sys.platform == "win32":
        root = os.environ.get("LOCALAPPDATA")
        if root:
            return Path(root) / APP_DIR_NAME
    elif sys.platform == "darwin":
        return Path.home() / "Library" / "Caches" / APP_DIR_NAME
    else:
        root = os.environ.get("XDG_CACHE_HOME")
        if root:
            return Path(root) / APP_DIR_NAME
    return data_dir() / "cache"


def manifest_dir() -> Path:
    return cache_dir() / "manifests"


def models_dir() -> Path:
    override = _env_path("BD_TTS_MODELS")
    return override if override is not None else data_dir() / "models"


def export_dir() -> Path:
    override = _env_path("BD_TTS_EXPORT_DIR")
    if override is not None:
        return override
    music = Path.home() / "Music"
    return music if music.is_dir() else Path.home()


def benchmark_history_path() -> Path:
    override = _env_path("BD_TTS_BENCHMARKS")
    return override if override is not None else data_dir() / "benchmarks-pyside.json"


def log_dir() -> Path:
    return data_dir() / "logs"


def project_root() -> Path:
    # frontend/bdtts_ui/paths.py -> frontend/bdtts_ui -> frontend -> project.
    return Path(__file__).resolve().parents[2]


def target_dirs() -> list[Path]:
    """Every directory Cargo may have written to, most specific first.

    ``CARGO_TARGET_DIR`` wins, then a ``target-dir`` set in
    ``.cargo/config.toml`` (this checkout builds outside the repo because its
    path contains a space), then the default ``target`` folder.
    """
    root = project_root()
    dirs: list[Path] = []
    override = _env_path("CARGO_TARGET_DIR")
    if override is not None:
        dirs.append(override)
    try:
        config = (root / ".cargo" / "config.toml").read_text(encoding="utf-8")
    except OSError:
        config = ""
    match = re.search(r'^\s*target-dir\s*=\s*"([^"]+)"', config, re.MULTILINE)
    if match:
        configured = Path(match.group(1)).expanduser()
        dirs.append(configured if configured.is_absolute() else (root / configured).resolve())
    dirs.append(root / "target")
    return dirs


def engine_binary() -> Path | None:
    override = _env_path("BD_TTS_ENGINE")
    if override is not None:
        return override
    suffix = ".exe" if sys.platform == "win32" else ""
    root = project_root()
    candidates: list[Path] = []
    for directory in target_dirs():
        candidates.append(directory / "release" / f"bd-tts{suffix}")
        candidates.append(directory / "debug" / f"bd-tts{suffix}")
    candidates.append(root / "dist" / "BD-TTS" / f"BD-TTS{suffix}")
    candidates.append(root / "dist" / f"BD-TTS{suffix}")
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return None


def engine_hint() -> str:
    return "Build the bridge with `cargo build --release`, then reopen BD-TTS."


def latest_manifest_path(directory: Path | None = None) -> Path | None:
    """Newest manifest without reading every JSON payload on launch.

    Rust names manifests with their creation timestamp, so the filename is the
    authoritative sort key. Reading only the candidate chosen by that key keeps
    launch instant even on a large history.
    """
    root = directory or manifest_dir()
    try:
        entries = [path for path in root.iterdir() if path.suffix.lower() == ".json" and path.is_file()]
    except OSError:
        return None
    if not entries:
        return None

    def sort_key(path: Path) -> tuple[str, int, int]:
        match = _CREATED_IN_NAME.search(path.stem)
        created = match.group("created") if match else ""
        serial = int(match.group("serial") or "0") if match else 0
        try:
            touched = path.stat().st_mtime_ns
        except OSError:
            touched = 0
        return (created, serial, touched)

    entries.sort(key=sort_key, reverse=True)
    return entries[0]


def manifest_sort_key(path: Path) -> tuple[str, int, int]:
    match = _CREATED_IN_NAME.search(path.stem)
    created = match.group("created") if match else ""
    serial = int(match.group("serial") or "0") if match else 0
    try:
        touched = path.stat().st_mtime_ns
    except OSError:
        touched = 0
    return (created, serial, touched)
