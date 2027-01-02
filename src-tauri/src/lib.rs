mod config;
mod hibernation;
mod icons;
mod logging;
mod platform;
mod security;
mod site_tabs;
mod tray;
mod updater;

#[cfg(target_os = "linux")]
use crate::platform::autostart;
#[cfg(windows)]
use crate::platform::{startup_registry, GlobalHotkey};
use crate::{
    config::{
        default_config, files_for_app_save, is_app_name_too_long, is_persistent_read_files_eligible_url,
        is_valid_icon_ref, load_or_init_config, load_session_state, move_app_by_offset,
        normalize_user_url, reorder_apps_in_place, same_read_path, save_config, save_session_state,
        slugify_unique_id, AppConfigEntry, AppSettings, Language, SessionState, WindowBounds, ZoomStep,
        DEFAULT_ZOOM, INITIAL_HEIGHT, INITIAL_WIDTH,
    },
    hibernation::{
        build_rail_state, can_hibernate_tab, classify_window_resize, collect_due_hibernations,
        is_hibernation_due, is_keep_alive_state,
        is_suspended_background_tab, keep_alive_ids_from_apps, lock_state,
        mark_minimized_active_tab, next_hibernate_wait, next_tab_id,
        plan_startup_tabs, set_keep_alive_state, sleep_all_inactive_ids, take_post_restore_actions,
        AppState, ContextMenuAction, EditorView, PendingAppSave, PostRestoreAction, RailState,
        ResizeAction, SharedState, ShortcutAction, SpawnedTab, MAX_TAB_RECOVERIES,
    },
    icons::{
        fetch_favicon_for_url, icon_ref_to_preview_url, read_custom_icon, save_icon_bytes,
        save_uploaded_icon, sweep_orphan_icons, MAX_UPLOAD_ICON_BYTES,
    },
    logging::{
        init_logging, log_error, log_info, log_warn, logs_dir_for, mark_clean_shutdown,
        process_working_set_mb, record_crash_report,
    },
    platform::{
        acquire_single_instance, attach_history_hook, attach_process_failed_hook,
        attach_shortcut_hook, attach_zoom_hook, capture_webview_preview, clip_webview, copy_text_to_clipboard,
        focus_visible_webview, hide_window_reliable, is_window_really_visible,
        open_folder_in_file_manager, open_in_system_browser, perform_webview_navigation,
        post_webview_message, resume_webview, set_keep_alive_low_memory, show_window_reliable,
        suspend_webview, take_new_window_intent, trim_process_working_set, corner_side, hairline, ClipRect,
        NavAction, ProcessFailedReport,
    },
    security::{decide_new_window, evaluate_permission_request, NewWindowDecision},
    site_tabs::{
        build_site_tabs, cross_site_link, is_web_url, new_window_site, site_of, Activation, NewWindowIntent,
        SiteTabsState, TabTarget,
    },
    tray::{refresh_tray_menu, setup_tray, TrayAction},
    updater::{
        check_latest_release, download_and_verify_update, launch_installer, InstallUpdateResult,
        UpdateCheckResult, APP_VERSION, RELEASES_PAGE_URL,
    },
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{
    ipc::{InvokeBody, Request, Response},
    webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder},
    window::WindowBuilder,
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalSize,
    Position, Rect, Size, Url, Webview, WebviewUrl, Window, WindowEvent,
};

const SIDEBAR_WIDTH: f64 = 64.0;
/// Extra sidebar width while the right-click menu is open. Keep in sync with `app-menu.svelte`.
const APP_MENU_SPACE: f64 = 224.0;
// Height of the custom in-app title bar (replaces the native Windows caption, PWA-style).
const TITLEBAR_HEIGHT: f64 = 44.0;
const TITLEBAR_LABEL: &str = "titlebar";
const SIDEBAR_LABEL: &str = "sidebar";
const EDITOR_LABEL: &str = "app-editor";
/// Main page of the app. Website labels always end in `-<n>`, so none can match it.
const HOME_LABEL: &str = "home";
const NIOME_DISCORD_URL: &str =
    "https://discord.com/channels/1174544914139328572/1538943409069359254/1567752978859958283";
const OVERLAY_REVEAL_TIMEOUT: Duration = Duration::from_millis(280);
const MAX_CHROME_RECOVERY_ATTEMPTS: u8 = 3;
// Dark background painted by every webview before its page renders (avoids white flashes).
const DARK_BG: tauri::window::Color = tauri::window::Color(13, 15, 22, 255);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_editor_keeps_a_full_viewport_clipped_across_resizes() {
        for logical in [
            LogicalSize::new(301.0, 205.0),
            LogicalSize::new(1400.5, 920.25),
        ] {
            for scale in [1.0, 1.25, 2.0] {
                let pending = editor_bounds(logical, false);
                let revealed = editor_bounds(logical, true);
                let parked = pending.position.to_physical::<i32>(scale);
                let size = pending.size.to_physical::<u32>(scale);
                assert!(parked.x + (size.width as i32) < 0);
                assert_eq!(revealed.size.to_physical::<u32>(scale), size);
                assert_eq!(
                    revealed.position.to_physical::<i32>(scale),
                    content_origin().to_physical::<i32>(scale)
                );
            }
        }
    }

    #[test]
    fn qa_parked_editor_bounds_stay_clipped_on_zero_tiny_and_high_dpi_windows() {
        for logical in [
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(31.0, 16.0),
            LogicalSize::new(1920.0, 1080.0),
        ] {
            for scale in [1.0, 1.5, 2.5] {
                let pending = editor_bounds(logical, false);
                let parked = pending.position.to_physical::<i32>(scale);
                let size = pending.size.to_physical::<u32>(scale);
                assert!(
                    parked.x + (size.width as i32) < 0,
                    "logical={logical:?} scale={scale} parked={parked:?} size={size:?}"
                );
            }
        }
    }

    #[test]
    fn copy_url_prefers_live_http_or_https_and_falls_back_to_config() {
        let home = "https://configured.example/tool";
        for live in [
            "http://live.example/tool",
            "https://live.example/?q=1#result",
        ] {
            assert_eq!(select_copy_url(Some(live), home).unwrap().as_str(), live);
        }
        assert_eq!(select_copy_url(None, home).unwrap().as_str(), home);
        for live in [
            "about:blank",
            "file:///C:/secret",
            "javascript:alert(1)",
            "data:text/plain,hi",
            "ftp://live.example/",
            "https:",
            "https:///missing-authority",
            "https://",
            "https://live.example/\0tail",
            "https://live.example/\npath",
            "https://live.example/\\path",
        ] {
            assert_eq!(
                select_copy_url(Some(live), home).unwrap().as_str(),
                home,
                "{live:?}"
            );
        }
        assert!(select_copy_url(Some("about:blank"), "file:///C:/secret").is_none());
    }

    #[test]
    fn qa_copy_url_rejects_padded_and_file_localhost_urls_and_accepts_mixed_case_https() {
        let home = "https://configured.example/tool";
        assert_eq!(
            select_copy_url(Some("HTTPS://Live.Example/path"), home)
                .unwrap()
                .as_str(),
            "https://live.example/path"
        );
        for unsafe_live in [
            " https://live.example/ ",
            "https://live.example/a b",
            "file://localhost/C:/Windows/win.ini",
            "blob:https://live.example/uuid",
            "https://live.example/\r\nX-Injected: 1",
        ] {
            assert_eq!(
                select_copy_url(Some(unsafe_live), home).unwrap().as_str(),
                home,
                "{unsafe_live:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn qa_working_set_mb_returns_positive_value_on_windows() {
        let mb = process_working_set_mb().expect("K32GetProcessMemoryInfo should succeed");
        assert!(mb > 0, "expected positive working set MB, got {mb}");
    }

    #[test]
    fn native_window_title_uses_active_tool_and_falls_back_to_branding() {
        assert_eq!(
            format_window_title("LOA Dock", Some("Bid Calculator")),
            "Bid Calculator — LOA Dock"
        );
        assert_eq!(format_window_title("LOA Dock", None), "LOA Dock");
        assert_eq!(
            format_window_title("Arkesia", Some("neria.lol")),
            "neria.lol — Arkesia"
        );
    }

    #[test]
    fn chrome_recovery_deduplicates_timers_and_caps_attempts_per_label() {
        let mut sidebar = ChromeRecovery::default();
        let mut titlebar = ChromeRecovery::default();
        assert!(sidebar.start(true));
        assert!(!sidebar.start(true));
        assert!(!sidebar.start(false));
        assert!(titlebar.start(false));
        assert!(!titlebar.retry());
        assert!(titlebar.start(true));
        assert!(sidebar.retry());
        assert!(sidebar.retry());
        assert!(!sidebar.retry());
        assert!(!sidebar.pending);
        assert!(!sidebar.start(false));
        assert_eq!(sidebar.attempts, 3);
        assert_eq!(titlebar.attempts, 2);
    }

    #[test]
    fn chrome_layout_clamps_small_and_zero_windows() {
        for window in [LogicalSize::new(31.0, 16.0), LogicalSize::new(0.0, 0.0)] {
            assert_eq!(
                titlebar_size(window),
                LogicalSize::new(0.0, TITLEBAR_HEIGHT)
            );
            assert_eq!(
                sidebar_size(window.height),
                LogicalSize::new(SIDEBAR_WIDTH, window.height)
            );
            assert_eq!(content_size(window), LogicalSize::new(0.0, 0.0));
        }
        assert_eq!(sidebar_size(-1.0).height, 0.0);
    }

    #[test]
    fn chrome_layout_tiles_the_window_beside_a_full_height_sidebar() {
        let window = LogicalSize::new(1280.0, 800.0);
        let (sidebar, titlebar, content) = (
            sidebar_size(window.height),
            titlebar_size(window),
            content_size(window),
        );
        assert_eq!(sidebar_origin(), LogicalPosition::new(0.0, 0.0));
        assert_eq!(sidebar, LogicalSize::new(64.0, 800.0));
        assert_eq!(titlebar_origin(), LogicalPosition::new(64.0, 0.0));
        assert_eq!(titlebar, LogicalSize::new(1216.0, 44.0));
        assert_eq!(content_origin(), LogicalPosition::new(64.0, 44.0));
        assert_eq!(content, LogicalSize::new(1216.0, 756.0));
        let area = |size: LogicalSize<f64>| size.width * size.height;
        assert_eq!(area(sidebar) + area(titlebar) + area(content), area(window));
        let editor = editor_bounds(window, true);
        assert_eq!(editor.position.to_logical::<f64>(1.0), content_origin());
        assert_eq!(editor.size.to_logical::<f64>(1.0), content);
    }

    #[test]
    fn window_actions_are_limited_to_the_local_chrome() {
        for action in ["drag", "toggle-maximize", "minimize", "close"] {
            assert!(can_run_window_action(TITLEBAR_LABEL, action));
            for label in [EDITOR_LABEL, "maxroll-1", "sidebar-1", ""] {
                assert!(!can_run_window_action(label, action), "{label}: {action}");
            }
        }
        assert!(can_run_window_action("sidebar", "drag"));
        assert!(can_run_window_action("sidebar", "toggle-maximize"));
        assert!(!can_run_window_action("sidebar", "minimize"));
        assert!(!can_run_window_action("sidebar", "close"));
    }

    #[test]
    fn chrome_colors_match_the_stylesheet() {
        let css = include_str!("../../ui/src/app.css");
        let values = |name: &str| -> Vec<_> {
            css.lines()
                .filter_map(|line| line.trim().strip_prefix(name)?.strip_suffix(';'))
                .map(|hex| u32::from_str_radix(hex, 16).unwrap())
                .collect()
        };
        let value = |light| {
            let tauri::window::Color(r, g, b, a) = chrome_color(light);
            assert_eq!(a, 255);
            u32::from_be_bytes([0, r, g, b])
        };
        assert_eq!(values("--rail: #"), [value(true), value(false)]);
        let border = |light| {
            let [r, g, b] = corner_colors(light).border;
            u32::from_be_bytes([0, r, g, b])
        };
        assert_eq!(values("--border: #"), [border(true), border(false)]);
    }

    #[test]
    fn home_has_no_capability_or_window_action() {
        for source in [
            include_str!("../capabilities/titlebar.json"),
            include_str!("../capabilities/sidebar.json"),
            include_str!("../capabilities/editor.json"),
        ] {
            let capability: serde_json::Value = serde_json::from_str(source).unwrap();
            let webviews = capability["webviews"].as_array().unwrap();
            assert!(webviews.iter().all(|label| label != HOME_LABEL && label != "*"));
        }
        for action in ["drag", "toggle-maximize", "minimize", "close"] {
            assert!(!can_run_window_action(HOME_LABEL, action));
        }
    }

    #[test]
    fn sidebar_clip_keeps_the_rail_and_scales_the_menu() {
        let rail = sidebar_clip(1.0, None);
        let shows = |x, y| {
            let hit = |r: &&ClipRect| r.left <= x && x < r.right && r.top <= y && y < r.bottom;
            rail.iter().filter(hit).count()
        };
        // Everything but the part of the page corner that lies on the border line.
        for (x, y) in [(0, 0), (62, 50), (63, 0), (63, 42), (63, 60), (63, 2000)] {
            assert_eq!(shows(x, y), 1, "{x},{y}");
        }
        for (x, y) in [(63, 43), (63, 59), (64, 0), (64, 100)] {
            assert_eq!(shows(x, y), 0, "{x},{y}");
        }
        let area = MenuArea {
            x: 40.0,
            y: 100.0,
            width: 200.0,
            height: 300.0,
            radius: 8.0,
        };
        let clip = sidebar_clip(1.5, Some(&area));
        assert_eq!((clip[0].left, clip[1].right), (0, 96));
        assert_eq!(
            clip[3],
            ClipRect {
                left: 60,
                top: 150,
                right: 360,
                bottom: 600,
                radius: 12
            }
        );
    }

    #[test]
    fn chrome_layout_keeps_fractional_logical_space_at_high_dpi() {
        let window = PhysicalSize::new(161_u32, 111_u32).to_logical::<f64>(2.5);
        assert_eq!(
            titlebar_size(window).to_physical::<u32>(2.5),
            PhysicalSize::new(1, 110)
        );
        assert_eq!(
            sidebar_size(window.height).to_physical::<u32>(2.5),
            PhysicalSize::new(160, 111)
        );
        assert_eq!(
            content_size(window).to_physical::<u32>(2.5),
            PhysicalSize::new(1, 1)
        );
    }

    #[test]
    fn tray_actions_require_a_visible_window_with_nonzero_dimensions() {
        let size = PhysicalSize::new(1280, 800);
        assert_eq!(visible_restore_size(false, Some(size)), None);
        assert_eq!(visible_restore_size(true, None), None);
        assert_eq!(
            visible_restore_size(true, Some(PhysicalSize::new(0, 800))),
            None
        );
        assert_eq!(
            visible_restore_size(true, Some(PhysicalSize::new(1280, 0))),
            None
        );
        assert_eq!(visible_restore_size(true, Some(size)), Some(size));
    }
}

/// `--rail` in `ui/src/app.css`: the surface of the sidebar and titlebar, also painted outside the rounded
/// corner of the page.
fn chrome_color(light: bool) -> tauri::window::Color {
    if light {
        tauri::window::Color(241, 241, 244, 255)
    } else {
        tauri::window::Color(20, 20, 24, 255)
    }
}

/// Colors of the page corner. `border` is `--border` in `ui/src/app.css`.
#[cfg(any(windows, test))]
fn corner_colors(light: bool) -> platform::CornerColors {
    let tauri::window::Color(r, g, b, _) = chrome_color(light);
    platform::CornerColors {
        chrome: [r, g, b],
        border: if light { [220, 220, 227] } else { [44, 44, 52] },
    }
}

fn titlebar_origin() -> LogicalPosition<f64> {
    LogicalPosition::new(SIDEBAR_WIDTH, 0.0)
}

fn titlebar_size(logical: LogicalSize<f64>) -> LogicalSize<f64> {
    LogicalSize::new((logical.width - SIDEBAR_WIDTH).max(0.0), TITLEBAR_HEIGHT)
}

fn sidebar_origin() -> LogicalPosition<f64> {
    LogicalPosition::new(0.0, 0.0)
}

fn sidebar_size(window_height: f64) -> LogicalSize<f64> {
    LogicalSize::new(SIDEBAR_WIDTH, window_height.max(0.0))
}

/// Visible parts of the widened sidebar: the rail, plus the menu once it is placed.
fn sidebar_clip(scale: f64, menu: Option<&MenuArea>) -> Vec<ClipRect> {
    // Taller than any window, so a resize while the menu is open never cuts the rail.
    let far = i32::from(i16::MAX);
    let right = (SIDEBAR_WIDTH * scale).round() as i32;
    // The page corner starts on the sidebar's border line. It is below the sidebar now, so leave it visible.
    let line = right - hairline(scale);
    let corner_top = (TITLEBAR_HEIGHT * scale).round() as i32 - hairline(scale);
    let rail = [
        (0, 0, line, far),
        (line, 0, right, corner_top),
        (line, corner_top + corner_side(scale), right, far),
    ]
    .map(|(left, top, right, bottom)| ClipRect {
        left,
        top,
        right,
        bottom,
        radius: 0,
    });
    let menu = menu.map(|area| ClipRect {
        left: (area.x * scale).round() as i32,
        top: (area.y * scale).round() as i32,
        right: ((area.x + area.width) * scale).round() as i32,
        bottom: ((area.y + area.height) * scale).round() as i32,
        radius: (area.radius * scale).round() as i32,
    });
    rail.into_iter().chain(menu).collect()
}

fn content_origin() -> LogicalPosition<f64> {
    LogicalPosition::new(SIDEBAR_WIDTH, TITLEBAR_HEIGHT)
}

fn content_size(logical: LogicalSize<f64>) -> LogicalSize<f64> {
    LogicalSize::new(
        (logical.width - SIDEBAR_WIDTH).max(0.0),
        (logical.height - TITLEBAR_HEIGHT).max(0.0),
    )
}

fn editor_bounds(logical: LogicalSize<f64>, revealed: bool) -> Rect {
    let origin = if revealed {
        content_origin()
    } else {
        // Keep the child clipped by its parent while its controller can still paint.
        LogicalPosition::new(-logical.width.max(0.0) - 1.0, TITLEBAR_HEIGHT)
    };
    Rect {
        position: origin.into(),
        size: content_size(logical).into(),
    }
}

/// Moves a child webview. Tauri's own calls do nothing on Linux.
fn set_webview_bounds(wv: &Webview, bounds: Rect) -> tauri::Result<()> {
    #[cfg(windows)]
    return wv.set_bounds(bounds);
    #[cfg(target_os = "linux")]
    {
        // Every caller passes logical units, so the scale does not matter.
        let position = bounds.position.to_logical::<f64>(1.0);
        let size = bounds.size.to_logical::<f64>(1.0);
        platform::place_webview(wv, position.x, position.y, size.width, size.height)
    }
}

fn place_webview(wv: &Webview, position: LogicalPosition<f64>, size: LogicalSize<f64>) {
    #[cfg(windows)]
    {
        let _ = wv.set_position(position);
        let _ = wv.set_size(size);
    }
    #[cfg(target_os = "linux")]
    let _ = set_webview_bounds(
        wv,
        Rect {
            position: position.into(),
            size: size.into(),
        },
    );
}

/// Fits a website, Home or the editor to the content area.
fn place_content(wv: &Webview, logical: LogicalSize<f64>) {
    place_webview(wv, content_origin(), content_size(logical));
    sync_content_corner(wv.app_handle());
}

/// Keeps the rounded page corner in place, in the current theme and above every WebView. Call it after
/// creating, moving or raising one. Linux only has the border lines of the sidebar and titlebar.
fn sync_content_corner(app: &AppHandle) {
    #[cfg(windows)]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let Some(window) = handle.get_window("main") else {
                return;
            };
            let light = lock_state(&handle.state::<SharedState>()).light_theme;
            let scale = window.scale_factor().unwrap_or(1.0);
            let origin = content_origin().to_physical::<i32>(scale);
            let sidebar = handle.get_webview(SIDEBAR_LABEL);
            platform::sync_content_corner(
                &window,
                (origin.x, origin.y),
                scale,
                corner_colors(light),
                sidebar.as_ref(),
            );
        });
    }
    #[cfg(target_os = "linux")]
    let _ = app;
}

