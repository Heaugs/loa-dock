#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    dual_webview_lib::run_with_branding(
        dual_webview_lib::LOA_DOCK_BRANDING,
        tauri::generate_context!("tauri.loadock.conf.json"),
    );
}
