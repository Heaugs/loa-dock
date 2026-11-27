mod config;
mod hibernation;
mod platform;
mod security;
mod tray;

use crate::{
    config::{
        load_or_init_config, load_session_state, save_config, save_session_state, AppConfigEntry,
        SessionState, WindowBounds, INITIAL_HEIGHT, INITIAL_WIDTH,
    },
    hibernation::{
        build_rail_state, collect_due_hibernations, format_context_menu_id, is_keep_alive_state,
        keep_alive_ids_from_apps, lock_state, next_hibernate_wait, next_tab_id,
        parse_context_menu_id, plan_startup_tabs, AppInfo, AppState, ContextMenuAction, RailState,
        SharedState, ShortcutAction,
    },
    platform::{
        acquire_single_instance, attach_history_hook, attach_shortcut_hook, copy_text_to_clipboard,
        open_folder_in_file_manager, open_in_system_browser, perform_webview_navigation,
        resume_webview, set_keep_alive_low_memory, suspend_webview, trim_process_working_set,
        NavAction,
    },
    security::{decide_new_window, evaluate_permission_request, NewWindowDecision},
    tray::{setup_tray, TrayAction},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Condvar, Mutex},
    thread,
    time::Instant,
};
use tauri::{
    menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder},
    webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder},
    window::WindowBuilder,
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalSize, Url, Webview,
    WebviewUrl, Window, WindowEvent,
};

const SIDEBAR_WIDTH: f64 = 64.0;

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

fn find_config_app(app: &AppHandle, id: &str) -> Option<AppConfigEntry> {
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    st.config.apps.iter().find(|a| a.id == id).cloned()
}

fn emit_rail_state(app: &AppHandle) {
    let state = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        build_rail_state(&st)
    };
    let _ = app.emit_to("sidebar", "rail-state-changed", state);
}

fn emit_rail_announcement(app: &AppHandle, message: impl Into<String>) {
    let _ = app.emit_to("sidebar", "rail-announcement", message.into());
}

fn capture_window_bounds(window: &Window) -> Option<WindowBounds> {
    if window.is_minimized().unwrap_or(false) {
        return None;
    }
    let scale = window.scale_factor().unwrap_or(1.0);
    let phys_size = window.inner_size().ok()?;
    if phys_size.width == 0 || phys_size.height == 0 {
        return None;
    }
    let phys_pos = window.outer_position().ok()?;
    let logical_size = phys_size.to_logical::<f64>(scale);
    let logical_pos = phys_pos.to_logical::<f64>(scale);
    let maximized = window.is_maximized().unwrap_or(false);

    WindowBounds {
        x: logical_pos.x.round() as i32,
        y: logical_pos.y.round() as i32,
        width: logical_size.width.round() as u32,
        height: logical_size.height.round() as u32,
        maximized,
    }
    .sanitized()
}

fn persist_session_state(app: &AppHandle) {
    let (dir, snapshot) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        let state = SessionState {
            version: 1,
            last_active_app_id: if st.active_id.is_empty() {
                None
            } else {
                Some(st.active_id.clone())
            },
            window: st.window_bounds,
        };
        (st.config_dir.clone(), state)
    };
    save_session_state(&dir, &snapshot);
}

fn save_webview_url(app: &AppHandle, id: &str, label: &str) {
    let saved_url = app
        .get_webview(label)
        .and_then(|wv| wv.url().ok())
        .filter(|u| u.scheme() == "http" || u.scheme() == "https");

    if let Some(url) = saved_url {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        st.last_urls.insert(id.to_string(), url);
    }
}

fn layout_visible_webviews(app: &AppHandle, logical: LogicalSize<f64>) {
    let cw = (logical.width - SIDEBAR_WIDTH).max(0.0);

    if let Some(sidebar) = app.get_webview("sidebar") {
        let _ = sidebar.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = sidebar.set_size(LogicalSize::new(SIDEBAR_WIDTH, logical.height));
    }

    let active_label = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if st.minimized {
            None
        } else {
            st.live_labels.get(&st.active_id).cloned()
        }
    };

    if let Some(label) = active_label {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.set_position(LogicalPosition::new(SIDEBAR_WIDTH, 0.0));
            let _ = wv.set_size(LogicalSize::new(cw, logical.height));
        }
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
            let cw = (logical.width - SIDEBAR_WIDTH).max(0.0);
            let _ = wv.set_position(LogicalPosition::new(SIDEBAR_WIDTH, 0.0));
            let _ = wv.set_size(LogicalSize::new(cw, logical.height));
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