fn resize_sidebar(sidebar: &Webview, size: LogicalSize<f64>) -> tauri::Result<()> {
    #[cfg(windows)]
    return sidebar.set_size(size);
    #[cfg(target_os = "linux")]
    set_webview_bounds(
        sidebar,
        Rect {
            position: sidebar_origin().into(),
            size: size.into(),
        },
    )
}

fn add_child_webview(
    window: &Window,
    builder: WebviewBuilder<tauri::Wry>,
    position: Position,
    size: Size,
) -> tauri::Result<Webview> {
    let webview = window.add_child(builder, position, size)?;
    #[cfg(target_os = "linux")]
    set_webview_bounds(&webview, Rect { position, size })?;
    Ok(webview)
}

// Shared Chromium/WebView2 arguments applied identically to EVERY webview (required by WebView2
// when sharing a user data directory):
// - Keeps wry defaults (disables mini menu, PDF OOUI, SmartScreen)
// - Disables unused Edge/Chromium background bloat (Translate, Cast/MediaRouter, feeds, hints, sync, component updater)
// - Caps HTTP disk cache at 50 MB
// - Disables background timer throttling / occlusion throttling so keep_alive tabs (neria.lol)
//   keep syncing local encounters.db reliably even while minimized behind fullscreen games.
//   All non-keep-alive hidden tabs (and the sidebar when minimized) are explicitly suspended via
//   ICoreWebView2_3::TrySuspend (0% CPU) and then closed, so only keep_alive tabs run in background.
const BROWSER_ARGS: &str = concat!(
    "--disable-features=",
    "msWebOOUI,msPdfOOUI,msSmartScreenProtection,",
    "msEdgeOnRamp,Translate,MediaRouter,OptimizationHints,InterestFeedContentSuggestions,",
    "CalculateNativeWinOcclusion,IntensiveWakeUpThrottling ",
    "--disable-background-timer-throttling ",
    "--disable-backgrounding-occluded-windows ",
    "--disable-component-update ",
    "--disable-sync ",
    "--disk-cache-size=52428800"
);

fn is_keep_alive_runtime(app: &AppHandle, id: &str) -> bool {
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    is_keep_alive_state(&st, id)
}

fn current_active_id(app: &AppHandle) -> String {
    let shared = app.state::<SharedState>();
    let id = lock_state(&shared).active_id.clone();
    id
}

/// Website for a site id or for any of its tab ids.
fn find_config_app(app: &AppHandle, id: &str) -> Option<AppConfigEntry> {
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    st.config.apps.iter().find(|a| a.id == site_of(id)).cloned()
}

fn emit_rail_state(app: &AppHandle) {
    let state = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        build_rail_state(&st)
    };
    let _ = app.emit_to(TITLEBAR_LABEL, "rail-state-changed", state.clone());
    let _ = app.emit_to("sidebar", "rail-state-changed", state);
    emit_site_tabs(app);
}

/// Sends only the tab strip. Enough when a page changed its address or title.
fn emit_site_tabs(app: &AppHandle) {
    let state = build_site_tabs(&lock_state(&app.state::<SharedState>()));
    let _ = app.emit_to(TITLEBAR_LABEL, "site-tabs-changed", state);
}

fn emit_rail_announcement(app: &AppHandle, message: impl Into<String>) {
    let _ = app.emit_to("sidebar", "rail-announcement", message.into());
}

/// Shows why a tab did not open. The titlebar also announces it to screen readers.
fn show_tab_error(app: &AppHandle, message: String) {
    let _ = app.emit_to(TITLEBAR_LABEL, "tab-warning", message);
}

fn normal_window_bounds(window: &Window) -> Option<WindowBounds> {
    let scale = window.scale_factor().unwrap_or(1.0);
    let phys_size = window.inner_size().ok()?;
    if phys_size.width == 0 || phys_size.height == 0 {
        return None;
    }
    let phys_pos = window.outer_position().ok()?;
    let logical_size = phys_size.to_logical::<f64>(scale);
    let logical_pos = phys_pos.to_logical::<f64>(scale);
    WindowBounds {
        x: logical_pos.x.round() as i32,
        y: logical_pos.y.round() as i32,
        width: logical_size.width.round() as u32,
        height: logical_size.height.round() as u32,
        maximized: false,
    }
    .sanitized()
}

fn capture_window_bounds(window: &Window) {
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let shared = window.state::<SharedState>();
    let maximized = window.is_maximized().unwrap_or(false);
    let normal = if maximized {
        None
    } else {
        normal_window_bounds(window)
    };
    let mut st = lock_state(&shared);
    st.window_bounds = WindowBounds::captured(st.window_bounds, normal, maximized);
}

fn persist_session_state(app: &AppHandle) {
    let (dir, snapshot) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        let state = SessionState {
            version: 1,
            last_active_app_id: st.session_site().cloned(),
            window: st.window_bounds,
            light_theme: st.light_theme,
        };
        (st.config_dir.clone(), state)
    };
    save_session_state(&dir, &snapshot);
}

fn persist_app_config(app: &AppHandle) {
    let handle = app.clone();
    // Take the latest snapshot on the UI thread, where all config writes are serialized.
    let _ = app.run_on_main_thread(move || {
        let shared = handle.state::<SharedState>();
        let (dir, config) = {
            let st = lock_state(&shared);
            (st.config_dir.clone(), st.config.clone())
        };
        if let Err(error) = save_config(&dir, &config) {
            log_warn(format!("Could not save configuration: {error}"));
        }
    });
}

fn save_webview_url(app: &AppHandle, id: &str, label: &str) {
    let saved_url = app
        .get_webview(label)
        .and_then(|wv| wv.url().ok());

    if let Some(url) = saved_url {
        lock_state(&app.state::<SharedState>()).record_url(id, &url);
    }
}

fn emit_titlebar_maximized(app: &AppHandle) {
    let maximized = app
        .get_window("main")
        .and_then(|w| w.is_maximized().ok())
        .unwrap_or(false);
    let _ = app.emit_to(TITLEBAR_LABEL, "titlebar-maximized", maximized);
}

fn layout_visible_webviews(app: &AppHandle, logical: LogicalSize<f64>) {
    if let Some(titlebar) = app.get_webview(TITLEBAR_LABEL) {
        place_webview(&titlebar, titlebar_origin(), titlebar_size(logical));
    }

    if let Some(sidebar) = app.get_webview("sidebar") {
        place_webview(&sidebar, sidebar_origin(), sidebar_size(logical.height));
    }

    let (active_label, editor_revealed) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if st.minimized {
            (None, None)
        } else {
            (
                st.content_label(),
                st.editor_view.as_ref().map(|_| st.editor_revealed),
            )
        }
    };

    if let Some(label) = active_label {
        if let Some(wv) = app.get_webview(&label) {
            place_content(&wv, logical);
        }
    }

    if let Some((revealed, editor)) = editor_revealed.zip(app.get_webview(EDITOR_LABEL)) {
        let _ = set_webview_bounds(&editor, editor_bounds(logical, revealed));
        sync_content_corner(app);
    }
}

fn resize_webview_to_window(app: &AppHandle, wv: &Webview) {
    if let Some(window) = app.get_window("main") {
        if let Ok(phys) = window.inner_size() {
            if phys.width == 0 || phys.height == 0 {
                return;
            }
            let scale = window.scale_factor().unwrap_or(1.0);
            let logical = phys.to_logical::<f64>(scale);
            place_content(wv, logical);
        }
    }
}

fn power_down_tab(app: &AppHandle, app_id: &str, label: &str) {
    if is_keep_alive_runtime(app, app_id) {
        if let Some(wv) = app.get_webview(label) {
            let _ = wv.hide();
            set_keep_alive_low_memory(&wv, true);
        }
    } else {
        save_webview_url(app, app_id, label);
        if let Some(wv) = app.get_webview(label) {
            suspend_webview(&wv);
        }
    }
}

fn hibernate_tab(app: &AppHandle, id: &str, eligible: impl Fn(&AppState, &str) -> bool) -> bool {
    let label = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if !eligible(&st, id) {
            return false;
        }
        st.live_labels.get(id).cloned()
    };

    let Some(label) = label else {
        return false;
    };

    let saved_url = app
        .get_webview(&label)
        .and_then(|wv| wv.url().ok());

    let should_close = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if !eligible(&st, id) {
            false
        } else if st.live_labels.get(id).map(|s| s.as_str()) == Some(label.as_str()) {
            st.take_live_tab(id);
            if let Some(url) = saved_url {
                st.record_url(id, &url);
            }
            true
        } else {
            false
        }
    };

    if should_close {
        log_info(format!("Hibernated tab '{id}' (label={label})"));
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
    }

    should_close
}

fn current_app_count(app: &AppHandle) -> usize {
    let shared = app.state::<SharedState>();
    let count = lock_state(&shared).config.apps.len();
    count
}

fn sync_tray_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (branding, config) = {
            let shared = handle.state::<SharedState>();
            let st = lock_state(&shared);
            (st.branding, st.config.clone())
        };
        refresh_tray_menu(&handle, branding, &config);
    });
}

fn add_chrome_webview(
    window: &Window,
    label: &str,
    position: impl Into<Position>,
    size: impl Into<Size>,
) -> tauri::Result<Webview> {
    let page = if label == TITLEBAR_LABEL {
        "titlebar.html"
    } else {
        "sidebar.html"
    };
    let light = lock_state(&window.state::<SharedState>()).light_theme;
    let webview = add_child_webview(
        window,
        WebviewBuilder::new(label, WebviewUrl::App(page.into()))
            .background_color(chrome_color(light))
            .additional_browser_args(BROWSER_ARGS)
            .disable_drag_drop_handler()
            .zoom_hotkeys_enabled(false),
        position.into(),
        size.into(),
    )?;
    let app = window.app_handle();
    sync_content_corner(app);
    attach_shortcut_hook(app, &webview, false, current_app_count, execute_shortcut);
    attach_process_failed_hook(
        app,
        label.to_string(),
        &webview,
        handle_webview_process_failed,
    );
    Ok(webview)
}

#[derive(Default)]
struct ChromeRecovery {
    attempts: u8,
    pending: bool,
}

impl ChromeRecovery {
    fn take_attempt(&mut self) -> bool {
        if self.attempts >= MAX_CHROME_RECOVERY_ATTEMPTS {
            return false;
        }
        self.attempts += 1;
        true
    }

    fn start(&mut self, browser_exited: bool) -> bool {
        if self.pending || !self.take_attempt() {
            return false;
        }
        self.pending = browser_exited;
        true
    }

    fn retry(&mut self) -> bool {
        self.pending = self.pending && self.take_attempt();
        self.pending
    }
}

fn recover_chrome_webview(app: &AppHandle, label: &'static str, browser_exited: bool) {
    let shared = app.state::<SharedState>();
    let Some(webview) = app.get_webview(label) else {
        return;
    };
    let was_low = {
        let mut st = lock_state(&shared);
        if st.shutting_down
            || !st
                .chrome_recovery
                .entry(label)
                .or_default()
                .start(browser_exited)
        {
            return;
        }
        st.power_low.contains(label)
    };
    if !browser_exited {
        if was_low {
            resume_webview(&webview);
        }
        perform_webview_navigation(&webview, NavAction::Reload);
        if was_low {
            suspend_webview(&webview);
        }
        return;
    }

    if let Err(err) = webview.close() {
        log_warn(format!("Could not close failed WebView2 '{label}': {err}"));
        finish_chrome_recovery(app, label);
        return;
    }
    schedule_chrome_recovery(app.clone(), label);
}

fn finish_chrome_recovery(app: &AppHandle, label: &'static str) {
    lock_state(&app.state::<SharedState>())
        .chrome_recovery
        .entry(label)
        .or_default()
        .pending = false;
}

fn schedule_chrome_recovery(app: AppHandle, label: &'static str) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        let handle = app.clone();
        if app
            .run_on_main_thread(move || recreate_chrome_webview(&handle, label))
            .is_err()
        {
            finish_chrome_recovery(&app, label);
        }
    });
}

fn recreate_chrome_webview(app: &AppHandle, label: &'static str) {
    let shared = app.state::<SharedState>();
    let Some(window) = app
        .get_window("main")
        .filter(|_| !lock_state(&shared).shutting_down)
    else {
        finish_chrome_recovery(app, label);
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let logical = window
        .inner_size()
        .ok()
        .filter(|s| s.width > 0 && s.height > 0)
        .map(|s| s.to_logical::<f64>(scale))
        .unwrap_or_else(|| LogicalSize::new(INITIAL_WIDTH, INITIAL_HEIGHT));
    let (position, size) = if label == TITLEBAR_LABEL {
        (titlebar_origin(), titlebar_size(logical))
    } else {
        (sidebar_origin(), sidebar_size(logical.height))
    };
    match add_chrome_webview(&window, label, position, size) {
        Ok(webview) => {
            let mut st = lock_state(&shared);
            st.chrome_recovery.entry(label).or_default().pending = false;
            let minimized = st.minimized;
            if !minimized {
                st.power_low.remove(label);
            }
            drop(st);
            if minimized {
                suspend_webview(&webview);
            }
        }
        Err(err) => {
            log_warn(format!("Could not recreate WebView2 '{label}': {err}"));
            let retry = lock_state(&shared)
                .chrome_recovery
                .entry(label)
                .or_default()
                .retry();
            if retry {
                schedule_chrome_recovery(app.clone(), label);
            } else {
                log_warn(format!("WebView2 recovery limit reached for '{label}'"));
            }
        }
    }
}

fn handle_webview_process_failed(app: &AppHandle, target_id: &str, report: ProcessFailedReport) {
    let active_id = current_active_id(app);
    let summary = format!(
        "WebView2 process failed for '{}' (kind={}, reason={:?}, exit_code={:?})",
        target_id, report.kind_name, report.reason, report.exit_code
    );
    let detail = format!(
        "TargetWebView={target_id}\nActiveApp={active_id}\nProcessFailedKind={}\nReason={:?}\nExitCode={:?}\nIsBrowserProcess={}\nIsRenderProcess={}",
        report.kind_name,
        report.reason,
        report.exit_code,
        report.is_browser_process,
        report.is_render_process
    );
    if report.is_unresponsive {
        // Repeats every few seconds while a page hangs, so it gets no crash report. Only the sidebar and
        // titlebar are reloaded: they hold no user input, and the app cannot be used without them.
        log_warn(&summary);
        if target_id != SIDEBAR_LABEL && target_id != TITLEBAR_LABEL {
            return;
        }
    }
    let _ = record_crash_report("WEBVIEW2_PROCESS_FAILED", &summary, &detail);

    if target_id == "sidebar" || target_id == TITLEBAR_LABEL {
        if report.is_render_process || report.is_browser_process || report.is_unresponsive {
            let handle = app.clone();
            let label = if target_id == TITLEBAR_LABEL {
                TITLEBAR_LABEL
            } else {
                "sidebar"
            };
            let _ = app.run_on_main_thread(move || {
                recover_chrome_webview(&handle, label, report.is_browser_process);
            });
        }
        return;
    }
    if target_id == EDITOR_LABEL {
        if report.is_render_process || report.is_browser_process {
            lock_state(&app.state::<SharedState>()).begin_editor_close();
            // Retry dispatch leaves the native ProcessFailed callback before touching its controller.
            schedule_editor_close_retry(app);
        }
        return;
    }

    if report.is_render_process || report.is_browser_process {
        let (dead_label, was_active, recover) = {
            let shared = app.state::<SharedState>();
            let mut st = lock_state(&shared);
            let lbl = st.take_live_tab(target_id);
            let was_active = st.is_active_tab(target_id) && !st.minimized;
            let recover = was_active && st.allow_tab_recovery(target_id, Instant::now());
            (lbl, was_active, recover)
        };

        if let Some(lbl) = dead_label {
            if let Some(wv) = app.get_webview(&lbl) {
                let _ = wv.close();
            }
        }

        if recover {
            log_warn(format!(
                "Recovering active tab '{}' after WebView2 {}",
                target_id, report.kind_name
            ));
            activate_app(app, site_of(target_id), None, true);
            emit_rail_announcement(
                app,
                format!("Recovered {} after WebView crash (log saved)", site_of(target_id)),
            );
        } else {
            emit_rail_state(app);
            if was_active {
                // The tab stays asleep; Reload or switching to it opens it again.
                log_warn(format!(
                    "Tab '{target_id}' crashed again after {MAX_TAB_RECOVERIES} recoveries; leaving it closed"
                ));
                emit_rail_announcement(
                    app,
                    format!("{} keeps crashing and was closed. Reload it to try again.", site_of(target_id)),
                );
            }
        }
    }
}

fn attach_app_hooks(app: &AppHandle, tab_id: String, wv: &Webview) {
    let stored_factor = find_config_app(app, &tab_id).and_then(|entry| entry.zoom_factor);
    let zoom_id = tab_id.clone();
    let label = wv.label().to_owned();
    attach_zoom_hook(app, wv, stored_factor, move |app, label, factor| {
        store_app_zoom(app, &zoom_id, label, factor);
    });
    attach_shortcut_hook(app, wv, true, current_app_count, execute_shortcut);
    attach_process_failed_hook(app, tab_id.clone(), wv, handle_webview_process_failed);
    attach_history_hook(app, tab_id, wv, move |handle, id, can_back, can_fwd| {
        // In-page navigation changes the address without loading a page.
        let url = handle.get_webview(&label).and_then(|wv| wv.url().ok());
        let changed = {
            let shared = handle.state::<SharedState>();
            let mut st = lock_state(&shared);
            if st.live_labels.get(id) != Some(&label) {
                return;
            }
            let pair = (can_back, can_fwd);
            let moved = url.is_some_and(|url| st.record_url(id, &url));
            (st.nav_history.insert(id.to_string(), pair) != Some(pair), moved)
        };
        match changed {
            (true, _) => emit_rail_state(handle),
            (false, true) => emit_site_tabs(handle),
            (false, false) => {}
        }
    });
}

fn apply_custom_css(wv: &Webview, entry: &AppConfigEntry) {
    if let Some(script) = config::custom_css_script(entry) {
        let _ = wv.eval(script);
    }
}

fn store_page_title(wv: &Webview, tab_id: &str, title: &str) {
    let Ok(url) = wv.url() else {
        return;
    };
    let app = wv.app_handle();
    let changed = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        st.live_labels.get(tab_id).map(String::as_str) == Some(wv.label())
            && st.record_title(tab_id, &url, title)
    };
    if changed {
        emit_site_tabs(app);
    }
}

