//! Windows resources for the executable, without build-dependencies:
//! * the application manifest (per-monitor-v2 DPI awareness, asInvoker,
//!   Windows 10/11 compatibility, UTF-8 code page), merged by link.exe;
//! * a VERSIONINFO resource (product name, description, version), compiled
//!   with the Windows SDK's rc.exe when it can be found. Executables without
//!   version information are scored as suspicious by antivirus heuristics
//!   (Kaspersky quarantined such builds during development); a missing rc.exe
//!   only produces a warning.

use std::path::{Path, PathBuf};

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let manifest = Path::new(&dir).join("assets").join("liminal.exe.manifest");
    println!("cargo:rerun-if-changed=assets/liminal.exe.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RC");
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env != "msvc" {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    // Our manifest already carries trustInfo; avoid a duplicate element.
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");

    match version_resource() {
        Ok(res) => println!("cargo:rustc-link-arg-bins={}", res.display()),
        Err(e) => println!("cargo:warning=no VERSIONINFO resource: {e}"),
    }
}

fn version_resource() -> Result<PathBuf, String> {
    let rc = find_rc().ok_or("rc.exe not found (set RC=path\\to\\rc.exe)")?;
    let out = PathBuf::from(std::env::var("OUT_DIR").map_err(|e| e.to_string())?);
    let v = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let nums: Vec<u16> = v.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
    let (a, b, c) = (nums.first().copied().unwrap_or(0), nums.get(1).copied().unwrap_or(0), nums.get(2).copied().unwrap_or(0));
    // Numeric constants instead of <winver.h> so no include paths are needed:
    // VOS_NT_WINDOWS32 = 0x40004, VFT_APP = 1; 0x0409/1200 = en-US, UTF-16.
    let text = format!(
        r#"1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Liminal project\0"
      VALUE "FileDescription", "Liminal Window Manager - minimal desktop shell\0"
      VALUE "FileVersion", "{v}\0"
      VALUE "InternalName", "liminal\0"
      VALUE "LegalCopyright", "Copyright (c) 2026 samjanny. MIT OR Apache-2.0\0"
      VALUE "OriginalFilename", "liminal.exe\0"
      VALUE "ProductName", "Liminal Window Manager\0"
      VALUE "ProductVersion", "{v}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let rc_file = out.join("liminal.rc");
    let res_file = out.join("liminal.res");
    std::fs::write(&rc_file, text).map_err(|e| e.to_string())?;
    let status = std::process::Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .map_err(|e| format!("{}: {e}", rc.display()))?;
    if !status.success() {
        return Err(format!("{} failed: {status}", rc.display()));
    }
    Ok(res_file)
}

/// RC env var, then the newest Windows 10/11 SDK under Program Files (x86).
fn find_rc() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RC").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let pf = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from).unwrap_or_else(|| "C:\\Program Files (x86)".into());
    let bin = pf.join("Windows Kits").join("10").join("bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&bin)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("x64").join("rc.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|p| p.join("x64").join("rc.exe"))
}
