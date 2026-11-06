# BD-TTS Packaging Guide

BD-TTS is packaged using [cargo-packager](https://docs.crabnebula.dev/packager/) (v0.11.8) with the `cargo-packager-resource-resolver` crate (v0.1.2) for runtime resource discovery.

## Prerequisites

### Windows
- Rust toolchain (stable)
- [NSIS](https://nsis.sourceforge.io/) installer (the `makensis` command must be in PATH). Download the installer and add its `Bin` directory to PATH, or install via winget: `winget install NSIS.NSIS`
- Optional: WiX Toolset for MSI output

### Linux
- Rust toolchain
- `cargo-packager` CLI
- For `.deb`: `dpkg-deb` (usually bundled with build-essential)
- For AppImage: `appimagetool` or linuxdeploy
- Standard glibc-based distribution (tested on Ubuntu/Debian)

### All platforms
- `cargo packager --release` builds from `vendor/` and `assets/` relative to the project root; those folders must exist (see project structure).

## Commands

### Windows installer (NSIS)
```powershell
# Release build + NSIS installer -> dist/installers/bd-tts-<version>-setup.exe
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1

# Or manually:
cargo build --release
cargo packager --release
```

The Windows script also checks for NSIS and cargo-packager and installs cargo-packager if missing.

### Linux deb + AppImage
```bash
# On Linux or WSL2
bash scripts/package-linux.sh

# Or manually:
cargo build --release
cargo packager --release
```

### Portable zip (legacy script, untouched)
`scripts/package.ps1` remains the portable zip builder; it copies the release exe plus vendored DLLs into `dist/BD-TTS/` without an installer.

## Resource layout per format

| Format   | Binary location | Resources location | Notes |
|----------|----------------|-------------------|-------|
| NSIS     | `<install dir>\bd-tts.exe` | Same folder as exe: `onnxruntime.dll`, `espeak-ng-data\` | Resources are placed next to the executable. |
| .deb     | `/usr/bin/bd-tts` | `/usr/lib/bd-tts/`: `libonnxruntime.so` (if bundled), `espeak-ng-data/` | The `.deb` declares `libespeak-ng3` as a dependency and does not bundle espeak-ng itself; onnxruntime is bundled because no distro package is assumed. |
| AppImage | FUSE mount at runtime; `AppRun` launches the binary | Bundled inside the image under the app's resource dir; `libespeak-ng.so` and `libonnxruntime.so` are included | libs are resolved via `find -L /usr/lib* -name ...` by linuxdeploy when listed in `AppImageConfig.libs`; those found system-wide are used, vendored copies are fallbacks. |

### Why espeak-ng is a deb dependency, not bundled
espeak-ng is distributed in Debian/Ubuntu/Fedora package repositories as `libespeak-ng3` (runtime) and `espeak-ng` (data/tools). Bundling the library itself is discouraged in `.deb` packaging because:
- It is already a system library on most target distros, so bundling would duplicate it.
- The library is LGPL, which permits and expects system-library use.
- A system dependency reduces package size and keeps the app in sync with distro security updates.

Bundling is still used for the AppImage (self-contained) and NSIS (Windows has no system espeak-ng), and for onnxruntime on all platforms (no distro package is assumed; onnxruntime is not in standard repos).

## Licensing note

- **espeak-ng**: GPL-3.0 (with the runtime library sometimes shipped under LGPL in some distributions). For personal use there is no practical issue. If you distribute the app (Windows installer, deb, or AppImage), espeak-ng’s copyleft obligations may apply: the `.deb` depends on the system `libespeak-ng3` package rather than bundling the GPL code, which is the safer path. Confirm the exact license of whichever espeak-ng build you ship and comply with its terms.
- **LAME (mp3lame-encoder)**: LGPL. Fine for personal use. If distributed, LGPL obligations (shared-library linking, allowing replacement of the library, providing source/object for the library) apply to the LAME portion.
- **onnxruntime**: Apache-2.0 with some MIT/BSD components. Generally permissive.
- **BD-TTS itself**: MIT (see `Cargo.toml`).

If you plan to distribute, review the licenses of espeak-ng, LAME, and onnxruntime in detail and consider bundling only what is permitted.

## Unsigned installer note

The NSIS installer produced by cargo-packager is **unsigned** by default. Windows may show a SmartScreen warning or “unknown publisher” prompt when running `bd-tts-<version>-setup.exe` for the first time on a new machine. To remove that:
- Sign the installer with an EV or standard code-signing certificate, or
- Distribute the portable zip (`scripts/package.ps1`) instead during development/testing.

On Linux, `.deb` packages are installed via `sudo dpkg -i` and a local AppImage is executed directly; neither requires signing for personal use, although a distro package repository or signed AppImage can improve trust.

## Runtime paths (cargo-packager-resource-resolver)

The app uses `cargo-packager-resource-resolver` to locate bundled resources at runtime. It resolves the resource root for the current package format and searches inside it. When a resource is missing, the app logs each path searched and returns a clear error instead of panicking.

Resource resolution order (implementation uses `resources_dir(format)` then searches known subpaths):
1. **cargo run (dev)**: project-relative `vendor/` and asset folders as today (no packager metadata at dev time; resolver may fall back to a sensible default or return the project root).
2. **NSIS install**: resources next to the executable (`<install>\onnxruntime.dll`, `<install>\espeak-ng-data`).
3. **.deb install**: `/usr/lib/bd-tts/` for vendored resources; system `libespeak-ng` via the linker; espeak-ng data via system paths.
4. **AppImage**: mounted image’s resource dir; bundled libs inside the image.

For concrete paths your app should search, see the resource resolver docs: [cargo-packager-resource-resolver](https://docs.rs/cargo-packager-resource-resolver) and [cargo-packager configuration](https://docs.crabnebula.dev/packager/configuration/).

## Resource path correctness

The installer configuration must point at the checked-in espeak tree:
`vendor/espeak/espeak-ng-data/`. A regression test in `src/app.rs` fails if
`Packager.toml` drifts from that path or back to the old nonexistent one.

## Files involved

- `Packager.toml` — cargo-packager configuration (product name, identifier, version, formats, icons, resources, deb deps).
- `scripts/package-windows.ps1` — Windows build + NSIS installer script.
- `scripts/package-linux.sh` — Linux deb + AppImage script.
- `scripts/package.ps1` — unchanged portable zip script.
- `vendor/onnxruntime.dll` and `vendor/espeak/espeak-ng-data/` — bundled runtime assets used by the installer/zip and, for onnxruntime, the deb/AppImage.

## What was not tested

- The NSIS installer was not built here because `makensis` is not installed on this machine.
- The `.deb` and AppImage were not built here because this is a Windows environment.
- The `cargo-packager` CLI itself is not installed in this environment, so packaging commands were not executed; config and scripts are written for `cargo-packager 0.11.8` with `cargo-packager-resource-resolver 0.1.2`.
- Runtime resource resolution was not executed (no packaged binary available); the resolver crate and config are wired but not run.