fn hibernate_tab(app: &AppHandle, id: &str) -> bool {
    let label = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        if is_keep_alive_state(&st, id) {
            return false;
        }
        if !st.minimized && st.active_id == id {
            return false;
        }
        st.live_labels.get(id).cloned()
    };

    let Some(label) = label else {
        return false;
    };

    let saved_url = app
        .get_webview(&label)
        .and_then(|wv| wv.url().ok())
        .filter(|u| u.scheme() == "http" || u.scheme() == "https");

    let should_close = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if is_keep_alive_state(&st, id) || (!st.minimized && st.active_id == id) {
            false
        } else if st.live_labels.get(id).map(|s| s.as_str()) == Some(label.as_str()) {
            st.live_labels.remove(id);
            st.inactive_since.remove(id);
            st.power_low.remove(&label);
            st.loading_tabs.remove(id);
            st.nav_history.remove(id);
            if let Some(url) = saved_url {
                st.last_urls.insert(id.to_string(), url);
            }
            true
        } else {
            false
        }
    };

    if should_close {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
        emit_rail_state(app);
    }

    should_close
}

fn attach_app_hooks(app: &AppHandle, app_id: String, wv: &Webview) {
    let app_count = {
        let shared = app.state::<SharedState>();
        let count = lock_state(&shared).config.apps.len();
        count
    };
    attach_shortcut_hook(app, wv, app_count, execute_shortcut);
    attach_history_hook(app, app_id, wv, |handle, id, can_back, can_fwd| {
        let changed = {
            let shared = handle.state::<SharedState>();
            let mut st = lock_state(&shared);
            let pair = (can_back, can_fwd);
            st.nav_history.insert(id.to_string(), pair) != Some(pair)
        };
        if changed {
            emit_rail_state(handle);
        }
    });
}