fn build_app_webview(
    app: &AppHandle,
    tab_id: String,
    label: &str,
    url: Url,
) -> WebviewBuilder<tauri::Wry> {
    let perm_handle = app.clone();
    let new_window_handle = app.clone();
    let load_handle = app.clone();
    let title_id = tab_id.clone();
    let opener_id = tab_id.clone();
    #[cfg(target_os = "linux")]
    let (link_handle, link_id) = (app.clone(), tab_id.clone());

    let builder = WebviewBuilder::new(label, WebviewUrl::External(url));
    // Windows decides in `attach_link_hook`, which knows more about the navigation than this callback.
    #[cfg(target_os = "linux")]
    let builder = builder.on_navigation(move |url| match platform::take_clicked_link() {
        Some(NewWindowIntent::ReuseActiveTab) => !take_over_link(&link_handle, &link_id, url),
        // WebKitGTK would follow the link in the same tab, which is only right for a sign-in page.
        Some(intent) => matches!(
            open_new_window(&link_handle, &link_id, url.clone(), false, intent),
            NewWindowResponse::Allow
        ),
        None => true,
    });
    builder
        .background_color(DARK_BG)
        .additional_browser_args(BROWSER_ARGS)
        .disable_drag_drop_handler()
        // On Linux this injects a script that needs IPC access; our own hook covers zoom there.
        .zoom_hotkeys_enabled(cfg!(windows))
        .on_page_load(move |wv, payload| {
            // Started covers first paint; Finished restores the sheet if the page replaced it.
            if let Some(entry) =
                find_config_app(&load_handle, &tab_id).filter(|entry| !entry.custom_css.is_empty())
            {
                apply_custom_css(&wv, &entry);
            }
            let (loading_changed, moved, untitled) = {
                let shared = load_handle.state::<SharedState>();
                let mut st = lock_state(&shared);
                // A closed or replaced WebView can still report its last events.
                if st.live_labels.get(&tab_id).map(String::as_str) != Some(wv.label()) {
                    return;
                }
                let moved = st.record_url(&tab_id, payload.url());
                let loading_changed = match payload.event() {
                    PageLoadEvent::Started => st.loading_tabs.insert(tab_id.clone()),
                    PageLoadEvent::Finished => st.loading_tabs.remove(&tab_id),
                };
                let untitled = payload.event() == PageLoadEvent::Finished && !st.has_title(&tab_id);
                (loading_changed, moved, untitled)
            };
            if loading_changed {
                emit_rail_state(&load_handle);
            } else if moved {
                emit_site_tabs(&load_handle);
            }
            if untitled {
                // There is no title event when the previous page had the same one, as when going back.
                let (view, tab_id) = (wv.clone(), tab_id.clone());
                let _ = wv.eval_with_callback("document.title", move |json| {
                    if let Ok(title) = serde_json::from_str::<String>(&json) {
                        store_page_title(&view, &tab_id, &title);
                    }
                });
            }
        })
        .on_document_title_changed(move |wv, title| store_page_title(&wv, &title_id, &title))
        .on_permission_request(move |webview, kind| {
            #[cfg(windows)]
            if kind == tauri::webview::PermissionKind::FileSystemAccess {
                // Wry leaves the native event untouched for Default.
                return tauri::webview::PermissionResponse::Default;
            }
            let current_url = webview.url().ok();
            let shared = perm_handle.state::<SharedState>();
            let st = lock_state(&shared);
            evaluate_permission_request(&st.config.apps, current_url.as_ref(), kind)
        })
        .on_new_window(move |url, features| {
            let intent = take_new_window_intent();
            open_new_window(&new_window_handle, &opener_id, url, features.size().is_some(), intent)
        })
}

/// Decides where a link that asks for a new window opens. `opener` is the tab that has it.
fn open_new_window(
    app: &AppHandle,
    opener: &str,
    url: Url,
    has_explicit_size: bool,
    intent: NewWindowIntent,
) -> NewWindowResponse<tauri::Wry> {
    let decision = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        match decide_new_window(&st.config.apps, &url, has_explicit_size) {
            NewWindowDecision::RouteToApp(target) => NewWindowDecision::RouteToApp(
                new_window_site(&st.config.apps, opener, &url, target),
            ),
            decision => decision,
        }
    };
    match decision {
        NewWindowDecision::AllowInAppPopup => NewWindowResponse::Allow,
        NewWindowDecision::RouteToApp(site) => {
            open_site_link(app, site, url, intent);
            NewWindowResponse::Deny
        }
        NewWindowDecision::OpenInSystemBrowser => {
            open_link(&url);
            NewWindowResponse::Deny
        }
        NewWindowDecision::Deny => NewWindowResponse::Deny,
    }
}

/// Opens a link in the current tab of a pinned site, or in a new one.
fn open_site_link(app: &AppHandle, site: String, url: Url, intent: NewWindowIntent) {
    let app = app.clone();
    // Creating a webview inside the callback that reported the link would deadlock WebView2.
    tauri::async_runtime::spawn(async move {
        let opened = match intent.tab_target() {
            TabTarget::New => open_new_tab(&app, &site, Some(url)),
            target => activate_tab(&app, &site, target, Some(url), true),
        };
        if let Err(error) = opened {
            show_tab_error(&app, error);
        }
    });
}

/// Moves a plain link to another pinned site into that site's current tab. False leaves it to the tab.
fn take_over_link(app: &AppHandle, opener: &str, url: &Url) -> bool {
    let site = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        // Only the page on screen can be clicked.
        if !st.is_active_tab(opener) {
            return false;
        }
        cross_site_link(&st.config.apps, opener, st.last_urls.get(opener), url)
    };
    let Some(site) = site else {
        return false;
    };
    open_site_link(app, site, url.clone(), NewWindowIntent::ReuseActiveTab);
    true
}

/// Opens a link when there is nowhere to show a failure.
fn open_link(url: &Url) {
    if let Err(error) = open_in_system_browser(url) {
        log_warn(error);
    }
}

fn add_app_webview(
    app: &AppHandle,
    window: &Window,
    id: &str,
    label: &str,
    url: Url,
    logical: LogicalSize<f64>,
) -> tauri::Result<Webview> {
    #[cfg(windows)]
    let initial_url = Url::parse("about:blank").expect("valid blank URL");
    #[cfg(not(windows))]
    let initial_url = url;
    let wv = add_child_webview(
        window,
        build_app_webview(app, id.to_owned(), label, initial_url),
        content_origin().into(),
        content_size(logical).into(),
    )?;
    sync_content_corner(app);
    attach_app_hooks(app, id.to_owned(), &wv);
    #[cfg(target_os = "linux")]
    platform::attach_link_hook(&wv);
    #[cfg(windows)]
    {
        let (link_app, opener) = (app.clone(), id.to_owned());
        platform::attach_link_hook(&wv, move |url| take_over_link(&link_app, &opener, url));
    }
    #[cfg(windows)]
    {
        let current_app = app.clone();
        let current_id = id.to_owned();
        let current_label = label.to_owned();
        let link_app = app.clone();
        let link_id = id.to_owned();
        let link_label = label.to_owned();
        platform::start_app_webview(
            &wv,
            url,
            move || {
                let shared = current_app.state::<SharedState>();
                let st = lock_state(&shared);
                (st.live_labels.get(&current_id) == Some(&current_label) && !st.shutting_down)
                    .then(|| {
                        st.config
                            .apps
                            .iter()
                            .find(|entry| entry.id == site_of(&current_id))
                            .cloned()
                    })
                    .flatten()
            },
            move |path| {
                let shared = link_app.state::<SharedState>();
                let mut st = lock_state(&shared);
                if st.live_labels.get(&link_id) != Some(&link_label) || st.shutting_down {
                    return Err("Webview is no longer active.".to_owned());
                }
                let entry = st
                    .config
                    .apps
                    .iter_mut()
                    .find(|entry| entry.id == site_of(&link_id))
                    .ok_or_else(|| "App entry not found.".to_owned())?;
                if !Url::parse(&entry.url).is_ok_and(|u| is_persistent_read_files_eligible_url(&u))
                {
                    return Err("App is not eligible for LOA Logs auto-link.".to_owned());
                }
                if platform::has_encounters_db(&entry.persistent_read_files) {
                    return Ok(entry.persistent_read_files.clone());
                }
                if entry.persistent_read_files.len() >= config::MAX_PERSISTENT_READ_FILES {
                    return Err("Maximum of 8 persistent read-only files reached.".to_owned());
                }
                if !entry
                    .persistent_read_files
                    .iter()
                    .any(|old| same_read_path(old, &path))
                {
                    entry.persistent_read_files.push(path);
                }
                let files = entry.persistent_read_files.clone();
                drop(st);
                persist_app_config(&link_app);
                Ok(files)
            },
        );
    }
    Ok(wv)
}

enum TabAction {
    Create {
        label: String,
        url: Url,
    },
    Navigate {
        label: String,
        url: Url,
        was_low: bool,
    },
    None,
}

fn format_window_title(app_name: &str, active_name: Option<&str>) -> String {
    match active_name {
        Some(name) => format!("{name} — {app_name}"),
        None => app_name.to_string(),
    }
}

fn sync_window_title(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        let title = {
            let shared = app.state::<SharedState>();
            let st = lock_state(&shared);
            let active_name = st
                .config
                .apps
                .iter()
                .find(|entry| entry.id == st.active_id)
                .map(|entry| entry.name.as_str());
            format_window_title(st.branding.name, active_name)
        };
        let _ = window.set_title(&title);
    }
}

/// Applies the current state to a webview that was just created. Runs on the UI thread, see `show_active_tab`.
fn settle_spawned_tab(app: &AppHandle, id: &str, label: &str) {
    let placement = lock_state(&app.state::<SharedState>()).settle_spawned_tab(id, label);
    match placement {
        SpawnedTab::Active => {}
        SpawnedTab::Background => power_down_tab(app, id, label),
        SpawnedTab::Retired => {
            if let Some(wv) = app.get_webview(label) {
                close_app_webview(&wv);
            }
        }
    }
}

/// Creates or closes the Home webview to match the state. It exists only while Home is visible, so it uses no
/// memory otherwise. Runs on the UI thread, outside any webview callback, see `show_active_tab`.
fn sync_home(app: &AppHandle) {
    let (wanted, light) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        (st.home && !st.minimized && !st.shutting_down, st.light_theme)
    };
    let existing = app.get_webview(HOME_LABEL);
    if !wanted {
        if let Some(wv) = existing {
            close_app_webview(&wv);
            trim_process_working_set();
        }
        return;
    }
    if let Some(wv) = existing {
        resize_webview_to_window(app, &wv);
        let _ = wv.show();
        let _ = wv.set_focus();
        return;
    }
    let Some(window) = app.get_window("main") else {
        return;
    };
    let Some(size) = window.inner_size().ok().filter(|size| size.width > 0 && size.height > 0) else {
        return;
    };
    let logical = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
    let created = add_child_webview(
        &window,
        WebviewBuilder::new(HOME_LABEL, WebviewUrl::App("home.html".into()))
            .background_color(chrome_color(light))
            .additional_browser_args(BROWSER_ARGS)
            .disable_drag_drop_handler()
            .zoom_hotkeys_enabled(false),
        content_origin().into(),
        content_size(logical).into(),
    );
    match created {
        Ok(wv) => {
            sync_content_corner(app);
            attach_shortcut_hook(app, &wv, false, current_app_count, execute_shortcut);
            attach_process_failed_hook(app, HOME_LABEL.to_owned(), &wv, |app, _, report| {
                recover_home(app, report);
            });
            let _ = wv.set_focus();
        }
        Err(error) => log_warn(format!("Could not open Home: {error}")),
    }
}

/// Reopens Home after its process died, a few times at most.
fn recover_home(app: &AppHandle, report: ProcessFailedReport) {
    if !report.is_render_process && !report.is_browser_process {
        return;
    }
    let summary = format!("Home process failed (kind={})", report.kind_name);
    let _ = record_crash_report("WEBVIEW2_PROCESS_FAILED", &summary, &summary);
    let retry = lock_state(&app.state::<SharedState>())
        .chrome_recovery
        .entry(HOME_LABEL)
        .or_default()
        .start(false);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(wv) = handle.get_webview(HOME_LABEL) {
            close_app_webview(&wv);
        }
    });
    if retry {
        let app = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || sync_home(&handle));
        });
    }
}

/// Switches the content area to Home. The website it replaces sleeps on the usual timer.
fn show_home(app: &AppHandle) {
    let shared = app.state::<SharedState>();
    if lock_state(&shared).editor_view.is_some() {
        close_editor_overlay(app, false);
    }
    let (opened, immediate_hibernate) = {
        let mut st = lock_state(&shared);
        let opened = st.open_home(Instant::now());
        (opened, st.config.hibernate_after_secs == 0)
    };
    emit_rail_state(app);
    sync_window_title(app);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_active_tab(&handle));

    let Some(opened) = opened else {
        return;
    };
    if opened.timer_started {
        shared.hibernate_cvar.notify_one();
    }
    emit_rail_announcement(app, "Opened Home");
    if immediate_hibernate {
        hibernate_replaced_tab(app, &opened.previous);
    }
}

/// With a sleep timer of 0, the tab that was just replaced closes at once.
fn hibernate_replaced_tab(app: &AppHandle, tab: &str) {
    if hibernate_tab(app, tab, |st, id| is_hibernation_due(st, id, Instant::now())) {
        trim_process_working_set();
        emit_rail_state(app);
    }
}

/// Shows the active tab or Home and powers down the others. Activations run on several threads at once, so this
/// always runs on the UI thread and reads `active_id` there: whichever runs last matches the final state.
fn show_active_tab(app: &AppHandle) {
    let shared = app.state::<SharedState>();
    let (to_power_down, active_to_show) = {
        let mut st = lock_state(&shared);
        let active_id = st.active_tab().to_owned();
        let minimized = st.minimized;
        let all_live: Vec<(String, String)> = st
            .live_labels
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let mut down = Vec::new();
        let mut active = None;

        for (app_id, label) in all_live {
            if !minimized && app_id == active_id {
                let was_low = st.power_low.remove(&label);
                active = Some((app_id, label, was_low));
            } else if st.power_low.insert(label.clone()) {
                down.push((app_id, label));
            }
        }

        (down, active)
    };

    // What comes next is on screen before the previous page goes away.
    let home = lock_state(&shared).home;
    if home {
        sync_home(app);
    }

    for (app_id, label) in to_power_down {
        power_down_tab(app, &app_id, &label);
    }

    if let Some((app_id, label, was_low)) = active_to_show {
        if let Some(wv) = app.get_webview(&label) {
            if was_low {
                if is_keep_alive_runtime(app, &app_id) {
                    set_keep_alive_low_memory(&wv, false);
                } else {
                    resume_webview(&wv);
                }
            }
            // Another tab of this site may have changed the zoom while this one was in the background.
            let zoom = find_config_app(app, &app_id).and_then(|entry| entry.zoom_factor);
            let _ = wv.set_zoom(zoom.unwrap_or(DEFAULT_ZOOM));
            resize_webview_to_window(app, &wv);
            let _ = wv.show();
            let _ = wv.set_focus();
        }
    }
    if !home {
        sync_home(app);
    }

    emit_rail_state(app);
}

/// On Windows, never call this from a synchronous command: creating a WebView2 waits for the UI thread's
/// message loop, which cannot finish while it is still inside the command's `WebResourceRequested` callback.
fn activate_app(app: &AppHandle, id: &str, navigate_to: Option<Url>, sync_sidebar: bool) {
    // Only fails when the site was removed in the meantime.
    let _ = activate_tab(app, id, TabTarget::LastActive, navigate_to, sync_sidebar);
}

