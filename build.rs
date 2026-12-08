//! Embeds the application manifest (per-monitor-v2 DPI awareness, asInvoker,
//! Windows 10/11 compatibility, UTF-8 code page) with the MSVC linker.
//! No build-dependency is needed: link.exe merges the XML itself.

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let manifest = std::path::Path::new(&dir).join("assets").join("liminal.exe.manifest");
    println!("cargo:rerun-if-changed=assets/liminal.exe.manifest");
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
        // Our manifest already carries trustInfo; avoid a duplicate element.
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    }
}