fn build_app_webview(
    app: &AppHandle,
    app_id: String,
    label: &str,
    url: Url,
) -> WebviewBuilder<tauri::Wry> {
    let perm_handle = app.clone();
    let new_window_handle = app.clone();
    let load_handle = app.clone();

    WebviewBuilder::new(label, WebviewUrl::External(url))
        .additional_browser_args(BROWSER_ARGS)
        .disable_drag_drop_handler()
        .on_page_load(move |_wv, payload| {
            let changed = {
                let shared = load_handle.state::<SharedState>();
                let mut st = lock_state(&shared);
                match payload.event() {
                    PageLoadEvent::Started => st.loading_tabs.insert(app_id.clone()),
                    PageLoadEvent::Finished => st.loading_tabs.remove(&app_id),
                }
            };
            if changed {
                emit_rail_state(&load_handle);
            }
        })
        .on_permission_request(move |webview, kind| {
            let current_url = webview.url().ok();
            let shared = perm_handle.state::<SharedState>();
            let st = lock_state(&shared);
            evaluate_permission_request(&st.config.apps, current_url.as_ref(), kind)
        })
        .on_new_window(move |url, features| {
            let decision = {
                let shared = new_window_handle.state::<SharedState>();
                let st = lock_state(&shared);
                decide_new_window(&st.config.apps, &url, features.size().is_some())
            };
            match decision {
                NewWindowDecision::AllowInAppPopup => NewWindowResponse::Allow,
                NewWindowDecision::RouteToApp(target_id) => {
                    let handle = new_window_handle.clone();
                    tauri::async_runtime::spawn(async move {
                        activate_app(&handle, &target_id, Some(url), true);
                    });
                    NewWindowResponse::Deny
                }
                NewWindowDecision::OpenInSystemBrowser => {
                    open_in_system_browser(&url);
                    NewWindowResponse::Deny
                }
                NewWindowDecision::Deny => NewWindowResponse::Deny,
            }
        })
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

fn activate_app(app: &AppHandle, id: &str, navigate_to: Option<Url>, sync_sidebar: bool) {
    let Some(entry) = find_config_app(app, id) else {
        return;
    };

    let shared = app.state::<SharedState>();

    let (prev_id, action, notify_watcher, immediate_hibernate) = {
        let mut st = lock_state(&shared);
        let prev = if st.active_id != id {
            Some(st.active_id.clone())
        } else {
            None
        };

        st.active_id = id.to_string();
        st.inactive_since.remove(id);

        let mut notify = false;
        if let Some(ref old_id) = prev {
            if !is_keep_alive_state(&st, old_id) && st.live_labels.contains_key(old_id) {
                st.inactive_since.insert(old_id.clone(), Instant::now());
                notify = true;
            }
        }

        if let Some(ref url) = navigate_to {
            st.last_urls.insert(id.to_string(), url.clone());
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
            let label = format!("{}-{}", entry.id, st.next_gen);
            st.live_labels.insert(id.to_string(), label.clone());
            TabAction::Create { label, url }
        } else {
            TabAction::None
        };

        let immediate = st.config.hibernate_after_secs == 0;
        (prev, action, notify, immediate)
    };

    if notify_watcher {
        shared.hibernate_cvar.notify_one();
    }

    match action {
        TabAction::Create { label, url } => {
            let mut created = false;
            if let Some(window) = app.get_window("main") {
                if let Ok(phys) = window.inner_size() {
                    if phys.width > 0 && phys.height > 0 {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        let logical = phys.to_logical::<f64>(scale);
                        let cw = (logical.width - SIDEBAR_WIDTH).max(0.0);

                        if let Ok(wv) = window.add_child(
                            build_app_webview(app, entry.id.clone(), &label, url),
                            LogicalPosition::new(SIDEBAR_WIDTH, 0.0),
                            LogicalSize::new(cw, logical.height),
                        ) {
                            attach_app_hooks(app, entry.id.clone(), &wv);
                            created = true;
                        }
                    }
                }
            }
            if !created {
                let mut st = lock_state(&shared);
                if st.live_labels.get(id).map(|s| s.as_str()) == Some(label.as_str()) {
                    st.live_labels.remove(id);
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

    let (to_power_down, active_to_show) = {
        let mut st = lock_state(&shared);
        let active_id = st.active_id.clone();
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
            resize_webview_to_window(app, &wv);
            let _ = wv.show();
            let _ = wv.set_focus();
        }
    }

    emit_rail_state(app);

    if prev_id.is_some() {
        emit_rail_announcement(app, format!("Switched to {}", entry.name));
        persist_session_state(app);
    }

    if immediate_hibernate {
        if let Some(old_id) = prev_id {
            if hibernate_tab(app, &old_id) {
                trim_process_working_set();
            }
        }
    }
}

fn on_window_minimized(app: &AppHandle, hide_to_tray: bool) {
    let shared = app.state::<SharedState>();

    let (to_power_down, suspend_sidebar, notify_watcher) = {
        let mut st = lock_state(&shared);
        if !st.minimized {
            return;
        }

        let mut notify = false;
        let active_id = st.active_id.clone();
        if !is_keep_alive_state(&st, &active_id) && st.live_labels.contains_key(&active_id) {
            st.inactive_since
                .entry(active_id)
                .or_insert_with(Instant::now);
            notify = true;
        }

        if st
            .inactive_since
            .keys()
            .any(|id| !is_keep_alive_state(&st, id))
        {
            notify = true;
        }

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
        (down, sidebar_down, notify)
    };

    if notify_watcher {
        shared.hibernate_cvar.notify_one();
    }

    for (app_id, label) in to_power_down {
        power_down_tab(app, &app_id, &label);
    }

    if suspend_sidebar {
        if let Some(sidebar) = app.get_webview("sidebar") {
            suspend_webview(&sidebar);
        }
    }

    if hide_to_tray {
        if let Some(window) = app.get_window("main") {
            let _ = window.hide();
        }
    }

    persist_session_state(app);
    trim_process_working_set();
}

fn on_window_restored(app: &AppHandle, height: f64) {
    let shared = app.state::<SharedState>();

    let (active_id, resume_sidebar) = {
        let mut st = lock_state(&shared);
        if st.minimized {
            return;
        }
        let active = st.active_id.clone();
        st.inactive_since.remove(&active);
        let sidebar_was_low = st.power_low.remove("sidebar");
        (active, sidebar_was_low)
    };

    shared.hibernate_cvar.notify_one();

    if let Some(sidebar) = app.get_webview("sidebar") {
        if resume_sidebar {
            resume_webview(&sidebar);
        }
        let _ = sidebar.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = sidebar.set_size(LogicalSize::new(SIDEBAR_WIDTH, height));
        let _ = sidebar.show();
    }

    activate_app(app, &active_id, None, false);
}

fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_window("main") else {
        return;
    };

    let was_minimized = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let prev = st.minimized;
        st.minimized = false;
        prev
    };

    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();

    if was_minimized {
        let scale = window.scale_factor().unwrap_or(1.0);
        let height = window
            .inner_size()
            .map(|s| s.to_logical::<f64>(scale).height)
            .unwrap_or(INITIAL_HEIGHT);
        on_window_restored(app, height);
    }
}

fn hide_main_window_to_tray(app: &AppHandle) {
    let should_minimize = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.minimized {
            false
        } else {
            st.minimized = true;
            true
        }
    };
    if should_minimize {
        on_window_minimized(app, true);
    } else if let Some(window) = app.get_window("main") {
        let _ = window.hide();
    }
}

fn handle_tray_action(app: &AppHandle, action: TrayAction) {
    match action {
        TrayAction::ToggleWindow => {
            let is_hidden_or_min = {
                let shared = app.state::<SharedState>();
                let min = lock_state(&shared).minimized;
                min || app
                    .get_window("main")
                    .and_then(|w| w.is_visible().ok())
                    .is_some_and(|v| !v)
            };
            if is_hidden_or_min {
                show_main_window(app);
            } else {
                hide_main_window_to_tray(app);
            }
        }
        TrayAction::SwitchApp(id) => {
            show_main_window(app);
            activate_app(app, &id, None, true);
        }
        TrayAction::ToggleMinimizeToTray => {
            let (dir, cfg) = {
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                st.config.minimize_to_tray = !st.config.minimize_to_tray;
                (st.config_dir.clone(), st.config.clone())
            };
            save_config(&dir, &cfg);
        }
        TrayAction::ToggleCloseToTray => {
            let (dir, cfg) = {
                let shared = app.state::<SharedState>();
                let mut st = lock_state(&shared);
                st.config.close_to_tray = !st.config.close_to_tray;
                (st.config_dir.clone(), st.config.clone())
            };
            save_config(&dir, &cfg);
        }
        TrayAction::OpenConfigFolder => {
            let dir = {
                let shared = app.state::<SharedState>();
                let d = lock_state(&shared).config_dir.clone();
                d
            };
            open_folder_in_file_manager(&dir);
        }
        TrayAction::Quit => {
            if let Some(window) = app.get_window("main") {
                if let Some(bounds) = capture_window_bounds(&window) {
                    let shared = app.state::<SharedState>();
                    lock_state(&shared).window_bounds = Some(bounds);
                }
            }
            persist_session_state(app);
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

#[tauri::command]
fn get_apps(app: AppHandle, caller: Webview) -> Vec<AppInfo> {
    if caller.label() != "sidebar" {
        return Vec::new();
    }
    let shared = app.state::<SharedState>();
    let st = lock_state(&shared);
    st.config
        .apps
        .iter()
        .map(|a| AppInfo {
            id: a.id.clone(),
            name: a.name.clone(),
            url: a.url.clone(),
            icon: a.icon.clone(),
        })
        .collect()
}

#[tauri::command]
fn get_active_app(app: AppHandle, caller: Webview) -> Option<String> {
    if caller.label() != "sidebar" {
        return None;
    }
    let id = current_active_id(&app);
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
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

fn resolve_app_current_url(app: &AppHandle, id: &str) -> Option<Url> {
    let entry = find_config_app(app, id)?;
    let (live_label, saved_url) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        (st.live_labels.get(id).cloned(), st.last_urls.get(id).cloned())
    };

    live_label
        .and_then(|label| app.get_webview(&label))
        .and_then(|wv| wv.url().ok())
        .filter(|u| u.scheme() == "http" || u.scheme() == "https")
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

    let (is_active, label, was_low) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let active = st.active_id == id;
        match st.live_labels.get(id).cloned() {
            Some(label) => {
                let was_low = if active {
                    st.power_low.remove(&label)
                } else {
                    false
                };
                (active, Some(label), was_low)
            }
            None => (active, None, false),
        }
    };

    if let Some(label) = label {
        if let Some(wv) = app.get_webview(&label) {
            if was_low {
                if is_keep_alive_runtime(app, id) {
                    set_keep_alive_low_memory(&wv, false);
                } else {
                    resume_webview(&wv);
                }
            }
            perform_webview_navigation(&wv, NavAction::Reload);
            if is_active {
                let _ = wv.set_focus();
            }
            emit_rail_announcement(app, format!("Reloading {}", entry.name));
            return;
        }
    }

    activate_app(app, &entry.id, None, true);
    emit_rail_announcement(app, format!("Reloading {}", entry.name));
}

fn toggle_keep_alive_for_app(app: &AppHandle, id: &str) {
    let Some(entry) = find_config_app(app, id) else {
        return;
    };

    let shared = app.state::<SharedState>();

    let (now_keep_alive, is_active, minimized, existing_label, spawn_hidden) = {
        let mut st = lock_state(&shared);
        let enabled = if st.keep_alive_ids.contains(id) {
            st.keep_alive_ids.remove(id);
            false
        } else {
            st.keep_alive_ids.insert(id.to_string());
            true
        };

        let is_active = st.active_id == id;
        let minimized = st.minimized;
        let existing_label = st.live_labels.get(id).cloned();

        let mut spawn_hidden = None;
        if enabled {
            st.inactive_since.remove(id);
            if existing_label.is_none() && !minimized {
                if let Some(url) = st
                    .last_urls
                    .get(id)
                    .cloned()
                    .or_else(|| entry.url.parse::<Url>().ok())
                {
                    st.next_gen += 1;
                    let label = format!("{}-{}", entry.id, st.next_gen);
                    st.live_labels.insert(id.to_string(), label.clone());
                    st.power_low.insert(label.clone());
                    spawn_hidden = Some((label, url));
                }
            }
        } else if (!is_active || minimized) && existing_label.is_some() {
            st.inactive_since.insert(id.to_string(), Instant::now());
        }

        (enabled, is_active, minimized, existing_label, spawn_hidden)
    };

    shared.hibernate_cvar.notify_one();

    if let Some((label, url)) = spawn_hidden {
        let mut created = false;
        if let Some(window) = app.get_window("main") {
            if let Ok(phys) = window.inner_size() {
                if phys.width > 0 && phys.height > 0 {
                    let scale = window.scale_factor().unwrap_or(1.0);
                    let logical = phys.to_logical::<f64>(scale);
                    let cw = (logical.width - SIDEBAR_WIDTH).max(0.0);
                    if let Ok(wv) = window.add_child(
                        build_app_webview(app, entry.id.clone(), &label, url),
                        LogicalPosition::new(SIDEBAR_WIDTH, 0.0),
                        LogicalSize::new(cw, logical.height),
                    ) {
                        attach_app_hooks(app, entry.id.clone(), &wv);
                        let _ = wv.hide();
                        set_keep_alive_low_memory(&wv, true);
                        created = true;
                    }
                }
            }
        }
        if !created {
            let mut st = lock_state(&shared);
            if st.live_labels.get(id).map(|s| s.as_str()) == Some(label.as_str()) {
                st.live_labels.remove(id);
                st.power_low.remove(&label);
            }
        }
    } else if let Some(label) = existing_label {
        if !is_active || minimized {
            if let Some(wv) = app.get_webview(&label) {
                if now_keep_alive {
                    resume_webview(&wv);
                    let _ = wv.hide();
                    set_keep_alive_low_memory(&wv, true);
                } else {
                    set_keep_alive_low_memory(&wv, false);
                    save_webview_url(app, id, &label);
                    suspend_webview(&wv);
                }
            }
        }
    }

    emit_rail_state(app);
    let msg = if now_keep_alive {
        format!("Keep-alive enabled for {}", entry.name)
    } else {
        format!("Keep-alive disabled for {}", entry.name)
    };
    emit_rail_announcement(app, msg);
}

fn execute_shortcut(app: &AppHandle, action: ShortcutAction) {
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
    }
}

fn handle_context_menu_action(app: &AppHandle, action: ContextMenuAction, app_id: &str) {
    let Some(entry) = find_config_app(app, app_id) else {
        return;
    };

    match action {
        ContextMenuAction::Reload => reload_specific_app(app, app_id),
        ContextMenuAction::ResetHome => reset_app_to_home(app, app_id),
        ContextMenuAction::CopyUrl => {
            if let Some(url) = resolve_app_current_url(app, app_id) {
                if copy_text_to_clipboard(url.as_str()) {
                    emit_rail_announcement(app, format!("Copied URL for {}", entry.name));
                }
            }
        }
        ContextMenuAction::OpenBrowser => {
            if let Some(url) = resolve_app_current_url(app, app_id) {
                open_in_system_browser(&url);
                emit_rail_announcement(app, format!("Opened {} in browser", entry.name));
            }
        }
        ContextMenuAction::HibernateNow => {
            if hibernate_tab(app, app_id) {
                trim_process_working_set();
                emit_rail_announcement(app, format!("Put {} to sleep", entry.name));
            }
        }
        ContextMenuAction::ToggleKeepAlive => toggle_keep_alive_for_app(app, app_id),
    }
}

#[tauri::command]
fn show_app_context_menu(app: AppHandle, caller: Webview, id: String) {
    if caller.label() != "sidebar" {
        return;
    }
    let Some(entry) = find_config_app(&app, &id) else {
        return;
    };
    let Some(window) = app.get_window("main") else {
        return;
    };

    let (is_live, is_active, keep_alive) = {
        let shared = app.state::<SharedState>();
        let st = lock_state(&shared);
        (
            st.live_labels.contains_key(&entry.id),
            st.active_id == entry.id,
            st.keep_alive_ids.contains(&entry.id),
        )
    };

    let can_sleep = is_live && !is_active && !keep_alive;

    let Ok(reload_item) = MenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::Reload, &entry.id),
        "Reload",
    )
    .build(&app) else {
        return;
    };
    let Ok(home_item) = MenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::ResetHome, &entry.id),
        "Go to home page",
    )
    .build(&app) else {
        return;
    };
    let Ok(copy_item) = MenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::CopyUrl, &entry.id),
        "Copy URL",
    )
    .build(&app) else {
        return;
    };
    let Ok(open_item) = MenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::OpenBrowser, &entry.id),
        "Open in browser",
    )
    .build(&app) else {
        return;
    };
    let Ok(sleep_item) = MenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::HibernateNow, &entry.id),
        "Sleep tab now",
    )
    .enabled(can_sleep)
    .build(&app) else {
        return;
    };
    let Ok(keep_alive_item) = CheckMenuItemBuilder::with_id(
        format_context_menu_id(ContextMenuAction::ToggleKeepAlive, &entry.id),
        "Keep alive",
    )
    .checked(keep_alive)
    .build(&app) else {
        return;
    };

    if let Ok(menu) = MenuBuilder::new(&app)
        .item(&reload_item)
        .item(&home_item)
        .item(&copy_item)
        .item(&open_item)
        .separator()
        .item(&sleep_item)
        .item(&keep_alive_item)
        .build()
    {
        let _ = window.popup_menu(&menu);
    }
}