/// Shows a sub-tab of `site`, waking or creating its webview. See `activate_app` for where it can run.
fn activate_tab(
    app: &AppHandle,
    site: &str,
    target: TabTarget,
    navigate_to: Option<Url>,
    sync_sidebar: bool,
) -> Result<(), String> {
    let entry = find_config_app(app, site).ok_or_else(|| "Website not found.".to_owned())?;

    let shared = app.state::<SharedState>();

    if lock_state(&shared).editor_view.is_some() {
        close_editor_overlay(app, false);
    }
    let (activation, action, immediate_hibernate) = {
        let mut st = lock_state(&shared);
        let activation = st.activate_tab(site, target, Instant::now())?;
        let id = &activation.tab;

        if let Some(ref url) = navigate_to {
            st.record_url(id, url);
        }

        let action = if let Some(existing_label) = st.live_labels.get(id).cloned() {
            match navigate_to {
                Some(url) => {
                    let was_low = st.power_low.remove(&existing_label);
                    TabAction::Navigate {
                        label: existing_label,
                        url,
                        was_low,
                    }
                }
                None => TabAction::None,
            }
        } else if st.minimized {
            TabAction::None
        } else if let Some(url) = navigate_to
            .or_else(|| st.last_urls.get(id).cloned())
            .or_else(|| entry.url.parse::<Url>().ok())
        {
            st.next_gen += 1;
            let label = format!("{id}-{}", st.next_gen);
            st.live_labels.insert(id.to_string(), label.clone());
            TabAction::Create { label, url }
        } else {
            TabAction::None
        };

        let immediate = st.config.hibernate_after_secs == 0;
        (activation, action, immediate)
    };
    let Activation {
        tab: id,
        previous,
        site_changed,
        timer_started,
    } = activation;
    let id = id.as_str();

    let _ = app.emit_to(TITLEBAR_LABEL, "active-app-changed", entry.id.as_str());
    // Creating a webview takes a moment, so show the new tab strip first.
    emit_site_tabs(app);
    sync_window_title(app);

    if timer_started {
        shared.hibernate_cvar.notify_one();
    }

    let mut spawned = None;
    match action {
        TabAction::Create { label, url } => {
            let mut created = false;
            if let Some(window) = app.get_window("main") {
                if let Ok(phys) = window.inner_size() {
                    if phys.width > 0 && phys.height > 0 {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        let logical = phys.to_logical::<f64>(scale);

                        if add_app_webview(app, &window, id, &label, url, logical).is_ok() {
                            created = true;
                        }
                    }
                }
            }
            if created {
                spawned = Some(label);
            } else {
                let mut st = lock_state(&shared);
                st.power_low.remove(&label);
                if st.live_labels.get(id).map(|s| s.as_str()) == Some(label.as_str()) {
                    st.live_labels.remove(id);
                    st.inactive_since.remove(id);
                }
            }
        }
        TabAction::Navigate {
            label,
            url,
            was_low,
        } => {
            if let Some(wv) = app.get_webview(&label) {
                if was_low {
                    if is_keep_alive_runtime(app, id) {
                        set_keep_alive_low_memory(&wv, false);
                    } else {
                        resume_webview(&wv);
                    }
                }
                let _ = wv.navigate(url);
            }
        }
        TabAction::None => {}
    }

    if sync_sidebar {
        let _ = app.emit_to("sidebar", "active-app-changed", entry.id.as_str());
    }

    let handle = app.clone();
    let spawned_id = id.to_owned();
    // Runs at once when already on the UI thread.
    let _ = app.run_on_main_thread(move || {
        if let Some(label) = spawned {
            settle_spawned_tab(&handle, &spawned_id, &label);
        }
        show_active_tab(&handle);
    });

    if site_changed {
        log_info(format!("Switched active app to '{}' ({})", entry.id, entry.name));
        emit_rail_announcement(app, format!("Switched to {}", entry.name));
        persist_session_state(app);
    }

    if immediate_hibernate {
        if let Some(old_id) = previous {
            hibernate_replaced_tab(app, &old_id);
        }
    }
    Ok(())
}

/// Closes a sub-tab and destroys its webview. The last tab of a site stays open.
fn close_tab(app: &AppHandle, tab: &str) -> Result<(), String> {
    let site = site_of(tab);
    let entry = find_config_app(app, site).ok_or_else(|| "Website not found.".to_owned())?;
    let (closed, showing) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let closed = st.close_tab(tab).ok_or_else(|| "Tab not found.".to_owned())?;
        (closed, st.active_id == site)
    };
    if let Some(wv) = closed.label.and_then(|label| app.get_webview(&label)) {
        close_app_webview(&wv);
    }
    if closed.was_active && showing {
        activate_app(app, site, None, true);
    }
    if let Some(next) = closed.kept_alive {
        keep_tab_awake(app, &next);
    }
    trim_process_working_set();
    emit_rail_state(app);
    emit_rail_announcement(app, format!("Closed a tab in {}", entry.name));
    Ok(())
}

/// Keeps a background tab loaded after it inherited its site's keep alive.
fn keep_tab_awake(app: &AppHandle, tab: &str) {
    let shared = app.state::<SharedState>();
    let label = {
        let mut st = lock_state(&shared);
        if st.is_active_tab(tab) || !is_keep_alive_state(&st, tab) {
            return;
        }
        let label = st.live_labels.get(tab).cloned();
        if let Some(label) = &label {
            st.power_low.insert(label.clone());
        }
        label
    };
    match label.and_then(|label| app.get_webview(&label)) {
        Some(wv) => {
            resume_webview(&wv);
            let _ = wv.hide();
            set_keep_alive_low_memory(&wv, true);
        }
        None => {
            let spawn = reserve_hidden_tab(&mut lock_state(&shared), tab);
            if let Some((label, url)) = spawn {
                spawn_hidden_tab(app, tab, &label, url);
            }
        }
    }
}

/// Registers a webview for a sleeping background tab, before it is created without holding the lock.
fn reserve_hidden_tab(st: &mut AppState, tab: &str) -> Option<(String, Url)> {
    if st.minimized || st.is_active_tab(tab) || st.live_labels.contains_key(tab) || !st.has_tab(tab) {
        return None;
    }
    let url = st.last_urls.get(tab).cloned().or_else(|| {
        let site = st.config.apps.iter().find(|entry| entry.id == site_of(tab))?;
        site.url.parse().ok()
    })?;
    st.next_gen += 1;
    let label = format!("{tab}-{}", st.next_gen);
    st.live_labels.insert(tab.to_owned(), label.clone());
    st.power_low.insert(label.clone());
    Some((label, url))
}

/// Creates the webview reserved by `reserve_hidden_tab`.
fn spawn_hidden_tab(app: &AppHandle, tab: &str, label: &str, url: Url) {
    let mut created = false;
    if let Some(window) = app.get_window("main") {
        if let Ok(phys) = window.inner_size() {
            if phys.width > 0 && phys.height > 0 {
                let scale = window.scale_factor().unwrap_or(1.0);
                let logical = phys.to_logical::<f64>(scale);
                if add_app_webview(app, &window, tab, label, url, logical).is_ok() {
                    created = true;
                    // Usually hides it, unless the user opened this tab in the meantime.
                    let handle = app.clone();
                    let (tab, label) = (tab.to_owned(), label.to_owned());
                    let _ =
                        app.run_on_main_thread(move || settle_spawned_tab(&handle, &tab, &label));
                }
            }
        }
    }
    if !created {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.live_labels.get(tab).map(String::as_str) == Some(label) {
            st.live_labels.remove(tab);
            st.power_low.remove(label);
        }
    }
}

fn close_app_webview(wv: &Webview) {
    if wv.close().is_err() {
        // Retire the document even if the desktop runtime cannot remove the controller.
        let _ = wv.hide();
        let _ = wv.navigate(Url::parse("about:blank").expect("valid blank URL"));
    }
}

fn on_window_minimized(app: &AppHandle, hide_to_tray: bool) {
    let shared = app.state::<SharedState>();

    let (to_power_down, suspend_sidebar, notify_watcher) = {
        let mut st = lock_state(&shared);
        if !st.minimized {
            return;
        }

        mark_minimized_active_tab(&mut st, Instant::now());
        let notify = st
            .inactive_since
            .keys()
            .any(|id| !is_keep_alive_state(&st, id));

        let all_live: Vec<(String, String)> = st
            .live_labels
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let mut down = Vec::new();
        for (app_id, label) in all_live {
            if st.power_low.insert(label.clone()) {
                down.push((app_id, label));
            }
        }

        let sidebar_down = st.power_low.insert("sidebar".to_string());
        st.power_low.insert(TITLEBAR_LABEL.to_string());
        (down, sidebar_down, notify)
    };

    if lock_state(&shared).editor_view.is_some() {
        close_editor_overlay(app, false);
    }

    log_info(format!(
        "Window minimized/hidden (hide_to_tray={hide_to_tray}, powering_down={})",
        to_power_down.len()
    ));

    if hide_to_tray {
        if let Some(window) = app.get_window("main") {
            hide_window_reliable(&window);
        }
    }

    if notify_watcher {
        shared.hibernate_cvar.notify_one();
    }

    for (app_id, label) in to_power_down {
        power_down_tab(app, &app_id, &label);
    }
    sync_home(app);

    emit_rail_state(app);
    if suspend_sidebar {
        if let Some(sidebar) = app.get_webview("sidebar") {
            suspend_webview(&sidebar);
        }
        if let Some(titlebar) = app.get_webview(TITLEBAR_LABEL) {
            suspend_webview(&titlebar);
        }
    }

    persist_session_state(app);
}

fn visible_restore_size(visible: bool, size: Option<PhysicalSize<u32>>) -> Option<PhysicalSize<u32>> {
    size.filter(|s| visible && s.width > 0 && s.height > 0)
}

fn on_window_restored(window: &Window, action: Option<PostRestoreAction>) {
    let app = window.app_handle();
    let shared = app.state::<SharedState>();
    if let Some(action) = action {
        lock_state(&shared).pending_restore_actions.push(action);
    }
    let visible = is_window_really_visible(window) && !window.is_minimized().unwrap_or(true);
    let Some(size) = visible_restore_size(visible, window.inner_size().ok()) else {
        return;
    };
    let logical = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
    let (active_to_restore, resume_sidebar, resume_titlebar) = {
        let mut st = lock_state(&shared);
        let was_minimized = std::mem::replace(&mut st.minimized, false);
        let sidebar_was_low = st.power_low.contains("sidebar");
        let titlebar_was_low = st.power_low.contains(TITLEBAR_LABEL);
        let active = if was_minimized || sidebar_was_low || titlebar_was_low {
            let tab = st.active_tab().to_owned();
            st.inactive_since.remove(&tab);
            Some(st.active_id.clone())
        } else {
            None
        };
        (active, sidebar_was_low, titlebar_was_low)
    };

    let sidebar = app.get_webview("sidebar");
    if let Some(active_id) = active_to_restore {
        log_info(format!("Window restored (active_id='{active_id}')"));
        shared.hibernate_cvar.notify_one();

        if let Some(ref sidebar) = sidebar {
            if resume_sidebar {
                resume_webview(sidebar);
                lock_state(&shared).power_low.remove("sidebar");
            }
            place_webview(sidebar, sidebar_origin(), sidebar_size(logical.height));
            let _ = sidebar.show();
        }

        if let Some(titlebar) = app.get_webview(TITLEBAR_LABEL) {
            if resume_titlebar {
                resume_webview(&titlebar);
                lock_state(&shared).power_low.remove(TITLEBAR_LABEL);
            }
            place_webview(&titlebar, titlebar_origin(), titlebar_size(logical));
            let _ = titlebar.show();
        }
        emit_titlebar_maximized(app);

        if lock_state(&shared).home {
            show_active_tab(app);
        } else {
            activate_app(app, &active_id, None, false);
        }
    }

    // WebView2 resume and tray action dispatch run in order on the UI thread.
    let chrome_ready = sidebar.is_some() && app.get_webview(TITLEBAR_LABEL).is_some();
    let actions = take_post_restore_actions(&mut lock_state(&shared), chrome_ready);
    for action in actions {
        match action {
            PostRestoreAction::SwitchApp(id) => activate_app(app, &id, None, true),
            PostRestoreAction::CheckForUpdates => {
                let _ = app.emit_to(TITLEBAR_LABEL, "trigger-update-check", ());
            }
        }
    }
}

fn show_main_window(app: &AppHandle, action: Option<PostRestoreAction>) {
    let Some(window) = app.get_window("main") else {
        return;
    };

    let _ = app.run_on_main_thread(move || {
        show_window_reliable(&window);
        on_window_restored(&window, action);
    });
}

fn hide_main_window_to_tray(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        hide_window_reliable(&window);
    }
    let closed_generation = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.minimized {
            return;
        }
        st.mark_window_minimized()
    };
    notify_overlay_backdrop(app, "overlay-backdrop-cleared", closed_generation);
    on_window_minimized(app, false);
}

fn handle_tray_action(app: &AppHandle, action: TrayAction) {
    match action {
        TrayAction::ToggleWindow => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let shared = handle.state::<SharedState>();
                let min = lock_state(&shared).minimized;
                let hidden = handle
                    .get_window("main")
                    .is_some_and(|w| !is_window_really_visible(&w));
                if min || hidden {
                    show_main_window(&handle, None);
                } else {
                    hide_main_window_to_tray(&handle);
                }
            });
        }
        TrayAction::SwitchApp(id) => {
            show_main_window(app, Some(PostRestoreAction::SwitchApp(id)));
        }
        TrayAction::ToggleMinimizeToTray => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                {
                    let shared = handle.state::<SharedState>();
                    let mut st = lock_state(&shared);
                    st.config.minimize_to_tray = !st.config.minimize_to_tray;
                }
                persist_app_config(&handle);
                sync_tray_menu(&handle);
            });
        }
        TrayAction::ToggleCloseToTray => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                {
                    let shared = handle.state::<SharedState>();
                    let mut st = lock_state(&shared);
                    st.config.close_to_tray = !st.config.close_to_tray;
                }
                persist_app_config(&handle);
                sync_tray_menu(&handle);
            });
        }
        TrayAction::OpenConfigFolder => {
            let dir = {
                let shared = app.state::<SharedState>();
                let d = lock_state(&shared).config_dir.clone();
                d
            };
            open_folder_in_file_manager(&dir);
        }
        TrayAction::OpenLogsFolder => {
            let logs_dir = {
                let shared = app.state::<SharedState>();
                let d = lock_state(&shared).config_dir.clone();
                logs_dir_for(&d)
            };
            let _ = std::fs::create_dir_all(&logs_dir);
            open_folder_in_file_manager(&logs_dir);
        }
        TrayAction::CheckForUpdates => {
            if lock_state(&app.state::<SharedState>())
                .branding
                .updates_enabled
            {
                show_main_window(app, Some(PostRestoreAction::CheckForUpdates));
            }
        }
        TrayAction::Quit => {
            log_info("Quit requested from system tray");
            if let Some(window) = app.get_window("main") {
                capture_window_bounds(&window);
            }
            persist_session_state(app);
            mark_clean_shutdown();
            {
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                st.quitting = true;
                st.shutting_down = true;
                shared.hibernate_cvar.notify_all();
            }
            app.exit(0);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EditorContext {
    settings: bool,
    overlay_generation: u64,
    editor_generation: u64,
    app: Option<AppConfigEntry>,
    preview_url: Option<String>,
    can_delete: bool,
    loa_logs_sync: Option<config::LoaLogsSyncInfo>,
    accent_color: String,
    language: Language,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsState {
    settings: AppSettings,
    preset: Option<i64>,
    start_with_windows: Option<bool>,
    startup_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct IconResult {
    icon: String,
    preview_url: String,
}

fn schedule_icon_sweep(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<SharedState>();
        let _io = shared.icon_io.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, apps) = {
            let st = lock_state(&shared);
            if st.editor_view.is_some() {
                return;
            }
            (st.config_dir.clone(), st.config.apps.clone())
        };
        // A reopened editor can only preview saved references until this sweep releases icon_io.
        sweep_orphan_icons(&dir, &apps);
    });
}

fn close_editor_overlay(app: &AppHandle, focus_active: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let shared = handle.state::<SharedState>();
        let (closed_generation, active_label) = {
            let mut st = lock_state(&shared);
            let closed_generation = st.begin_editor_close();
            let active_label = if !st.minimized {
                st.content_label().filter(|label| !st.power_low.contains(label))
            } else {
                None
            };
            (closed_generation, active_label)
        };
        let content = active_label.and_then(|label| handle.get_webview(&label));
        if let Some(content) = &content {
            resize_webview_to_window(&handle, content);
            let _ = content.show();
        }
        let mut editor_closed = handle.get_webview(EDITOR_LABEL).is_none();
        notify_overlay_backdrop(&handle, "overlay-backdrop-cleared", closed_generation);
        if let Some(editor) = handle.get_webview(EDITOR_LABEL) {
            if let Err(err) = editor.close() {
                log_warn(format!("Could not close app-editor: {err}"));
                let _ = editor.hide();
                suspend_webview(&editor);
            } else {
                editor_closed = handle.get_webview(EDITOR_LABEL).is_none();
            }
        }
        if editor_closed {
            schedule_icon_sweep(&handle);
        }
        if let Some(content) = content.filter(|_| focus_active) {
            let _ = content.set_focus();
        }
        let pending = lock_state(&shared).take_save_after_editor_closed(editor_closed);
        if let Some(pending) = pending {
            tauri::async_runtime::spawn_blocking(move || finish_app_save(&handle, pending));
        } else if !editor_closed {
            schedule_editor_close_retry(&handle);
        }
    });
}

fn schedule_editor_close_retry(app: &AppHandle) {
    let generation = lock_state(&app.state::<SharedState>()).schedule_editor_close_retry();
    let Some(generation) = generation else {
        return;
    };
    let app = app.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(100));
        {
            let shared = app.state::<SharedState>();
            let st = lock_state(&shared);
            if st.shutting_down || !st.is_current_editor_controller(generation) {
                return;
            }
        }
        let handle = app.clone();
        if app
            .run_on_main_thread(move || {
                let retry =
                    lock_state(&handle.state::<SharedState>()).claim_editor_close_retry(generation);
                if retry {
                    close_editor_overlay(&handle, false);
                }
            })
            .is_ok()
        {
            return;
        }
        log_warn("Could not schedule app-editor close recovery; retrying.");
    });
}

fn notify_overlay_backdrop(app: &AppHandle, event: &str, generation: Option<u64>) {
    if let Some((generation, editor)) = generation.zip(app.get_webview(EDITOR_LABEL)) {
        // Tauri's event bus also delivers targeted events to global listeners.
        post_webview_message(
            &editor,
            serde_json::json!({ "event": event, "generation": generation }).to_string(),
        );
    }
}

fn capture_overlay_backdrop(app: &AppHandle, source: &Webview, generation: u64) {
    if !lock_state(&app.state::<SharedState>()).overlay_is_current(generation) {
        return;
    }
    let app = app.clone();
    let handle = app.clone();
    capture_webview_preview(
        source,
        move || lock_state(&handle.state::<SharedState>()).overlay_is_current(generation),
        move |jpeg| {
            let ready = {
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                if !st.overlay_is_current(generation) {
                    return;
                }
                jpeg.is_some_and(|bytes| st.store_overlay_backdrop(generation, bytes))
            };
            if ready {
                notify_overlay_backdrop(&app, "overlay-backdrop-ready", Some(generation));
            }
        },
    );
}

fn reveal_editor_overlay(app: &AppHandle, overlay_generation: u64, editor_generation: u64) {
    let shared = app.state::<SharedState>();
    if !lock_state(&shared).claim_editor_reveal(overlay_generation, editor_generation) {
        return;
    }
    let reveal = || -> Option<()> {
        let window = app.get_window("main")?;
        let editor = app.get_webview(EDITOR_LABEL)?;
        let physical = window.inner_size().ok()?;
        let scale = window.scale_factor().unwrap_or(1.0);
        let bounds = editor_bounds(physical.to_logical::<f64>(scale), true);
        if physical.width == 0 || physical.height == 0 {
            return None;
        }
        set_webview_bounds(&editor, bounds).ok()?;
        sync_content_corner(app);
        editor.show().ok()?;
        // Wry cannot report where a webview is on Linux.
        #[cfg(windows)]
        {
            let actual = editor.bounds().ok()?;
            if actual.position.to_physical::<i32>(scale) != bounds.position.to_physical::<i32>(scale)
                || actual.size.to_physical::<u32>(scale) != bounds.size.to_physical::<u32>(scale)
            {
                return None;
            }
        }
        let handle = app.clone();
        focus_visible_webview(&editor, move |focused| {
            let shared = handle.state::<SharedState>();
            let active = {
                let st = lock_state(&shared);
                if !st.overlay_is_current(overlay_generation) {
                    return;
                }
                st.content_label()
            };
            if !focused {
                close_editor_overlay(&handle, true);
                return;
            }
            if let Some(content) = active.and_then(|label| handle.get_webview(&label)) {
                let _ = content.hide();
            }
        })
        .ok()
    };
    if reveal().is_none() && lock_state(&shared).overlay_is_current(overlay_generation) {
        close_editor_overlay(app, true);
    }
}

