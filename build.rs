//! Embeds `assets/icon.ico` into the Windows executable and adds version info.
//!
//! Windows takes the file icon shown by Explorer, the taskbar and the alternate
//! tab switcher from the executable's resources, plus version metadata for the
//! Properties dialog. Compiling resources needs the Windows SDK's `rc.exe`;
//! when it cannot be found the build still succeeds and simply keeps the default
//! icon, so a plain `cargo build` never breaks.
//!
//! We use the `winresource` crate to compile the .rc file, which handles the
//! manifest resource (RT_MANIFEST) for DPI awareness automatically.

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let icon = Path::new("assets/icon.ico");
    if !icon.exists() {
        println!("cargo:warning=assets/icon.ico is missing; building without an icon");
        return;
    }

    // Write the .rc file
    let rc_content = generate_rc_content();
    let rc_path = Path::new(&env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string()))
        .join("bd-tts.rc");
    
    if let Err(e) = std::fs::write(&rc_path, &rc_content) {
        println!("cargo:warning=could not write resource script: {e}");
        return;
    }

    // Try to compile with rc.exe
    // A missing or unhappy rc.exe is reported once and never fails the build:
    // the app just keeps the default icon.
    if let Err(e) = compile_with_rc_exe(&rc_path) {
        println!("cargo:warning=rc.exe compilation failed ({e}); building without custom resources");
    }
}

fn generate_rc_content() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let (major, minor, patch) = parse_version(version);
    let icon_path = Path::new("assets/icon.ico")
        .display()
        .to_string()
        .replace('\\', "/");
    
    format!(
        r#"
1 ICON "{icon_path}"

1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904E4"
        BEGIN
            BLOCK "StringTable"
            BEGIN
                BLOCK "0000"
                BEGIN
                    VALUE "ProductName", "BD-TTS"
                    VALUE "FileDescription", "BD-TTS: ultra-minimal offline Kokoro text-to-speech"
                    VALUE "FileVersion", "{version}"
                    VALUE "ProductVersion", "{version}"
                    VALUE "LegalCopyright", "Copyright (c) 2024"
                END
            END
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1252
    END
END
"#,
        major = major,
        minor = minor,
        patch = patch,
        version = version,
        icon_path = icon_path,
    )
}

fn parse_version(ver: &str) -> (u32, u32, u32) {
    let parts: Vec<&str> = ver.split('.').collect();
    let major = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn compile_with_rc_exe(rc_path: &Path) -> Result<(), String> {
    let rc_exe = find_rc_exe()
        .ok_or_else(|| "rc.exe not found".to_string())?;
    
    let out_dir = env::var("OUT_DIR").map_err(|e| e.to_string())?;
    let res_path = Path::new(&out_dir).join("bd-tts.res");
    
    // Compile with rc.exe
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(rc_path)
        .status()
        .map_err(|e| format!("could not run rc.exe: {e}"))?;
    
    if status.success() {
        println!("cargo:rustc-link-arg={}", res_path.display());
        Ok(())
    } else {
        Err("rc.exe compilation failed".to_string())
    }
}

/// Finds `rc.exe` for the target architecture inside the Windows SDK.
fn find_rc_exe() -> Option<std::path::PathBuf> {
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    for base in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(dir) = env::var(base) {
            roots.push(std::path::PathBuf::from(dir).join("Windows Kits/10/bin"));
        }
    }
    roots.push(std::path::PathBuf::from("C:/Program Files (x86)/Windows Kits/10/bin"));

    let mut found: Vec<(Vec<u32>, std::path::PathBuf)> = Vec::new();
    for root in roots {
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let candidate = entry.path().join(arch).join("rc.exe");
                if candidate.is_file() {
                    let version: Vec<u32> = entry
                        .file_name()
                        .to_string_lossy()
                        .split(['.', '-'])
                        .map(|part| part.parse::<u32>().unwrap_or(0))
                        .collect();
                    found.push((version, candidate));
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().next().map(|(_, path)| path)
}
