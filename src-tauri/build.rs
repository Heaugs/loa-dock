#[cfg(windows)]
use std::{env, fs, path::Path};

#[cfg(windows)]
const LOA_DOCK_MANIFEST: &str = include_str!("windows/loa-dock.manifest");

fn main() {
    println!("cargo:rerun-if-env-changed=LOA_DOCK_VERSION");
    // `generate_context!` embeds the built frontend but does not track it.
    println!("cargo:rerun-if-changed=../dist");
    println!("cargo:rerun-if-changed=windows/loa-dock.manifest");
    let raw = std::env::var("LOA_DOCK_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    println!("cargo:rustc-env=APP_BUILD_VERSION={clean}");

    let attributes = tauri_build::Attributes::new();
    #[cfg(windows)]
    let attributes = attributes.windows_attributes(
        tauri_build::WindowsAttributes::new().app_manifest(LOA_DOCK_MANIFEST),
    );
    tauri_build::try_build(attributes).expect("tauri-build failed");

    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        split_windows_resources();
    }
}

/// `tauri_build` links one `resource.lib`, branded from `tauri.conf.json`, into every binary.
/// Keep that resource for `arkesia` only and give `loa-dock` its own, because an executable
/// cannot hold two VERSIONINFO resources.
#[cfg(windows)]
fn split_windows_resources() {
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR is set by Cargo");
    let shared = Path::new(&out_dir).join("resource.lib");
    let arkesia = Path::new(&out_dir).join("arkesia-resource.lib");
    fs::copy(&shared, &arkesia).expect("tauri-build should have written resource.lib");
    println!("cargo:rustc-link-arg-bin=arkesia={}", arkesia.display());

    // Still linked into both binaries, so leave it without any resources.
    fs::write(&shared, EMPTY_RES).expect("failed to blank the shared resource.lib");

    // `tauri_winres` always writes to `OUT_DIR/resource.lib`; use a separate directory.
    let loa_dir = Path::new(&out_dir).join("loa-dock");
    fs::create_dir_all(&loa_dir).expect("failed to create the loa-dock resource directory");
    env::set_var("OUT_DIR", &loa_dir);
    // FileVersion and ProductVersion default to the Cargo.toml version.
    tauri_winres::WindowsResource::new()
        .set("ProductName", "LOA Dock")
        .set("FileDescription", "Multi-app desktop dock for Lost Ark")
        .set("CompanyName", "Heaugs")
        .set("LegalCopyright", "Copyright (c) 2026 Heaugs")
        .set("InternalName", "loa-dock")
        .set("OriginalFilename", "loa-dock.exe")
        .set_icon("icons/icon.ico")
        .set_manifest(LOA_DOCK_MANIFEST)
        .compile_for(&["loa-dock"])
        .expect("failed to compile the loa-dock Windows resource");
    env::set_var("OUT_DIR", &out_dir);
}

/// The 32-byte null entry that starts every 32-bit `.res` file.
#[cfg(windows)]
const EMPTY_RES: [u8; 32] = [
    0, 0, 0, 0, 0x20, 0, 0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0,
];