fn schedule_editor_reveal(app: &AppHandle, overlay_generation: u64, editor_generation: u64) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        thread::sleep(OVERLAY_REVEAL_TIMEOUT);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            reveal_editor_overlay(&handle, overlay_generation, editor_generation);
        });
    });
}

fn open_editor_overlay(app: &AppHandle, mut view: EditorView) {
    let (should_close, capture, opening, pending_reveal) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if !st.can_open_editor_overlay() {
            return;
        }
        if let EditorView::App(id) = &mut view {
            *id = id
                .take()
                .filter(|id| st.config.apps.iter().any(|a| a.id == *id));
        }
        if st.editor_view.as_ref() == Some(&view)
            || matches!(
                (&st.editor_view, &view),
                (Some(EditorView::Settings(_)), EditorView::Settings(_))
            )
        {
            (true, None, false, None)
        } else {
            let opening = st.editor_view.is_none();
            if opening {
                st.invalidate_editor_overlay();
            }
            st.editor_view = Some(view);
            st.editor_generation += 1;
            st.editor_picked_read_files.clear();
            let overlay_generation = st.overlay_backdrop.generation;
            let capture = st
                .content_label()
                .filter(|label| opening && !st.power_low.contains(label))
                .map(|label| (label, overlay_generation));
            let pending_reveal =
                (!st.editor_revealed).then_some((overlay_generation, st.editor_generation));
            (false, capture, opening, pending_reveal)
        }
    };

    if should_close {
        close_editor_overlay(app, true);
        return;
    }

    let Some(window) = app.get_window("main") else {
        close_editor_overlay(app, false);
        return;
    };
    let Ok(phys) = window.inner_size() else {
        close_editor_overlay(app, false);
        return;
    };
    if phys.width == 0 || phys.height == 0 {
        close_editor_overlay(app, false);
        return;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let logical = phys.to_logical::<f64>(scale);

    if let Some(existing) = app.get_webview(EDITOR_LABEL) {
        if opening {
            let _ = set_webview_bounds(&existing, editor_bounds(logical, false));
            resume_webview(&existing);
            let _ = existing.show();
        }
        let _ = app.emit_to(EDITOR_LABEL, "editor-context-changed", ());
    } else {
        let controller_generation = {
            let shared = app.state::<SharedState>();
            let mut st = lock_state(&shared);
            st.editor_close.controller_generation += 1;
            st.editor_close.controller_generation
        };
        let bounds = editor_bounds(logical, false);
        // Tauri 2.12's child builder exposes focus, but no initial visibility option.
        let editor = match add_child_webview(
            &window,
            WebviewBuilder::new(EDITOR_LABEL, WebviewUrl::App("editor.html".into()))
                .background_color(DARK_BG)
                .focused(false)
                .additional_browser_args(BROWSER_ARGS)
                .zoom_hotkeys_enabled(false),
            bounds.position,
            bounds.size,
        ) {
            Ok(editor) => editor,
            Err(err) => {
                log_error(format!("Failed to create app-editor webview: {err}"));
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                st.invalidate_editor_overlay();
                st.editor_view = None;
                return;
            }
        };
        sync_content_corner(app);
        let _ = editor.set_zoom(DEFAULT_ZOOM);
        attach_shortcut_hook(app, &editor, false, current_app_count, execute_shortcut);
        attach_process_failed_hook(
            app,
            EDITOR_LABEL.to_string(),
            &editor,
            move |app, target, report| {
                if lock_state(&app.state::<SharedState>())
                    .is_current_editor_controller(controller_generation)
                {
                    handle_webview_process_failed(app, target, report);
                }
            },
        );
    }
    if let Some((label, generation)) = capture {
        if let Some(content) = app.get_webview(&label) {
            capture_overlay_backdrop(app, &content, generation);
        }
    }
    if let Some((overlay_generation, editor_generation)) = pending_reveal {
        schedule_editor_reveal(app, overlay_generation, editor_generation);
    }
}

fn move_app_internal(app: &AppHandle, id: &str, delta: isize) -> Option<usize> {
    let (new_pos, app_name) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let pos = move_app_by_offset(&mut st.config.apps, id, delta)?;
        let name = st.config.apps[pos].name.clone();
        (pos, name)
    };
    persist_app_config(app);
    sync_tray_menu(app);
    emit_rail_state(app);
    emit_rail_announcement(app, format!("Moved {app_name} to position {}", new_pos + 1));
    Some(new_pos)
}

fn remove_app_internal(app: &AppHandle, id: &str) -> Result<(), String> {
    let (removed, live_labels, next_active) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.config.apps.len() <= 1 {
            return Err("At least one website must remain in the sidebar.".to_string());
        }
        let Some(pos) = st.config.apps.iter().position(|a| a.id == id) else {
            return Err("Website not found.".to_string());
        };
        let removed = st.config.apps.remove(pos);
        let live_labels = st.reset_site_tabs(id);
        st.keep_alive_ids.remove(id);

        let next_active = if st.active_id == id {
            let next_idx = pos.min(st.config.apps.len() - 1);
            Some(st.config.apps[next_idx].id.clone())
        } else {
            None
        };

        (removed, live_labels, next_active)
    };

    retire_file_context(app, &removed.url, &live_labels, true);

    persist_app_config(app);
    schedule_icon_sweep(app);
    sync_tray_menu(app);

    if let Some(next_id) = next_active {
        activate_app(app, &next_id, None, true);
    } else {
        emit_rail_state(app);
    }
    persist_session_state(app);
    emit_rail_announcement(app, format!("Removed {}", removed.name));
    Ok(())
}

#[tauri::command]
fn reorder_apps(app: AppHandle, caller: Webview, ordered_ids: Vec<String>) -> bool {
    if caller.label() != "sidebar" {
        return false;
    }
    let updated = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        reorder_apps_in_place(&mut st.config.apps, &ordered_ids)
    };
    if !updated {
        return false;
    }
    persist_app_config(&app);
    sync_tray_menu(&app);
    emit_rail_state(&app);
    emit_rail_announcement(&app, "Reordered sidebar apps");
    true
}

#[tauri::command]
fn move_app(app: AppHandle, caller: Webview, id: String, direction: i8) -> Option<usize> {
    if caller.label() != "sidebar" {
        return None;
    }
    let delta = if direction < 0 {
        -1
    } else if direction > 0 {
        1
    } else {
        return None;
    };
    move_app_internal(&app, &id, delta)
}

#[tauri::command]
async fn open_app_editor(app: AppHandle, caller: Webview, edit_id: Option<String>) {
    if caller.label() != SIDEBAR_LABEL {
        return;
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || open_editor_overlay(&handle, EditorView::App(edit_id)));
}

#[tauri::command]
async fn open_settings_overlay(app: AppHandle, caller: Webview) -> Result<(), String> {
    if caller.label() != SIDEBAR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || open_editor_overlay(&handle, EditorView::Settings(None)))
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn get_settings_state(app: AppHandle, caller: Webview) -> Result<SettingsState, String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let shared = app.state::<SharedState>();
    let settings = {
        let st = lock_state(&shared);
        if !matches!(st.editor_view, Some(EditorView::Settings(_))) {
            return Err("Settings are closed.".to_owned());
        }
        AppSettings::from_config(&st.config)
    };
    #[cfg(windows)]
    let startup = {
        let brand = lock_state(&shared).branding.name;
        startup_registry::is_enabled(brand)
            .map_err(|error| format!("Could not read Windows startup: {error}"))
    };
    #[cfg(target_os = "linux")]
    let startup = {
        let brand = lock_state(&shared).branding.name;
        autostart::is_enabled(brand)
            .map_err(|error| format!("Could not read the autostart entry: {error}"))
    };
    let start_with_windows = startup.as_ref().ok().copied();
    let mut st = lock_state(&shared);
    if let Some(EditorView::Settings(initial)) = &mut st.editor_view {
        *initial = start_with_windows;
    }
    Ok(SettingsState {
        preset: settings.preset(),
        settings,
        start_with_windows,
        startup_error: startup.err(),
    })
}

#[cfg(windows)]
fn register_global_hotkey(
    app: &AppHandle,
    value: Option<&str>,
) -> Result<Option<GlobalHotkey>, String> {
    GlobalHotkey::start(app.clone(), value, |handle| {
        // Windows keeps the registered combination from the page, so hand it to the recorder.
        if is_recording_hotkey(handle) {
            let hotkey = lock_state(&handle.state::<SharedState>())
                .config
                .global_hotkey
                .clone();
            let _ = handle.emit_to(EDITOR_LABEL, "hotkey-pressed", hotkey);
        } else {
            handle_tray_action(handle, TrayAction::ToggleWindow);
        }
    })
}

/// True while the shortcut field in Settings is capturing keys.
#[cfg(windows)]
pub(crate) fn is_recording_hotkey(app: &AppHandle) -> bool {
    lock_state(&app.state::<SharedState>()).is_recording_hotkey()
}

#[tauri::command]
fn set_hotkey_recording(app: AppHandle, caller: Webview, recording: bool) {
    if caller.label() != EDITOR_LABEL {
        return;
    }
    let shared = app.state::<SharedState>();
    let mut st = lock_state(&shared);
    st.hotkey_recording = recording.then_some(st.editor_generation);
}

#[cfg(windows)]
fn replace_global_hotkey(app: &AppHandle, value: Option<&str>) -> Result<(), String> {
    let state = app.state::<Mutex<Option<GlobalHotkey>>>();
    let previous = state
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    if let Some(previous) = previous {
        if let Err((previous, error)) = previous.stop() {
            *state.lock().unwrap_or_else(|error| error.into_inner()) = Some(previous);
            return Err(format!(
                "Could not stop the previous global hotkey: {error}"
            ));
        }
    }
    let next = register_global_hotkey(app, value)?;
    *state.lock().unwrap_or_else(|error| error.into_inner()) = next;
    Ok(())
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    caller: Webview,
    settings: AppSettings,
    start_with_windows: Option<bool>,
) -> Result<(), String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let settings = settings.validated()?;
    let shared = app.state::<SharedState>();
    let (dir, mut config, startup_change) = {
        let st = lock_state(&shared);
        let Some(EditorView::Settings(initial_startup)) = st.editor_view else {
            return Err("Settings are closed.".to_owned());
        };
        if start_with_windows.is_some() && initial_startup.is_none() {
            return Err("Windows startup state is unavailable.".to_owned());
        }
        let startup_change = start_with_windows.filter(|&enabled| Some(enabled) != initial_startup);
        (st.config_dir.clone(), st.config.clone(), startup_change)
    };

    let hotkey_changed = config.global_hotkey != settings.global_hotkey;
    settings.apply_to(&mut config);
    // Synchronous IPC runs on the UI thread alongside the other config writers.
    save_config(&dir, &config).map_err(|error| format!("Could not save settings: {error}"))?;
    // Other threads may have edited apps while the file was written.
    settings.apply_to(&mut lock_state(&shared).config);
    shared.hibernate_cvar.notify_one();
    sync_tray_menu(&app);

    let mut warnings = Vec::new();
    if hotkey_changed {
        #[cfg(windows)]
        if let Err(warning) = replace_global_hotkey(&app, settings.global_hotkey.as_deref()) {
            warnings.push(warning);
        }
        #[cfg(target_os = "linux")]
        if settings.global_hotkey.is_some() {
            warnings.push("The global hotkey is only available on Windows.".to_owned());
        }
    }
    if let Some(enabled) = startup_change {
        let brand = lock_state(&shared).branding.name;
        #[cfg(windows)]
        if let Err(error) = startup_registry::set_enabled(brand, enabled) {
            warnings.push(format!("Could not change Windows startup: {error}"));
        }
        #[cfg(target_os = "linux")]
        if let Err(error) = autostart::set_enabled(brand, enabled) {
            warnings.push(format!("Could not change the autostart entry: {error}"));
        }
    }
    if !warnings.is_empty() {
        log_warn(warnings.join(" "));
        let _ = app.emit_to(TITLEBAR_LABEL, "settings-warning", warnings);
    }

    // The page plays its exit and then calls `close_app_editor`, like Cancel and the website form.
    Ok(())
}

// Applied and saved at once, independent of the editor form's Save and Cancel.
#[tauri::command]
fn set_accent_color(app: AppHandle, caller: Webview, color: String) -> Result<(), String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let color = config::validate_accent_color(&color)
        .ok_or_else(|| "Use a color in #RRGGBB format.".to_owned())?;
    let accent = (color != config::DEFAULT_ACCENT_COLOR).then_some(color);
    let shared = app.state::<SharedState>();
    let (dir, mut config) = {
        let st = lock_state(&shared);
        if st.editor_view.is_none() {
            return Err("Editor is closed.".to_owned());
        }
        (st.config_dir.clone(), st.config.clone())
    };
    config.accent_color.clone_from(&accent);
    // Synchronous IPC runs on the UI thread alongside the other config writers.
    save_config(&dir, &config).map_err(|error| format!("Could not save the color: {error}"))?;
    lock_state(&shared).config.accent_color = accent;
    emit_rail_state(&app);
    Ok(())
}

// Applied and saved at once, like the accent; the rail state carries it to the sidebar and titlebar.
#[tauri::command]
fn set_language(app: AppHandle, caller: Webview, language: String) -> Result<(), String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let language =
        Language::parse(&language).ok_or_else(|| "Unsupported language.".to_owned())?;
    let shared = app.state::<SharedState>();
    let (dir, mut config) = {
        let st = lock_state(&shared);
        if !matches!(st.editor_view, Some(EditorView::Settings(_))) {
            return Err("Settings are closed.".to_owned());
        }
        (st.config_dir.clone(), st.config.clone())
    };
    config.language = language;
    // Synchronous IPC runs on the UI thread alongside the other config writers.
    save_config(&dir, &config).map_err(|error| format!("Could not save the language: {error}"))?;
    lock_state(&shared).config.language = language;
    emit_rail_state(&app);
    sync_tray_menu(&app);
    Ok(())
}

#[tauri::command]
async fn close_app_editor(app: AppHandle, caller: Webview, saved_editor_generation: Option<u64>) {
    if caller.label() != EDITOR_LABEL && caller.label() != SIDEBAR_LABEL {
        return;
    }
    if caller.label() == EDITOR_LABEL {
        if let Some(generation) = saved_editor_generation {
            let shared = app.state::<SharedState>();
            let mut st = lock_state(&shared);
            if st.editor_generation != generation {
                return;
            }
            st.acknowledge_app_save(generation);
        }
    }
    close_editor_overlay(&app, true);
}

#[tauri::command]
fn get_editor_context(app: AppHandle, caller: Webview) -> Option<EditorContext> {
    if caller.label() != EDITOR_LABEL {
        return None;
    }
    let (
        settings,
        overlay_generation,
        editor_generation,
        mut target,
        can_delete,
        accent_color,
        language,
    ) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if st.minimized {
            return None;
        }
        let view = st.editor_view.as_ref()?;
        let target = match view {
            EditorView::App(Some(id)) => st.config.apps.iter().find(|a| &a.id == id).cloned(),
            _ => None,
        };
        let can_delete = target.is_some() && st.config.apps.len() > 1;
        (
            matches!(view, EditorView::Settings(_)),
            st.overlay_backdrop.generation,
            st.editor_generation,
            target,
            can_delete,
            st.config.accent_color().to_owned(),
            st.config.language,
        )
    };
    #[cfg(windows)]
    let mut loa_logs_sync = None;
    #[cfg(target_os = "linux")]
    let loa_logs_sync = None;
    if let Some(entry) = &mut target {
        if Url::parse(&entry.url).is_ok_and(|url| is_persistent_read_files_eligible_url(&url)) {
            #[cfg(windows)]
            {
                loa_logs_sync = Some(config::detect_loa_logs_sync(
                    std::env::var_os("LOCALAPPDATA").as_deref(),
                    std::env::var_os("USERPROFILE").as_deref(),
                    platform::is_regular_read_file,
                ));
            }
        } else {
            entry.persistent_read_files.clear();
        }
    }
    let preview_url = target
        .as_ref()
        .and_then(|a| icon_ref_to_preview_url(&a.icon));
    Some(EditorContext {
        settings,
        overlay_generation,
        editor_generation,
        app: target,
        preview_url,
        can_delete,
        loa_logs_sync,
        accent_color,
        language,
    })
}

#[tauri::command]
fn overlay_ready(
    app: AppHandle,
    caller: Webview,
    overlay_generation: u64,
    editor_generation: u64,
) -> Result<(), String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        reveal_editor_overlay(&handle, overlay_generation, editor_generation);
    })
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn get_overlay_backdrop(
    app: AppHandle,
    caller: Webview,
    overlay_generation: u64,
) -> Result<Response, String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let shared = app.state::<SharedState>();
    let bytes = lock_state(&shared)
        .take_overlay_backdrop(overlay_generation)
        .unwrap_or_default();
    Ok(Response::new(bytes))
}

#[tauri::command]
async fn fetch_website_icon(
    app: AppHandle,
    caller: Webview,
    url: String,
    name_hint: String,
) -> Result<IconResult, String> {
    if caller.label() != "app-editor" {
        return Err("Unauthorized".to_string());
    }
    let parsed = normalize_user_url(&url)?;
    let generation = editor_generation(&app)?;
    let hint = if name_hint.trim().is_empty() {
        parsed.host_str().unwrap_or("site").to_string()
    } else {
        name_hint
    };

    let icon_ref = tauri::async_runtime::spawn_blocking(move || {
        let (bytes, format) = fetch_favicon_for_url(&parsed)?;
        save_editor_icon(&app, generation, |dir| {
            save_icon_bytes(dir, &bytes, format, &hint)
        })
    })
    .await
    .map_err(|_| "Icon fetch task failed.".to_string())??;

    let preview_url = icon_ref_to_preview_url(&icon_ref)
        .ok_or_else(|| "Failed to build icon preview URL.".to_string())?;
    Ok(IconResult {
        icon: icon_ref,
        preview_url,
    })
}

