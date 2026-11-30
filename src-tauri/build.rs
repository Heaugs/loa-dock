fn main() {
    println!("cargo:rerun-if-env-changed=LOA_DOCK_VERSION");
    let raw = std::env::var("LOA_DOCK_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    println!("cargo:rustc-env=APP_BUILD_VERSION={clean}");

    tauri_build::build()
}