fn navigate_active_webview(app: &AppHandle, id: &str, action: NavAction) {
    if find_config_app(app, id).is_none() {
        return;
    }

    let (label, was_low, should_wake_hibernated) = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        if st.active_id != id {
            return;
        }
        match st.live_labels.get(id).cloned() {
            Some(label) => {
                let was_low = st.power_low.remove(&label);
                (Some(label), was_low, false)
            }
            None => (None, false, matches!(action, NavAction::Reload) && !st.minimized),
        }
    };

    if should_wake_hibernated {
        activate_app(app, id, None, false);
        return;
    }

    if let Some(label) = label {
        if let Some(wv) = app.get_webview(&label) {
            if was_low {
                if is_keep_alive_runtime(app, id) {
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

#[tauri::command]
async fn go_back(app: AppHandle, caller: Webview, id: String) {
    if caller.label() != "sidebar" {
        return;
    }
    navigate_active_webview(&app, &id, NavAction::Back);
}

#[tauri::command]
async fn go_forward(app: AppHandle, caller: Webview, id: String) {
    if caller.label() != "sidebar" {
        return;
    }
    navigate_active_webview(&app, &id, NavAction::Forward);
}

fn handle_window_resize(
    app: &AppHandle,
    window: &Window,
    physical_size: PhysicalSize<u32>,
    scale: f64,
) {
    if physical_size.width == 0 || physical_size.height == 0 {
        let (should_minimize, minimize_to_tray) = {
            let shared = app.state::<SharedState>();
            let mut st = lock_state(&shared);
            let hide = st.config.minimize_to_tray;
            if st.minimized {
                (false, hide)
            } else {
                st.minimized = true;
                (true, hide)
            }
        };
        if should_minimize {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                on_window_minimized(&handle, minimize_to_tray);
            });
        }
        return;
    }

    let logical = physical_size.to_logical::<f64>(scale);

    let was_minimized = {
        let shared = app.state::<SharedState>();
        let mut st = lock_state(&shared);
        let was_min = st.minimized;
        if was_min {
            st.minimized = false;
        }
        was_min
    };

    if was_minimized {
        let handle = app.clone();
        let h = logical.height;
        tauri::async_runtime::spawn(async move {
            on_window_restored(&handle, h);
        });
        return;
    }

    if let Some(bounds) = capture_window_bounds(window) {
        let shared = app.state::<SharedState>();
        lock_state(&shared).window_bounds = Some(bounds);
    }

    layout_visible_webviews(app, logical);
}

fn resolve_config_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let Some(_instance_guard) = acquire_single_instance() else {
        return;
    };

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_apps,
            get_active_app,
            get_rail_state,
            switch_app,
            reload_app,
            go_back,
            go_forward,
            show_app_context_menu
        ])
        .setup(|app| {
            let config_dir = resolve_config_dir(app.handle());
            let cfg = load_or_init_config(&config_dir);
            let session = load_session_state(&config_dir);

            let mut win_builder = WindowBuilder::new(app, "main").title("Arkesia");
            if let Some(bounds) = session.window.and_then(WindowBounds::sanitized) {
                win_builder = win_builder
                    .inner_size(bounds.width as f64, bounds.height as f64)
                    .position(bounds.x as f64, bounds.y as f64);
                if bounds.maximized {
                    win_builder = win_builder.maximized(true);
                }
            } else {
                win_builder = win_builder.inner_size(INITIAL_WIDTH, INITIAL_HEIGHT);
            }

            let window = win_builder.build()?;

            let scale = window.scale_factor().unwrap_or(1.0);
            let initial_logical = window
                .inner_size()
                .map(|s| s.to_logical::<f64>(scale))
                .unwrap_or_else(|_| LogicalSize::new(INITIAL_WIDTH, INITIAL_HEIGHT));
            let content_w = (initial_logical.width - SIDEBAR_WIDTH).max(0.0);

            let startup_plan = plan_startup_tabs(&cfg.apps, session.last_active_app_id.as_deref());
            let app_count = cfg.apps.len();
            let keep_alive_ids = keep_alive_ids_from_apps(&cfg.apps);
            let start_hibernation_thread =
                cfg.hibernate_after_secs > 0 || cfg.minimized_hibernate_after_secs > 0;
            let tray_apps = cfg.apps.clone();
            let tray_minimize = cfg.minimize_to_tray;
            let tray_close = cfg.close_to_tray;

            app.manage(SharedState {
                inner: Mutex::new(AppState {
                    config: cfg,
                    config_dir,
                    active_id: String::new(),
                    next_gen: 0,
                    minimized: false,
                    shutting_down: false,
                    quitting: false,
                    window_bounds: session.window,
                    live_labels: HashMap::new(),
                    inactive_since: HashMap::new(),
                    last_urls: HashMap::new(),
                    power_low: HashSet::new(),
                    keep_alive_ids,
                    loading_tabs: HashSet::new(),
                    nav_history: HashMap::new(),
                }),
                hibernate_cvar: Condvar::new(),
            });

            let mut live_labels = HashMap::new();
            let mut power_low = HashSet::new();
            let mut active_id = String::new();
            let mut next_gen = 0;

            for spec in startup_plan {
                next_gen += 1;
                let label = format!("{}-{}", spec.id, next_gen);
                let url: Url = spec.url.parse()?;
                let child = window.add_child(
                    build_app_webview(app.handle(), spec.id.clone(), &label, url),
                    LogicalPosition::new(SIDEBAR_WIDTH, 0.0),
                    LogicalSize::new(content_w, initial_logical.height),
                )?;
                attach_app_hooks(app.handle(), spec.id.clone(), &child);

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

            let sidebar = window.add_child(
                WebviewBuilder::new("sidebar", WebviewUrl::App("index.html".into()))
                    .additional_browser_args(BROWSER_ARGS)
                    .disable_drag_drop_handler()
                    .zoom_hotkeys_enabled(false),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(SIDEBAR_WIDTH, initial_logical.height),
            )?;
            attach_shortcut_hook(app.handle(), &sidebar, app_count, execute_shortcut);

            let _ = setup_tray(
                app.handle(),
                &tray_apps,
                tray_minimize,
                tray_close,
                handle_tray_action,
            );

            let menu_app_handle = app.handle().clone();
            window.on_menu_event(move |_win, event| {
                let parsed = {
                    let shared = menu_app_handle.state::<SharedState>();
                    let st = lock_state(&shared);
                    parse_context_menu_id(&st.config.apps, event.id().as_ref())
                };
                if let Some((action, app_id)) = parsed {
                    let handle = menu_app_handle.clone();
                    tauri::async_runtime::spawn(async move {
                        handle_context_menu_action(&handle, action, &app_id);
                    });
                }
            });

            if start_hibernation_thread {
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
                                if hibernate_tab(&bg_app, &id) {
                                    closed_any = true;
                                }
                            }
                            if closed_any {
                                trim_process_working_set();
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
                WindowEvent::Moved(_) => {
                    if let Some(bounds) = capture_window_bounds(&win_handle) {
                        let shared = app_handle.state::<SharedState>();
                        lock_state(&shared).window_bounds = Some(bounds);
                    }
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
                    let (quitting, close_to_tray) = {
                        let shared = app_handle.state::<SharedState>();
                        let st = lock_state(&shared);
                        (st.quitting, st.config.close_to_tray)
                    };
                    if !quitting && close_to_tray {
                        api.prevent_close();
                        let handle = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            hide_main_window_to_tray(&handle);
                        });
                    } else {
                        if let Some(bounds) = capture_window_bounds(&win_handle) {
                            let shared = app_handle.state::<SharedState>();
                            lock_state(&shared).window_bounds = Some(bounds);
                        }
                        persist_session_state(&app_handle);
                    }
                }
                WindowEvent::Destroyed => {
                    let shared = app_handle.state::<SharedState>();
                    let mut st = lock_state(&shared);
                    st.shutting_down = true;
                    shared.hibernate_cvar.notify_all();
                }
                _ => {}
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