fn editor_generation(app: &AppHandle) -> Result<u64, String> {
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    matches!(st.editor_view, Some(EditorView::App(_)))
        .then_some(st.editor_generation)
        .ok_or_else(|| "Editor is closed.".to_string())
}

/// Takes no URL: the page can only open this one link.
#[tauri::command]
fn open_niome_discord(caller: Webview) {
    if caller.label() != EDITOR_LABEL {
        return;
    }
    if let Ok(url) = Url::parse(NIOME_DISCORD_URL) {
        open_link(&url);
    }
}

#[tauri::command]
async fn link_loa_logs_db(
    app: AppHandle,
    caller: Webview,
    editor_generation: u64,
) -> Result<String, String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    #[cfg(windows)]
    {
        if !lock_state(&app.state::<SharedState>()).can_link_read_files(editor_generation) {
            return Err("Open https://neria.lol for editing before linking a file.".to_owned());
        }
        let app_handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let path = config::ensure_loa_logs_hardlink(
                std::env::var_os("LOCALAPPDATA").as_deref(),
                std::env::var_os("USERPROFILE").as_deref(),
            )?;
            if !platform::is_regular_read_file(&path) {
                return Err(
                    "NeriaData\\encounters.db could not be verified as a regular file.".to_owned(),
                );
            }
            let shared = app_handle.state::<SharedState>();
            let mut st = lock_state(&shared);
            if !st.can_link_read_files(editor_generation) {
                return Err("Editor context changed.".to_owned());
            }
            let accepted = st.register_editor_read_files(editor_generation, vec![path]);
            accepted
                .into_iter()
                .next()
                .ok_or_else(|| "Maximum of 8 persistent read-only files reached.".to_owned())
        })
        .await
        .map_err(|_| "Failed to link LOA Logs database.".to_owned())?
    }
    #[cfg(not(windows))]
    {
        let _ = (app, editor_generation);
        Err("Persistent file linking is only supported on Windows.".to_owned())
    }
}

/// Closes the webviews of a site, first revoking its file permission when `clear` is set.
fn retire_file_context(app: &AppHandle, previous_url: &str, live_labels: &[String], clear: bool) {
    let live: Vec<_> = live_labels
        .iter()
        .filter_map(|label| app.get_webview(label))
        .collect();
    #[cfg(windows)]
    if clear {
        if let Ok(url) = Url::parse(previous_url) {
            let origin = url.origin().ascii_serialization();
            for view in &live {
                platform::clear_file_permission(view, origin.clone(), true);
            }
            if live.is_empty() {
                let profile_view = [TITLEBAR_LABEL, SIDEBAR_LABEL, EDITOR_LABEL]
                    .iter()
                    .find_map(|label| app.get_webview(label));
                if let Some(view) = profile_view {
                    platform::clear_file_permission(&view, origin, false);
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (previous_url, clear);
    for wv in &live {
        close_app_webview(wv);
    }
}

fn save_editor_icon(
    app: &AppHandle,
    generation: u64,
    save: impl FnOnce(&std::path::Path) -> Result<String, String>,
) -> Result<String, String> {
    let shared = app.state::<SharedState>();
    let _io = shared.icon_io.lock().unwrap_or_else(|e| e.into_inner());
    let dir = {
        let st = lock_state(&shared);
        if !matches!(st.editor_view, Some(EditorView::App(_))) || st.editor_generation != generation
        {
            return Err("Editor context changed.".to_string());
        }
        st.config_dir.clone()
    };
    let icon = save(&dir)?;
    if editor_generation(app)? != generation {
        return Err("Editor context changed.".to_string());
    }
    Ok(icon)
}

#[tauri::command]
async fn upload_custom_icon(
    app: AppHandle,
    caller: Webview,
    request: Request<'_>,
) -> Result<IconResult, String> {
    if caller.label() != "app-editor" {
        return Err("Unauthorized".to_string());
    }
    let generation = editor_generation(&app)?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected binary image data.".to_string());
    };
    if bytes.len() > MAX_UPLOAD_ICON_BYTES {
        return Err("Image must be 2 MB or smaller.".to_string());
    }
    let bytes = bytes.clone();
    let hint = request
        .headers()
        .get("x-icon-name")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("custom")
        .to_owned();
    let icon_ref = tauri::async_runtime::spawn_blocking(move || {
        save_editor_icon(&app, generation, |dir| {
            save_uploaded_icon(dir, &bytes, &hint)
        })
    })
    .await
    .map_err(|_| "Icon upload task failed.".to_string())??;
    let preview_url = icon_ref_to_preview_url(&icon_ref)
        .ok_or_else(|| "Failed to build icon preview URL.".to_string())?;
    Ok(IconResult {
        icon: icon_ref,
        preview_url,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn save_app_entry(
    app: AppHandle,
    caller: Webview,
    existing_id: Option<String>,
    name: String,
    url: String,
    icon: String,
    keep_alive: bool,
    editor_generation: u64,
    persistent_read_files: Option<Vec<String>>,
    custom_css: Option<String>,
) -> Result<String, String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_string());
    }
    let custom_css = custom_css
        .map(|css| config::validate_custom_css(&css))
        .transpose()?;
    let parsed_url = normalize_user_url(&url)?;
    let clean_name = name.trim().to_string();
    let final_name = if clean_name.is_empty() {
        parsed_url
            .host_str()
            .unwrap_or("Website")
            .strip_prefix("www.")
            .unwrap_or_else(|| parsed_url.host_str().unwrap_or("Website"))
            .to_string()
    } else {
        clean_name
    };
    if is_app_name_too_long(&final_name) {
        return Err("Name must be 80 characters or fewer.".to_string());
    }
    let clean_icon = if is_valid_icon_ref(icon.trim()) {
        icon.trim().to_string()
    } else {
        String::new()
    };

    let saved_id = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);

        if st.editor_view.as_ref() != Some(&EditorView::App(existing_id.clone()))
            || st.editor_generation != editor_generation
            || st.pending_app_save.is_some()
        {
            return Err("Editor context changed.".to_owned());
        }
        let (saved_id, is_new, navigate_to, retire) = if let Some(ref target_id) = existing_id {
            let Some(index) = st.config.apps.iter().position(|a| a.id == *target_id) else {
                return Err("Website to edit no longer exists.".to_string());
            };
            let entry = &st.config.apps[index];
            let previous_url = entry.url.clone();
            let url_changed = previous_url != parsed_url.as_str();
            let origin_changed =
                Url::parse(&previous_url).is_ok_and(|url| url.origin() != parsed_url.origin());
            let files = files_for_app_save(
                Some(&previous_url),
                &parsed_url,
                persistent_read_files.unwrap_or_else(|| entry.persistent_read_files.clone()),
            );
            let known_path =
                |file: &str, list: &[String]| list.iter().any(|old| same_read_path(old, file));
            if !config::read_files_authorized_for_save(
                &files,
                &entry.persistent_read_files,
                &st.editor_picked_read_files,
            ) {
                return Err("Use Link File to select each file before saving.".to_owned());
            }
            let revoke = entry
                .persistent_read_files
                .iter()
                .any(|old| !known_path(old, &files));
            let files_changed = entry.persistent_read_files != files;
            let entry = &mut st.config.apps[index];
            entry.name.clone_from(&final_name);
            entry.url = parsed_url.as_str().to_string();
            entry.icon = clean_icon;
            entry.keep_alive = keep_alive;
            entry.persistent_read_files = files;
            if let Some(css) = custom_css {
                entry.custom_css = css;
            }

            let retired = (files_changed || origin_changed)
                .then_some((previous_url, revoke || origin_changed));
            (
                target_id.clone(),
                false,
                url_changed.then_some(parsed_url),
                retired,
            )
        } else {
            let new_id = slugify_unique_id(&final_name, &parsed_url, &st.config.apps);
            st.config.apps.push(AppConfigEntry {
                id: new_id.clone(),
                name: final_name.clone(),
                url: parsed_url.as_str().to_string(),
                icon: clean_icon,
                keep_alive,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: custom_css.unwrap_or_default(),
            });
            (new_id, true, None, None)
        };
        st.pending_app_save = Some(PendingAppSave {
            editor_generation,
            reply_received: false,
            id: saved_id.clone(),
            name: final_name,
            is_new,
            keep_alive,
            navigate_to,
            retire,
        });
        saved_id
    };

    persist_app_config(&app);
    Ok(saved_id)
}

// Runs on a worker after actual editor closure, even if that renderer died before the reply.
fn finish_app_save(app: &AppHandle, pending: PendingAppSave) {
    let PendingAppSave {
        id,
        name,
        is_new,
        keep_alive,
        navigate_to,
        retire,
        ..
    } = pending;
    let mut recreate_active = false;
    if let Some((previous_url, clear)) = retire {
        let origin_changed = navigate_to.as_ref().is_some_and(|url| {
            Url::parse(&previous_url).is_ok_and(|old| old.origin() != url.origin())
        });
        let live: Vec<(String, String)> = {
            let shared = app.state::<SharedState>();
            let st = lock_state(&shared);
            st.tab_ids(&id)
                .into_iter()
                .filter_map(|tab| Some((tab.clone(), st.live_labels.get(&tab)?.clone())))
                .collect()
        };
        // Each tab reopens where it was.
        for (tab, label) in &live {
            save_webview_url(app, tab, label);
        }
        let labels = {
            let shared = app.state::<SharedState>();
            let mut st = lock_state(&shared);
            let labels = if origin_changed {
                // The other tabs belong to the previous website.
                st.reset_site_tabs(&id)
            } else {
                st.take_live_site(&id)
            };
            recreate_active = st.active_id == id && !labels.is_empty();
            labels
        };
        retire_file_context(app, &previous_url, &labels, clear);
    }
    let live_labels = lock_state(&app.state::<SharedState>()).live_site_labels(&id);
    if let Some(entry) = find_config_app(app, &id) {
        for wv in live_labels.iter().filter_map(|label| app.get_webview(label)) {
            apply_custom_css(&wv, &entry);
        }
    }
    sync_app_keep_alive(app, &id, Some(keep_alive), navigate_to.clone());
    if is_new || recreate_active {
        activate_app(app, &id, navigate_to, true);
    }
    sync_window_title(app);
    emit_rail_state(app);
    emit_rail_announcement(
        app,
        if is_new {
            format!("Added {name}")
        } else {
            format!("Updated {name}")
        },
    );
}

// Async because it can create a webview, see `activate_app`.
#[tauri::command]
async fn delete_app_entry(app: AppHandle, caller: Webview, id: String) -> Result<(), String> {
    if caller.label() != "app-editor" && caller.label() != "sidebar" {
        return Err("Unauthorized".to_string());
    }
    if caller.label() == EDITOR_LABEL {
        editor_generation(&app)?;
    }
    let res = remove_app_internal(&app, &id);
    if res.is_ok() {
        close_editor_overlay(&app, true);
    }
    res
}

// Async because it can create a webview, see `activate_app`.
#[tauri::command]
async fn reset_default_apps(app: AppHandle, caller: Webview) -> Result<(), String> {
    if caller.label() != EDITOR_LABEL {
        return Err("Unauthorized".to_string());
    }

    let (to_retire, first_id) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if !matches!(st.editor_view, Some(EditorView::Settings(_))) {
            return Err("Settings are closed.".to_owned());
        }
        let mut defaults = default_config();
        let default_ids: HashSet<&str> = defaults.apps.iter().map(|a| a.id.as_str()).collect();

        let changed: Vec<_> = st
            .config
            .apps
            .iter()
            .filter(|old| {
                !default_ids.contains(old.id.as_str())
                    || !old.persistent_read_files.is_empty()
                    || defaults
                        .apps
                        .iter()
                        .any(|new| new.id == old.id && new.url != old.url)
            })
            .map(|old| (old.id.clone(), old.url.clone()))
            .collect();
        let to_retire: Vec<_> = changed
            .into_iter()
            .map(|(id, url)| {
                (url, st.reset_site_tabs(&id))
            })
            .collect();

        for entry in &mut defaults.apps {
            let Some(old) = st.config.apps.iter().find(|app| app.id == entry.id) else {
                continue;
            };
            entry.zoom_factor = old.zoom_factor;
            if old.url == entry.url {
                entry.custom_css.clone_from(&old.custom_css);
            }
        }
        st.config.apps = defaults.apps;
        st.keep_alive_ids = keep_alive_ids_from_apps(&st.config.apps);
        let first_id = st
            .config
            .apps
            .first()
            .map(|a| a.id.clone())
            .unwrap_or_default();

        (to_retire, first_id)
    };

    for (url, labels) in to_retire {
        retire_file_context(&app, &url, &labels, true);
    }
    persist_app_config(&app);
    sync_tray_menu(&app);
    if !first_id.is_empty() {
        activate_app(&app, &first_id, None, true);
    } else {
        close_editor_overlay(&app, false);
        sync_window_title(&app);
        emit_rail_state(&app);
    }
    persist_session_state(&app);
    emit_rail_announcement(&app, "Reset sidebar to default apps");
    Ok(())
}

#[tauri::command]
fn get_app_version(app: AppHandle, caller: Webview) -> String {
    if caller.label() != TITLEBAR_LABEL
        || !lock_state(&app.state::<SharedState>())
            .branding
            .updates_enabled
    {
        return String::new();
    }
    APP_VERSION.to_string()
}

#[tauri::command]
async fn check_for_update(app: AppHandle, caller: Webview) -> Result<UpdateCheckResult, String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_string());
    }
    let branding = lock_state(&app.state::<SharedState>()).branding;
    let result = tauri::async_runtime::spawn_blocking(move || check_latest_release(branding))
        .await
        .map_err(|_| "Update check task failed.".to_string())??;

    log_info(format!(
        "Update check: current=v{}, latest=v{}, available={}, can_self_update={}",
        result.current_version, result.latest_version, result.update_available, result.can_self_update
    ));
    Ok(result)
}

#[tauri::command]
async fn install_update(app: AppHandle, caller: Webview) -> Result<InstallUpdateResult, String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_string());
    }

    let branding = lock_state(&app.state::<SharedState>()).branding;
    let info = tauri::async_runtime::spawn_blocking(move || check_latest_release(branding))
        .await
        .map_err(|_| "Update check task failed.".to_string())??;

    if !info.update_available {
        return Ok(InstallUpdateResult {
            restarting: false,
            opened_browser: false,
            message: format!("Already up to date (v{})", info.current_version),
        });
    }

    if !info.can_self_update {
        let fallback_url = Url::parse(&info.release_url)
            .or_else(|_| Url::parse(RELEASES_PAGE_URL))
            .ok();
        if let Some(url) = fallback_url {
            open_in_system_browser(&url)?;
        }
        let reason = info
            .fallback_reason
            .unwrap_or_else(|| "Opened GitHub release page to download the update.".to_string());
        log_warn(format!("Self-update fallback: {reason}"));
        return Ok(InstallUpdateResult {
            restarting: false,
            opened_browser: true,
            message: reason,
        });
    }

    log_info(format!(
        "Starting self-update from v{} to v{}",
        info.current_version, info.latest_version
    ));
    let info_for_dl = info.clone();
    let staged = tauri::async_runtime::spawn_blocking(move || {
        download_and_verify_update(branding, &info_for_dl)
    })
    .await
    .map_err(|_| "Update download task failed.".to_string())??;

    launch_installer(branding, &staged)?;
    log_info(format!(
        "Verified the Ed25519 signature and launched the v{} installer; exiting so it can replace the app",
        info.latest_version
    ));

    if let Some(window) = app.get_window("main") {
        capture_window_bounds(&window);
    }
    persist_session_state(&app);
    mark_clean_shutdown();
    {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        st.quitting = true;
        st.shutting_down = true;
        shared.hibernate_cvar.notify_all();
    }

    let exit_handle = app.clone();
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(150));
        exit_handle.exit(0);
    });

    Ok(InstallUpdateResult {
        restarting: true,
        opened_browser: false,
        message: format!("Updating to v{}...", info.latest_version),
    })
}

#[tauri::command]
fn get_rail_state(app: AppHandle, caller: Webview) -> Option<RailState> {
    if caller.label() != "sidebar" {
        return None;
    }
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    Some(build_rail_state(&st))
}

#[tauri::command]
async fn switch_app(app: AppHandle, caller: Webview, id: String) {
    if caller.label() != "sidebar" {
        return;
    }
    activate_app(&app, &id, None, false);
}

#[tauri::command]
async fn open_home(app: AppHandle, caller: Webview) {
    if caller.label() != SIDEBAR_LABEL {
        return;
    }
    show_home(&app);
}

fn resolve_app_current_url(app: &AppHandle, id: &str) -> Option<Url> {
    let entry = find_config_app(app, id)?;
    let (live_label, saved_url) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        let tab = st.active_tab_of(id);
        (st.live_labels.get(tab).cloned(), st.last_urls.get(tab).cloned())
    };

    live_label
        .and_then(|label| app.get_webview(&label))
        .and_then(|wv| wv.url().ok())
        .filter(is_web_url)
        .or(saved_url)
        .or_else(|| entry.url.parse::<Url>().ok())
}

fn reset_app_to_home(app: &AppHandle, id: &str) {
    let Some(entry) = find_config_app(app, id) else {
        return;
    };
    let Ok(home_url) = entry.url.parse::<Url>() else {
        return;
    };
    activate_app(app, &entry.id, Some(home_url), true);
    emit_rail_announcement(app, format!("Reset {} to home page", entry.name));
}

fn reload_specific_app(app: &AppHandle, id: &str) {
    let Some(entry) = find_config_app(app, id) else {
        return;
    };

    let (label, needs_activation) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if st.minimized {
            return;
        }
        let tab = st.active_tab_of(id);
        let label = st.live_labels.get(tab);
        let needs_activation = label.is_some_and(|label| {
            is_suspended_background_tab(&st, tab, label)
                || (st.is_active_tab(tab) && st.power_low.contains(label))
        });
        (label.cloned(), needs_activation)
    };
    let Some(mut wv) = label.and_then(|label| app.get_webview(&label)) else {
        activate_app(app, id, None, true);
        emit_rail_announcement(app, format!("Reloading {}", entry.name));
        return;
    };
    if needs_activation {
        activate_app(app, id, None, true);
        let shared = app.state::<SharedState>();
        let label = {
            let st = lock_state(&shared);
            st.live_labels.get(st.active_tab_of(id)).cloned()
        };
        let Some(active_wv) = label.and_then(|label| app.get_webview(&label)) else {
            return;
        };
        wv = active_wv;
    }
    perform_webview_navigation(&wv, NavAction::Reload);
    if current_active_id(app) == id {
        let _ = wv.set_focus();
    }
    emit_rail_announcement(app, format!("Reloading {}", entry.name));
}

fn sync_app_keep_alive(
    app: &AppHandle,
    id: &str,
    requested: Option<bool>,
    navigate_to: Option<Url>,
) -> Option<(bool, String)> {
    let shared = app.state::<SharedState>();
    // Keep alive applies to the first tab, a new address to the one the site is showing.
    let (tab, enabled, entry_name, power_change, label, navigate_label, spawn_hidden) = {
        let mut st = lock_state(&shared);
        let tab = st.first_tab_of(id).to_owned();
        let shown_tab = st.active_tab_of(id).to_owned();
        let was_enabled = is_keep_alive_state(&st, &tab);
        let entry = set_keep_alive_state(&mut st, id, requested, Instant::now())?;
        let enabled = entry.keep_alive;
        if let Some(url) = &navigate_to {
            st.record_url(&shown_tab, url);
        }
        let power_change = was_enabled != enabled && (!st.is_active_tab(&tab) || st.minimized);
        let label = st.live_labels.get(&tab).cloned();
        let navigate_label = st.live_labels.get(&shown_tab).cloned();
        if power_change {
            if let Some(label) = &label {
                st.power_low.insert(label.clone());
            }
        }
        let spawn_hidden = enabled.then(|| reserve_hidden_tab(&mut st, &tab)).flatten();
        (tab, enabled, entry.name, power_change, label, navigate_label, spawn_hidden)
    };
    persist_app_config(app);

    if let Some((label, url)) = spawn_hidden {
        spawn_hidden_tab(app, &tab, &label, url);
    }
    let navigated = navigate_to.is_some() && navigate_label == label;
    let kept = label
        .as_ref()
        .filter(|_| power_change)
        .and_then(|label| app.get_webview(label));
    if let Some(wv) = kept.as_ref().filter(|_| enabled) {
        resume_webview(wv);
        let _ = wv.hide();
        set_keep_alive_low_memory(wv, true);
    }
    if let Some((url, wv)) =
        navigate_to.zip(navigate_label.and_then(|label| app.get_webview(&label)))
    {
        let _ = wv.navigate(url);
    }
    if let Some((wv, label)) = kept.as_ref().zip(label.as_ref()).filter(|_| !enabled) {
        set_keep_alive_low_memory(wv, false);
        // The webview still reports the old address right after `navigate`.
        if !navigated {
            save_webview_url(app, &tab, label);
        }
        suspend_webview(wv);
    }

    shared.hibernate_cvar.notify_one();
    sync_tray_menu(app);
    Some((enabled, entry_name))
}

fn toggle_keep_alive_for_app(app: &AppHandle, id: &str) {
    let Some((enabled, name)) = sync_app_keep_alive(app, id, None, None) else {
        return;
    };
    emit_rail_state(app);
    let msg = if enabled {
        format!("Keep-alive enabled for {name}")
    } else {
        format!("Keep-alive disabled for {name}")
    };
    emit_rail_announcement(app, msg);
}

fn store_app_zoom(app: &AppHandle, id: &str, label: &str, factor: f64) {
    let shared = app.state::<SharedState>();
    {
        let mut st = lock_state(&shared);
        // Background tabs only follow the site's zoom, so a late event from one cannot undo a change.
        if !st.is_active_tab(id) || st.live_labels.get(id).map(String::as_str) != Some(label) {
            return;
        }
        let site = site_of(id);
        let Some(entry) = st.config.apps.iter_mut().find(|entry| entry.id == site) else {
            return;
        };
        if entry.zoom_factor.unwrap_or(DEFAULT_ZOOM) == factor {
            return;
        }
        entry.zoom_factor = Some(factor);
    }
    persist_app_config(app);
    emit_rail_state(app);
}

fn execute_shortcut(app: &AppHandle, label: &str, action: ShortcutAction) {
    match action {
        ShortcutAction::SwitchIndex(idx) => {
            let target = {
                let shared = app.state::<SharedState>();
                let id = lock_state(&shared)
                    .config
                    .apps
                    .get(idx)
                    .map(|a| a.id.clone());
                id
            };
            if let Some(id) = target {
                activate_app(app, &id, None, true);
            }
        }
        ShortcutAction::CycleTab { forward } => {
            let target = {
                let shared = app.state::<SharedState>();
                let st = lock_state(&shared);
                next_tab_id(&st.config.apps, &st.active_id, forward)
            };
            if let Some(target_id) = target {
                activate_app(app, &target_id, None, true);
            }
        }
        ShortcutAction::GoBack => {
            let active_id = current_active_id(app);
            navigate_active_webview(app, &active_id, NavAction::Back);
        }
        ShortcutAction::GoForward => {
            let active_id = current_active_id(app);
            navigate_active_webview(app, &active_id, NavAction::Forward);
        }
        ShortcutAction::Reload => {
            let active_id = current_active_id(app);
            navigate_active_webview(app, &active_id, NavAction::Reload);
        }
        ShortcutAction::ResetHome => {
            let active_id = current_active_id(app);
            reset_app_to_home(app, &active_id);
        }
        ShortcutAction::NewTab => {
            let site = current_active_id(app);
            // Home has no tabs.
            if site.is_empty() {
                return;
            }
            if let Err(error) = open_new_tab(app, &site, None) {
                show_tab_error(app, error);
            }
        }
        ShortcutAction::CloseTab => {
            let tab = {
                let shared = app.state::<SharedState>();
                let st = lock_state(&shared);
                (!st.minimized && st.tab_count(&st.active_id) > 1)
                    .then(|| st.active_tab().to_owned())
            };
            if let Some(tab) = tab {
                let _ = close_tab(app, &tab);
            }
        }
        ShortcutAction::FocusUrlBar => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                {
                    let shared = handle.state::<SharedState>();
                    let st = lock_state(&shared);
                    // Home has no address.
                    if st.minimized || st.home {
                        return;
                    }
                }
                if let Some(titlebar) = handle.get_webview(TITLEBAR_LABEL) {
                    let _ = titlebar.set_focus();
                    let _ = handle.emit_to(TITLEBAR_LABEL, "focus-url-bar", ());
                }
            });
        }
        ShortcutAction::ToggleAlwaysOnTop | ShortcutAction::Zoom(_) => {
            let handle = app.clone();
            let label = label.to_owned();
            let _ = app.run_on_main_thread(move || {
                if action == ShortcutAction::ToggleAlwaysOnTop
                    && matches!(
                        label.as_str(),
                        TITLEBAR_LABEL | SIDEBAR_LABEL | EDITOR_LABEL | HOME_LABEL
                    )
                {
                    toggle_window_pin(&handle);
                    return;
                }

                let (id, zoom) = {
                    let shared = handle.state::<SharedState>();
                    let st = lock_state(&shared);
                    let id = st.active_tab();
                    if st.minimized
                        || st.editor_view.is_some()
                        || st.live_labels.get(id).map(String::as_str) != Some(label.as_str())
                    {
                        return;
                    }
                    let zoom = st
                        .config
                        .apps
                        .iter()
                        .find(|entry| entry.id == st.active_id)
                        .and_then(|entry| entry.zoom_factor)
                        .unwrap_or(DEFAULT_ZOOM);
                    (id.to_owned(), zoom)
                };
                if let ShortcutAction::Zoom(step) = action {
                    let next = step.apply(zoom);
                    if let Some(wv) = handle.get_webview(&label) {
                        // Wry applies this through ICoreWebView2Controller::SetZoomFactor.
                        if wv.set_zoom(next).is_ok() {
                            store_app_zoom(&handle, &id, &label, next);
                        }
                    }
                } else {
                    toggle_window_pin(&handle);
                }
            });
        }
    }
}

fn handle_context_menu_action(
    app: &AppHandle,
    action: ContextMenuAction,
    app_id: &str,
) -> Result<(), String> {
    let Some(entry) = find_config_app(app, app_id) else {
        return Err("Website not found.".to_owned());
    };

    match action {
        ContextMenuAction::Reload => reload_specific_app(app, app_id),
        ContextMenuAction::ResetHome => reset_app_to_home(app, app_id),
        ContextMenuAction::CopyUrl => {
            if let (Some(window), Some(url)) =
                (app.get_window("main"), resolve_app_current_url(app, app_id))
            {
                if copy_text_to_clipboard(&window, url.as_str()) {
                    emit_rail_announcement(app, format!("Copied URL for {}", entry.name));
                }
            }
        }
        ContextMenuAction::OpenBrowser => {
            if let Some(url) = resolve_app_current_url(app, app_id) {
                open_in_system_browser(&url).map_err(|error| {
                    format!("Could not open {} in browser: {error}", entry.name)
                })?;
                emit_rail_announcement(app, format!("Opened {} in browser", entry.name));
            }
        }
        ContextMenuAction::HibernateNow => {
            let tabs = lock_state(&app.state::<SharedState>()).tab_ids(app_id);
            let slept = tabs
                .iter()
                .filter(|tab| hibernate_tab(app, tab, |st, id| can_hibernate_tab(st, id, true)))
                .count();
            if slept > 0 {
                trim_process_working_set();
                emit_rail_state(app);
                emit_rail_announcement(app, format!("Put {} to sleep", entry.name));
            }
        }
        ContextMenuAction::ToggleKeepAlive => toggle_keep_alive_for_app(app, app_id),
        ContextMenuAction::MoveUp => {
            let _ = move_app_internal(app, app_id, -1);
        }
        ContextMenuAction::MoveDown => {
            let _ = move_app_internal(app, app_id, 1);
        }
        ContextMenuAction::EditApp => {
            open_editor_overlay(app, EditorView::App(Some(app_id.to_string())))
        }
        ContextMenuAction::RemoveApp => {
            remove_app_internal(app, app_id)?;
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AppMenu {
    can_sleep: bool,
    keep_alive: bool,
    can_move_up: bool,
    can_move_down: bool,
    can_remove: bool,
}

/// Menu rectangle in the sidebar's CSS pixels.
#[derive(serde::Deserialize)]
struct MenuArea {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
}

/// Makes room for the right-click menu beside the rail. The extra width stays clipped away, so the
/// page below remains visible and clickable, until `reveal_app_menu` reports where the menu is.
/// Linux cannot clip a webview, so the whole widened sidebar covers the page until the menu closes.
#[tauri::command]
fn open_app_menu(app: AppHandle, caller: Webview, id: String) -> Option<AppMenu> {
    if caller.label() != "sidebar" {
        return None;
    }
    let menu = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        let index = st.config.apps.iter().position(|a| a.id == id)?;
        let total = st.config.apps.len();
        let keep_alive = st.keep_alive_ids.contains(&id);
        AppMenu {
            can_sleep: st.active_id != id
                && st.tab_ids(&id).iter().any(|tab| can_hibernate_tab(&st, tab, false)),
            keep_alive,
            can_move_up: index > 0,
            can_move_down: index + 1 < total,
            can_remove: total > 1,
        }
    };
    let window = caller.window();
    let scale = window.scale_factor().ok()?;
    let logical = window.inner_size().ok()?.to_logical::<f64>(scale);
    clip_webview(&caller, Some(sidebar_clip(scale, None)));
    let mut size = sidebar_size(logical.height);
    size.width = (SIDEBAR_WIDTH + APP_MENU_SPACE).min(logical.width);
    if resize_sidebar(&caller, size).is_err() {
        clip_webview(&caller, None);
        return None;
    }
    Some(menu)
}

#[tauri::command]
fn reveal_app_menu(caller: Webview, area: MenuArea) {
    if caller.label() != "sidebar" {
        return;
    }
    let scale = caller.window().scale_factor().unwrap_or(1.0);
    clip_webview(&caller, Some(sidebar_clip(scale, Some(&area))));
}

#[tauri::command]
fn close_app_menu(caller: Webview) {
    if caller.label() != "sidebar" {
        return;
    }
    let window = caller.window();
    let scale = window.scale_factor().unwrap_or(1.0);
    if let Ok(size) = window.inner_size() {
        let _ = resize_sidebar(&caller, sidebar_size(size.to_logical::<f64>(scale).height));
    }
    clip_webview(&caller, None);
    sync_content_corner(caller.app_handle());
}

#[tauri::command]
async fn run_app_menu_action(
    app: AppHandle,
    caller: Webview,
    id: String,
    action: ContextMenuAction,
) -> Result<(), String> {
    if caller.label() != "sidebar" {
        return Err("Unauthorized".to_owned());
    }
    if matches!(
        action,
        ContextMenuAction::Reload | ContextMenuAction::ToggleKeepAlive | ContextMenuAction::EditApp
    ) {
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let _ = handle_context_menu_action(&handle, action, &id);
        })
        .map_err(|error| error.to_string())
    } else {
        handle_context_menu_action(&app, action, &id)
    }
}

fn navigate_active_webview(app: &AppHandle, id: &str, action: NavAction) {
    if find_config_app(app, id).is_none() {
        return;
    }

    let (label, was_low, keep_alive, should_wake_hibernated) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.active_id != id {
            return;
        }
        match st.active_label().cloned() {
            Some(label) => {
                let was_low = st.power_low.remove(&label);
                let keep_alive = is_keep_alive_state(&st, st.active_tab());
                (Some(label), was_low, keep_alive, false)
            }
            None => {
                let wake = matches!(action, NavAction::Reload) && !st.minimized;
                (None, false, false, wake)
            }
        }
    };

    if should_wake_hibernated {
        activate_app(app, id, None, false);
        return;
    }

    if let Some(label) = label {
        if let Some(wv) = app.get_webview(&label) {
            if was_low {
                if keep_alive {
                    set_keep_alive_low_memory(&wv, false);
                } else {
                    resume_webview(&wv);
                }
            }
            perform_webview_navigation(&wv, action);
            let _ = wv.set_focus();
        }
    }
}

#[tauri::command]
async fn reload_app(app: AppHandle, caller: Webview, id: String) {
    if caller.label() != "sidebar" {
        return;
    }
    navigate_active_webview(&app, &id, NavAction::Reload);
}

/// Opens a sub-tab at `url`, or at the website's home page. At the tab limit it fails and changes nothing.
fn open_new_tab(app: &AppHandle, site: &str, url: Option<Url>) -> Result<(), String> {
    let entry = find_config_app(app, site).ok_or_else(|| "Website not found.".to_owned())?;
    activate_tab(app, site, TabTarget::New, url, true)?;
    emit_rail_announcement(app, format!("Opened a new tab in {}", entry.name));
    Ok(())
}

// The titlebar's tab and address commands are async because they can create a webview, see `activate_app`.
#[tauri::command]
async fn create_site_tab(app: AppHandle, caller: Webview) -> Result<(), String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    open_new_tab(&app, &current_active_id(&app), None)
}

#[tauri::command]
async fn switch_site_tab(app: AppHandle, caller: Webview, tab_id: String) -> Result<(), String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let site = current_active_id(&app);
    let result = activate_tab(&app, &site, TabTarget::Existing(&tab_id), None, true);
    if result.is_err() {
        // The strip selected the tab before asking.
        emit_site_tabs(&app);
    }
    result
}

#[tauri::command]
async fn close_site_tab(app: AppHandle, caller: Webview, tab_id: String) -> Result<(), String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    if site_of(&tab_id) != current_active_id(&app) {
        return Err("Tab not found.".to_owned());
    }
    close_tab(&app, &tab_id)
}

#[tauri::command]
async fn navigate_active_tab(app: AppHandle, caller: Webview, url: String) -> Result<(), String> {
    if caller.label() != TITLEBAR_LABEL {
        return Err("Unauthorized".to_owned());
    }
    let url = normalize_user_url(&url)?;
    let site = current_active_id(&app);
    activate_tab(&app, &site, TabTarget::LastActive, Some(url), true)
}

#[tauri::command]
async fn go_back_active_tab(app: AppHandle, caller: Webview) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    navigate_active_webview(&app, &current_active_id(&app), NavAction::Back);
}

#[tauri::command]
async fn go_forward_active_tab(app: AppHandle, caller: Webview) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    navigate_active_webview(&app, &current_active_id(&app), NavAction::Forward);
}

#[tauri::command]
async fn reload_active_tab(app: AppHandle, caller: Webview) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    navigate_active_webview(&app, &current_active_id(&app), NavAction::Reload);
}

fn handle_window_resize(
    app: &AppHandle,
    window: &Window,
    physical_size: PhysicalSize<u32>,
    scale: f64,
) {
    let is_visible = is_window_really_visible(window);

    let (action, minimize_to_tray, closed_generation) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let action = classify_window_resize(
            is_visible,
            physical_size.width,
            physical_size.height,
            st.minimized,
        );
        let closed_generation = if action == ResizeAction::Minimize {
            st.mark_window_minimized()
        } else {
            None
        };
        (action, st.config.minimize_to_tray, closed_generation)
    };

    match action {
        ResizeAction::Ignore => {}
        ResizeAction::Minimize => {
            notify_overlay_backdrop(app, "overlay-backdrop-cleared", closed_generation);
            if minimize_to_tray {
                hide_window_reliable(window);
            }
            log_info(format!(
                "Resize -> Minimize (minimize_to_tray={minimize_to_tray}, os_visible_after={})",
                is_window_really_visible(window)
            ));
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let app = handle.clone();
                let _ = handle.run_on_main_thread(move || on_window_minimized(&app, false));
            });
        }
        ResizeAction::Restore => schedule_window_restore(app, window),
        ResizeAction::Layout => {
            let logical = physical_size.to_logical::<f64>(scale);
            capture_window_bounds(window);
            layout_visible_webviews(app, logical);
            emit_titlebar_maximized(app);
            let shared = app.state::<SharedState>();
            if !lock_state(&shared).pending_restore_actions.is_empty() {
                schedule_window_restore(app, window);
            }
        }
    }
}

fn schedule_window_restore(app: &AppHandle, window: &Window) {
    let handle = app.clone();
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        let _ = handle.run_on_main_thread(move || on_window_restored(&window, None));
    });
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TitlebarState {
    app_name: String,
    maximized: bool,
    focused: bool,
    always_on_top: bool,
    rail: RailState,
    site_tabs: SiteTabsState,
}

#[tauri::command]
fn get_titlebar_state(app: AppHandle, caller: Webview) -> Option<TitlebarState> {
    if caller.label() != TITLEBAR_LABEL {
        return None;
    }
    let window = caller.window();
    let maximized = window.is_maximized().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);
    let always_on_top = window.is_always_on_top().unwrap_or(false);
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    Some(TitlebarState {
        app_name: st.branding.name.to_string(),
        maximized,
        focused,
        always_on_top,
        rail: build_rail_state(&st),
        site_tabs: build_site_tabs(&st),
    })
}

fn toggle_window_pin(app: &AppHandle) {
    let Some(window) = app.get_window("main") else {
        return;
    };
    if let Ok(pinned) = window.is_always_on_top() {
        if window.set_always_on_top(!pinned).is_ok() {
            let _ = app.emit_to(TITLEBAR_LABEL, "always-on-top-changed", !pinned);
        }
    }
}

/// The pages own the theme, so the titlebar reports it for the window behind them and the page corner.
#[tauri::command]
fn set_chrome_theme(app: AppHandle, caller: Webview, light: bool) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    let _ = caller.window().set_background_color(Some(chrome_color(light)));
    let changed = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        std::mem::replace(&mut st.light_theme, light) != light
    };
    if changed {
        sync_content_corner(&app);
        persist_session_state(&app);
    }
}

#[tauri::command]
fn toggle_always_on_top(app: AppHandle, caller: Webview) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    toggle_window_pin(&app);
}

#[tauri::command]
fn reset_active_zoom(app: AppHandle, caller: Webview) {
    if caller.label() != TITLEBAR_LABEL {
        return;
    }
    let label = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        st.active_label().cloned()
    };
    if let Some(label) = label {
        execute_shortcut(&app, &label, ShortcutAction::Zoom(ZoomStep::Reset));
    }
}

#[tauri::command]
fn get_working_set_mb(caller: Webview) -> Option<u64> {
    if caller.label() != TITLEBAR_LABEL {
        return None;
    }
    process_working_set_mb()
}

#[tauri::command]
fn sleep_all_inactive_tabs(app: AppHandle, caller: Webview) -> Option<usize> {
    if caller.label() != TITLEBAR_LABEL {
        return None;
    }
    let ids = {
        let shared = app.state::<SharedState>();
        let ids = sleep_all_inactive_ids(&lock_state(&shared));
        ids
    };
    let count = ids
        .iter()
        .filter(|id| hibernate_tab(&app, id, |st, id| can_hibernate_tab(st, id, false)))
        .count();
    trim_process_working_set();
    emit_rail_state(&app);
    Some(count)
}

fn select_copy_url(live: Option<&str>, configured: &str) -> Option<Url> {
    fn parse(raw: &str) -> Option<Url> {
        let (scheme, address) = raw.split_once("://")?;
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            || address.starts_with('/')
            || raw.contains('\\')
            || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return None;
        }
        raw.parse::<Url>().ok().filter(|url| url.has_host())
    }
    live.and_then(parse).or_else(|| parse(configured))
}

#[tauri::command]
fn copy_active_app_url(app: AppHandle, caller: Webview) -> bool {
    if caller.label() != TITLEBAR_LABEL {
        return false;
    }
    let (label, saved, configured) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        let Some(entry) = st.config.apps.iter().find(|entry| entry.id == st.active_id) else {
            return false;
        };
        let saved = st.last_urls.get(st.active_tab()).cloned();
        (st.active_label().cloned(), saved, entry.url.clone())
    };
    // On Windows, Webview::url reads the live WebView2 Source().
    let live = label
        .and_then(|label| app.get_webview(&label))
        .and_then(|wv| wv.url().ok())
        .filter(is_web_url)
        .or(saved);
    select_copy_url(live.as_ref().map(Url::as_str), &configured)
        .is_some_and(|url| copy_text_to_clipboard(&caller.window(), url.as_str()))
}

/// The sidebar reaches the top edge of the window, so its empty area also drags and maximizes it.
fn can_run_window_action(label: &str, action: &str) -> bool {
    match label {
        TITLEBAR_LABEL => true,
        "sidebar" => matches!(action, "drag" | "toggle-maximize"),
        _ => false,
    }
}

// Sync command: runs on the main thread, so `start_dragging` starts the native move loop
// while the mouse button is still held down.
#[tauri::command]
fn titlebar_action(caller: Webview, action: String) {
    if !can_run_window_action(caller.label(), &action) {
        return;
    }
    let window = caller.window();
    match action.as_str() {
        "drag" => {
            let _ = window.start_dragging();
        }
        "minimize" => {
            // GTK does not report minimizing as a resize, which is how Windows gets to the tray.
            #[cfg(target_os = "linux")]
            {
                let app = window.app_handle();
                let to_tray = lock_state(&app.state::<SharedState>()).config.minimize_to_tray;
                if to_tray {
                    capture_window_bounds(&window);
                    hide_main_window_to_tray(app);
                    return;
                }
            }
            let _ = window.minimize();
        }
        "toggle-maximize" => {
            if window.is_maximized().unwrap_or(false) {
                let _ = window.unmaximize();
            } else {
                let _ = window.maximize();
            }
        }
        // Goes through CloseRequested, so close-to-tray keeps working.
        "close" => {
            let _ = window.close();
        }
        _ => {}
    }
}

fn resolve_config_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

#[derive(Clone, Copy, Debug)]
pub struct AppBranding {
    pub name: &'static str,
    pub mutex_name: &'static str,
    updates_enabled: bool,
}

pub const ARKESIA_BRANDING: AppBranding = AppBranding {
    name: "Arkesia",
    mutex_name: "Local\\ArkesiaDualWebViewSingleInstance",
    updates_enabled: false,
};

pub const LOA_DOCK_BRANDING: AppBranding = AppBranding {
    name: "LOA Dock",
    mutex_name: "Local\\LoaDockDualWebViewSingleInstance",
    updates_enabled: true,
};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    run_with_branding(ARKESIA_BRANDING, tauri::generate_context!());
}

pub fn run_with_branding(branding: AppBranding, context: tauri::Context<tauri::Wry>) {
    let Some(instance_guard) = acquire_single_instance(branding.mutex_name, branding.name) else {
        return;
    };
    let wake_listener = instance_guard.take_wake_listener();

    tauri::Builder::default()
        .register_uri_scheme_protocol("appicon", |ctx, request| {
            let filename = request.uri().path().trim_start_matches('/');
            let config_dir = {
                let shared = ctx.app_handle().state::<SharedState>();
                let d = lock_state(&shared).config_dir.clone();
                d
            };
            if let Some((bytes, mime)) = read_custom_icon(&config_dir, filename) {
                tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", mime)
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .body(bytes)
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
            } else {
                tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_titlebar_state,
            titlebar_action,
            toggle_always_on_top,
            set_chrome_theme,
            reset_active_zoom,
            get_working_set_mb,
            sleep_all_inactive_tabs,
            copy_active_app_url,
            create_site_tab,
            switch_site_tab,
            close_site_tab,
            navigate_active_tab,
            go_back_active_tab,
            go_forward_active_tab,
            reload_active_tab,
            get_rail_state,
            switch_app,
            open_home,
            reload_app,
            open_app_menu,
            reveal_app_menu,
            close_app_menu,
            run_app_menu_action,
            reorder_apps,
            move_app,
            open_app_editor,
            open_settings_overlay,
            close_app_editor,
            get_editor_context,
            overlay_ready,
            get_overlay_backdrop,
            get_settings_state,
            save_settings,
            set_accent_color,
            set_language,
            set_hotkey_recording,
            fetch_website_icon,
            upload_custom_icon,
            save_app_entry,
            link_loa_logs_db,
            open_niome_discord,
            delete_app_entry,
            reset_default_apps,
            get_app_version,
            check_for_update,
            install_update
        ])
        .setup(move |app| {
            let config_dir = resolve_config_dir(app.handle());
            let _logs_dir = init_logging(&config_dir, branding.name, APP_VERSION);
            let cfg = load_or_init_config(&config_dir);
            #[cfg(windows)]
            let global_hotkey = cfg.global_hotkey.clone();
            sweep_orphan_icons(&config_dir, &cfg.apps);
            let session = load_session_state(&config_dir);
            log_info(format!(
                "Loaded config ({} apps, hibernate={}s, min_hibernate={}s, close_to_tray={})",
                cfg.apps.len(),
                cfg.hibernate_after_secs,
                cfg.minimized_hibernate_after_secs,
                cfg.close_to_tray
            ));

            let mut win_builder = WindowBuilder::new(app, "main")
                .title(branding.name)
                .decorations(false)
                .shadow(true)
                .background_color(chrome_color(session.light_theme));
            let saved_bounds = session.window.filter(|bounds| {
                app.available_monitors().is_ok_and(|monitors| {
                    monitors.iter().any(|monitor| {
                        bounds.intersects_monitor(
                            *monitor.position(),
                            *monitor.size(),
                            monitor.scale_factor(),
                        )
                    })
                })
            });
            if let Some(bounds) = saved_bounds {
                win_builder = win_builder
                    .inner_size(bounds.width as f64, bounds.height as f64)
                    .position(bounds.x as f64, bounds.y as f64);
            } else {
                win_builder = win_builder.inner_size(INITIAL_WIDTH, INITIAL_HEIGHT);
            }

            let window = win_builder.build()?;
            #[cfg(target_os = "linux")]
            platform::init_layout(&window)?;
            let initial_bounds = saved_bounds.or_else(|| normal_window_bounds(&window));
            if saved_bounds.is_some_and(|bounds| bounds.maximized) {
                window.maximize()?;
            }

            let scale = window.scale_factor().unwrap_or(1.0);
            let initial_logical = window
                .inner_size()
                .map(|s| s.to_logical::<f64>(scale))
                .unwrap_or_else(|_| LogicalSize::new(INITIAL_WIDTH, INITIAL_HEIGHT));

            let startup_plan = plan_startup_tabs(&cfg.apps, session.last_active_app_id.as_deref());
            let keep_alive_ids = keep_alive_ids_from_apps(&cfg.apps);
            let tray_config = cfg.clone();

            app.manage(SharedState {
                inner: Mutex::new(AppState {
                    branding,
                    config: cfg,
                    config_dir,
                    editor_view: None,
                    editor_generation: 0,
                    editor_picked_read_files: Vec::new(),
                    hotkey_recording: None,
                    pending_app_save: None,
                    editor_close: Default::default(),
                    overlay_backdrop: Default::default(),
                    editor_revealed: false,
                    active_id: String::new(),
                    home: startup_plan.is_empty(),
                    site_before_home: String::new(),
                    light_theme: session.light_theme,
                    next_gen: 0,
                    minimized: false,
                    shutting_down: false,
                    quitting: false,
                    window_bounds: initial_bounds,
                    chrome_recovery: HashMap::new(),
                    pending_restore_actions: Vec::new(),
                    site_tabs: HashMap::new(),
                    live_labels: HashMap::new(),
                    inactive_since: HashMap::new(),
                    last_urls: HashMap::new(),
                    power_low: HashSet::new(),
                    keep_alive_ids,
                    loading_tabs: HashSet::new(),
                    nav_history: HashMap::new(),
                    tab_recoveries: HashMap::new(),
                }),
                hibernate_cvar: Condvar::new(),
                icon_io: Mutex::new(()),
            });

            let mut live_labels = HashMap::new();
            let mut power_low = HashSet::new();
            let mut active_id = String::new();
            let mut next_gen = 0;

            for spec in startup_plan {
                next_gen += 1;
                let label = format!("{}-{}", spec.id, next_gen);
                let url: Url = spec.url.parse()?;
                {
                    let shared = app.state::<SharedState>();
                    lock_state(&shared).live_labels.insert(spec.id.clone(), label.clone());
                }
                let child = add_app_webview(app.handle(), &window, &spec.id, &label, url, initial_logical)?;

                if spec.visible {
                    active_id = spec.id.clone();
                } else {
                    let _ = child.hide();
                    set_keep_alive_low_memory(&child, true);
                    power_low.insert(label.clone());
                }

                live_labels.insert(spec.id, label);
            }

            {
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                st.active_id = active_id;
                st.next_gen = next_gen;
                st.live_labels = live_labels;
                st.power_low = power_low;
            }
            sync_window_title(app.handle());

            add_chrome_webview(
                &window,
                "sidebar",
                sidebar_origin(),
                sidebar_size(initial_logical.height),
            )?;
            add_chrome_webview(
                &window,
                TITLEBAR_LABEL,
                titlebar_origin(),
                titlebar_size(initial_logical),
            )?;
            // Shows Home when no website is pinned.
            sync_home(app.handle());

            // GTK gives no webview the keyboard at startup, so shortcuts would need a click first.
            #[cfg(target_os = "linux")]
            {
                let label = {
                    let shared = app.state::<SharedState>();
                    let st = lock_state(&shared);
                    st.active_label().cloned()
                };
                if let Some(active) = label.and_then(|label| app.get_webview(&label)) {
                    let _ = active.set_focus();
                }
            }

            // Re-apply decorations(false) at runtime: guarantees the native caption is gone and,
            // in multi-webview windows (where Tauri skips it at creation), attaches Tauri's
            // undecorated resize handler on top of the title bar: a thin top-edge resize strip.
            // The DWM shadow frame keeps the left/right/bottom resize borders.
            let _ = window.set_decorations(false);

            // Delayed silent update check so startup stays instantaneous.
            if branding.updates_enabled {
                let update_check_handle = app.handle().clone();
                thread::spawn(move || {
                    thread::sleep(std::time::Duration::from_secs(8));
                    #[cfg(windows)]
                    updater::remove_old_installers(branding);
                    if let Ok(info) = check_latest_release(branding) {
                        if info.update_available {
                            log_info(format!(
                                "Background update check found v{} (current v{})",
                                info.latest_version, info.current_version
                            ));
                            let _ = update_check_handle.emit_to(TITLEBAR_LABEL, "update-available", info);
                        }
                    }
                });
            }

            let _ = setup_tray(
                app.handle(),
                branding,
                &tray_config,
                |handle| {
                    let shared = handle.state::<SharedState>();
                    let apps = lock_state(&shared).config.apps.clone();
                    apps
                },
                handle_tray_action,
            );

            if let Some(listener) = wake_listener {
                listener.start(app.handle().clone(), |handle| {
                    log_info("Woken by second instance launch");
                    show_main_window(handle, None);
                });
            }

            {
                let bg_app = app.handle().clone();
                thread::spawn(move || {
                    let shared = bg_app.state::<SharedState>();
                    let mut st = lock_state(&shared);

                    loop {
                        if st.shutting_down {
                            break;
                        }

                        let now = Instant::now();
                        let due_ids = collect_due_hibernations(&st, now);

                        if !due_ids.is_empty() {
                            drop(st);
                            let mut closed_any = false;
                            for id in due_ids {
                                if hibernate_tab(&bg_app, &id, |st, id| {
                                    is_hibernation_due(st, id, Instant::now())
                                }) {
                                    closed_any = true;
                                }
                            }
                            if closed_any {
                                trim_process_working_set();
                                emit_rail_state(&bg_app);
                            }
                            st = lock_state(&shared);
                            continue;
                        }

                        match next_hibernate_wait(&st, now) {
                            None => {
                                st = shared
                                    .hibernate_cvar
                                    .wait(st)
                                    .unwrap_or_else(|e| e.into_inner());
                            }
                            Some(wait_dur) => {
                                let (guard, _) = shared
                                    .hibernate_cvar
                                    .wait_timeout(st, wait_dur)
                                    .unwrap_or_else(|e| e.into_inner());
                                st = guard;
                            }
                        }
                    }
                });
            }

            let app_handle = app.handle().clone();
            let win_handle = window.clone();

            window.on_window_event(move |event| match event {
                WindowEvent::Resized(physical_size) => {
                    let scale = win_handle.scale_factor().unwrap_or(1.0);
                    handle_window_resize(&app_handle, &win_handle, *physical_size, scale);
                }
                WindowEvent::Focused(focused) => {
                    let _ = app_handle.emit_to(TITLEBAR_LABEL, "titlebar-focused", *focused);
                    // GTK can report the window as minimized until just after it is shown again.
                    #[cfg(target_os = "linux")]
                    if *focused && lock_state(&app_handle.state::<SharedState>()).minimized {
                        schedule_window_restore(&app_handle, &win_handle);
                    }
                }
                WindowEvent::Moved(_) => {
                    capture_window_bounds(&win_handle);
                }
                WindowEvent::ScaleFactorChanged {
                    scale_factor,
                    new_inner_size,
                    ..
                } => {
                    if new_inner_size.width > 0 && new_inner_size.height > 0 {
                        let logical = new_inner_size.to_logical::<f64>(*scale_factor);
                        layout_visible_webviews(&app_handle, logical);
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    let (quitting, close_to_tray, should_minimize, closed_generation) = {
                        let shared = app_handle.state::<SharedState>();
                        let mut st = lock_state(&shared);
                        let quitting = st.quitting;
                        let close_to_tray = st.config.close_to_tray;
                        let should_min = !quitting && close_to_tray && !st.minimized;
                        let closed_generation = if should_min {
                            st.mark_window_minimized()
                        } else {
                            None
                        };
                        (quitting, close_to_tray, should_min, closed_generation)
                    };
                    if !quitting && close_to_tray {
                        notify_overlay_backdrop(&app_handle, "overlay-backdrop-cleared", closed_generation);
                        capture_window_bounds(&win_handle);
                        api.prevent_close();
                        // Hide the OS window synchronously BEFORE suspending child webviews,
                        // enforcing Win32 SW_HIDE even if tao's cached visibility flag drifted.
                        hide_window_reliable(&win_handle);
                        log_info(format!(
                            "CloseRequested -> hid to tray (should_minimize={should_minimize}, os_visible_after={})",
                            is_window_really_visible(&win_handle)
                        ));
                        if should_minimize {
                            let handle = app_handle.clone();
                            tauri::async_runtime::spawn(async move {
                                let app = handle.clone();
                                let _ = handle.run_on_main_thread(move || {
                                    on_window_minimized(&app, false);
                                });
                            });
                        }
                    } else {
                        log_info("Main window closing (quit)");
                        capture_window_bounds(&win_handle);
                        persist_session_state(&app_handle);
                        mark_clean_shutdown();
                    }
                }
                WindowEvent::Destroyed => {
                    #[cfg(windows)]
                    platform::destroy_content_corner();
                    let shared = app_handle.state::<SharedState>();
                    let mut st = lock_state(&shared);
                    st.invalidate_editor_overlay();
                    st.shutting_down = true;
                    shared.hibernate_cvar.notify_all();
                }
                _ => {}
            });

            #[cfg(windows)]
            {
                let hotkey = register_global_hotkey(app.handle(), global_hotkey.as_deref())
                    .unwrap_or_else(|error| {
                        log_warn(error);
                        None
                    });
                app.manage(Mutex::new(hotkey));
            }
            Ok(())
        })
        .build(context)
        .expect("error while building tauri application")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                #[cfg(windows)]
                if let Some(state) = _app.try_state::<Mutex<Option<GlobalHotkey>>>() {
                    let hotkey = state.lock().unwrap_or_else(|error| error.into_inner()).take();
                    if let Some(hotkey) = hotkey {
                        if let Err((_, error)) = hotkey.stop() {
                            log_warn(format!("Could not stop global hotkey during shutdown: {error}"));
                        }
                    }
                }
            }
        });
}
