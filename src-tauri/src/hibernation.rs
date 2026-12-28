use crate::{
    config::{AppConfig, AppConfigEntry, Language, WindowBounds, ZoomStep, DEFAULT_ZOOM},
    site_tabs::{site_of, SiteTabs},
    AppBranding, ChromeRecovery,
};
#[cfg(any(windows, test))]
use crate::config::{
    is_persistent_read_files_eligible_url, same_read_path, sanitize_read_file,
    MAX_PERSISTENT_READ_FILES,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tauri::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupTabSpec {
    pub id: String,
    pub url: String,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TabPowerStatus {
    Active,
    Awake,
    Suspended,
    Hibernated,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TabStateInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub keep_alive: bool,
    pub status: TabPowerStatus,
    pub loading: bool,
    /// Open sub-tabs, asleep ones included.
    pub tab_count: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RailState {
    /// Home is showing; `active_id` is empty then.
    pub home: bool,
    pub active_id: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub tabs: Vec<TabStateInfo>,
    pub power: TabPowerSummary,
    pub accent_color: String,
    pub language: Language,
    /// Zoom of the active app, in percent.
    pub zoom_percent: u32,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct TabPowerSummary {
    pub awake: usize,
    pub sleeping: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    SwitchIndex(usize),
    CycleTab { forward: bool },
    GoBack,
    GoForward,
    Reload,
    ResetHome,
    NewTab,
    CloseTab,
    FocusUrlBar,
    ToggleAlwaysOnTop,
    Zoom(ZoomStep),
}

impl ShortcutAction {
    /// Holding the keys must not open or close one tab after another.
    pub fn ignores_key_repeat(self) -> bool {
        matches!(self, Self::NewTab | Self::CloseTab)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContextMenuAction {
    Reload,
    ResetHome,
    CopyUrl,
    OpenBrowser,
    HibernateNow,
    ToggleKeepAlive,
    MoveUp,
    MoveDown,
    EditApp,
    RemoveApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeAction {
    Ignore,
    Minimize,
    Restore,
    Layout,
}

pub enum PostRestoreAction {
    SwitchApp(String),
    CheckForUpdates,
}

pub fn classify_window_resize(
    is_visible: bool,
    physical_w: u32,
    physical_h: u32,
    is_minimized: bool,
) -> ResizeAction {
    if !is_visible {
        return ResizeAction::Ignore;
    }
    if physical_w == 0 || physical_h == 0 {
        if is_minimized {
            ResizeAction::Ignore
        } else {
            ResizeAction::Minimize
        }
    } else if is_minimized {
        ResizeAction::Restore
    } else {
        ResizeAction::Layout
    }
}

#[derive(PartialEq, Eq)]
pub enum EditorView {
    App(Option<String>),
    Settings(Option<bool>),
}

#[derive(Default)]
pub struct OverlayBackdrop {
    pub generation: u64,
    jpeg: Option<Vec<u8>>,
}

impl OverlayBackdrop {
    fn invalidate(&mut self) {
        self.generation += 1;
        self.jpeg = None;
    }
}

pub struct PendingAppSave {
    pub editor_generation: u64,
    pub reply_received: bool,
    pub id: String,
    pub name: String,
    pub is_new: bool,
    pub keep_alive: bool,
    pub navigate_to: Option<Url>,
    pub retire: Option<(String, bool)>,
}

#[derive(Default)]
pub struct EditorCloseRecovery {
    pub controller_generation: u64,
    closing: bool,
    retry_scheduled: bool,
}

pub struct AppState {
    pub branding: AppBranding,
    pub config: AppConfig,
    pub config_dir: PathBuf,
    pub editor_view: Option<EditorView>,
    pub editor_generation: u64,
    pub editor_picked_read_files: Vec<String>,
    /// Editor generation whose shortcut field is capturing keys, so closing Settings ends it.
    pub hotkey_recording: Option<u64>,
    pub pending_app_save: Option<PendingAppSave>,
    pub editor_close: EditorCloseRecovery,
    pub overlay_backdrop: OverlayBackdrop,
    pub editor_revealed: bool,
    /// Empty while Home is showing.
    pub active_id: String,
    pub home: bool,
    /// Site that Home replaced, restored at the next start.
    pub site_before_home: String,
    /// Theme of the sidebar and titlebar.
    pub light_theme: bool,
    pub next_gen: u64,
    pub minimized: bool,
    pub shutting_down: bool,
    pub quitting: bool,
    pub window_bounds: Option<WindowBounds>,
    pub chrome_recovery: HashMap<&'static str, ChromeRecovery>,
    pub pending_restore_actions: Vec<PostRestoreAction>,
    // site id -> its sub-tabs; missing while the site only has its primary tab
    pub site_tabs: HashMap<String, SiteTabs>,
    // The maps below use tab ids, see `site_tabs.rs`. A primary tab's id is its site id.
    // tab id -> WebView label (only present while awake)
    pub live_labels: HashMap<String, String>,
    // tab id -> when the tab became eligible for hibernation
    pub inactive_since: HashMap<String, Instant>,
    // tab id -> last visited URL, reopened when the tab wakes up
    pub last_urls: HashMap<String, Url>,
    // WebView labels currently in low-power state (suspended for regular/sidebar, LOW memory for keep_alive)
    pub power_low: HashSet<String>,
    // Runtime keep-alive site ids (seeded from config.apps, toggleable via context menu)
    pub keep_alive_ids: HashSet<String>,
    // tab ids currently loading a page
    pub loading_tabs: HashSet<String>,
    // tab id -> (can_go_back, can_go_forward) reported by WebView2
    pub nav_history: HashMap<String, (bool, bool)>,
    // tab id -> recent crash recoveries, oldest first
    pub tab_recoveries: HashMap<String, Vec<Instant>>,
}

pub const MAX_TAB_RECOVERIES: usize = 3;
pub const TAB_RECOVERY_WINDOW: Duration = Duration::from_secs(5 * 60);

/// Where a tab belongs once its webview exists. Creating one takes long enough for the user to switch away.
#[derive(Debug, PartialEq, Eq)]
pub enum SpawnedTab {
    Active,
    /// Must be powered down: a new webview starts visible, above the active tab.
    Background,
    /// Closed or replaced while it was being created, so nothing else will ever close it.
    Retired,
}

impl AppState {
    /// Call right after creating the webview `label` for `id`.
    pub fn settle_spawned_tab(&mut self, id: &str, label: &str) -> SpawnedTab {
        if self.live_labels.get(id).map(String::as_str) != Some(label) {
            self.power_low.remove(label);
            return SpawnedTab::Retired;
        }
        // A switch during creation may already have marked this label, when there was no webview to power down.
        if !self.minimized && self.is_active_tab(id) {
            self.power_low.remove(label);
            SpawnedTab::Active
        } else {
            self.power_low.insert(label.to_owned());
            SpawnedTab::Background
        }
    }

    /// Records one crash recovery, or returns false when the page keeps crashing and should stay closed.
    pub fn allow_tab_recovery(&mut self, id: &str, now: Instant) -> bool {
        let recent = self.tab_recoveries.entry(id.to_owned()).or_default();
        recent.retain(|at| now.saturating_duration_since(*at) < TAB_RECOVERY_WINDOW);
        if recent.len() >= MAX_TAB_RECOVERIES {
            return false;
        }
        recent.push(now);
        true
    }

    #[cfg(any(windows, test))]
    pub fn can_link_read_files(&self, generation: u64) -> bool {
        let Some(EditorView::App(Some(id))) = &self.editor_view else {
            return false;
        };
        !self.minimized
            && !self.shutting_down
            && !self.quitting
            && self.pending_app_save.is_none()
            && generation == self.editor_generation
            && self.config.apps.iter().any(|entry| {
                &entry.id == id
                    && Url::parse(&entry.url)
                        .is_ok_and(|url| is_persistent_read_files_eligible_url(&url))
            })
    }

    #[cfg(any(windows, test))]
    pub fn is_recording_hotkey(&self) -> bool {
        !self.minimized
            && matches!(self.editor_view, Some(EditorView::Settings(_)))
            && self.hotkey_recording == Some(self.editor_generation)
    }

    // Callers validate disk metadata before taking SharedState; only native selections enter here.
    #[cfg(any(windows, test))]
    pub fn register_editor_read_files(
        &mut self,
        generation: u64,
        files: Vec<String>,
    ) -> Vec<String> {
        if !self.can_link_read_files(generation) {
            return Vec::new();
        }
        let mut accepted = Vec::new();
        for file in files {
            if sanitize_read_file(&file).as_deref() != Some(file.as_str())
                || accepted
                    .iter()
                    .any(|old: &String| same_read_path(old, &file))
            {
                continue;
            }
            if !self
                .editor_picked_read_files
                .iter()
                .any(|old| same_read_path(old, &file))
            {
                if self.editor_picked_read_files.len() >= MAX_PERSISTENT_READ_FILES {
                    continue;
                }
                self.editor_picked_read_files.push(file.clone());
            }
            accepted.push(file);
        }
        accepted
    }

    pub fn acknowledge_app_save(&mut self, generation: u64) {
        if let Some(pending) = self
            .pending_app_save
            .as_mut()
            .filter(|p| p.editor_generation == generation)
        {
            pending.reply_received = true;
        }
    }

    pub fn can_open_editor_overlay(&self) -> bool {
        !self.minimized && !self.editor_close.closing && self.pending_app_save.is_none()
    }

    pub fn begin_editor_close(&mut self) -> Option<u64> {
        self.editor_close.closing = true;
        let generation = self.invalidate_editor_overlay();
        self.editor_view = None;
        self.editor_picked_read_files.clear();
        generation
    }

    pub fn is_current_editor_controller(&self, generation: u64) -> bool {
        self.editor_close.controller_generation == generation
    }

    pub fn schedule_editor_close_retry(&mut self) -> Option<u64> {
        if !self.editor_close.closing || self.editor_close.retry_scheduled || self.shutting_down {
            return None;
        }
        self.editor_close.retry_scheduled = true;
        Some(self.editor_close.controller_generation)
    }

    pub fn claim_editor_close_retry(&mut self, generation: u64) -> bool {
        if !self.is_current_editor_controller(generation)
            || !self.editor_close.closing
            || !self.editor_close.retry_scheduled
            || self.shutting_down
        {
            return false;
        }
        self.editor_close.retry_scheduled = false;
        true
    }

    pub fn take_save_after_editor_closed(&mut self, editor_closed: bool) -> Option<PendingAppSave> {
        if !editor_closed || self.editor_view.is_some() {
            return None;
        }
        self.editor_close.closing = false;
        self.editor_close.retry_scheduled = false;
        // A closed renderer cannot acknowledge; the committed save must still retire live grants.
        self.pending_app_save.take()
    }

    pub fn invalidate_editor_overlay(&mut self) -> Option<u64> {
        let previous = self
            .editor_view
            .as_ref()
            .map(|_| self.overlay_backdrop.generation);
        self.overlay_backdrop.invalidate();
        self.editor_revealed = false;
        previous
    }

    pub fn mark_window_minimized(&mut self) -> Option<u64> {
        self.minimized = true;
        self.invalidate_editor_overlay()
    }

    pub fn overlay_is_current(&self, overlay_generation: u64) -> bool {
        self.editor_view.is_some()
            && !self.minimized
            && self.overlay_backdrop.generation == overlay_generation
    }

    pub fn claim_editor_reveal(&mut self, overlay_generation: u64, editor_generation: u64) -> bool {
        if !self.overlay_is_current(overlay_generation)
            || self.shutting_down
            || self.editor_generation != editor_generation
            || self.editor_revealed
        {
            return false;
        }
        self.editor_revealed = true;
        true
    }

    pub fn store_overlay_backdrop(&mut self, overlay_generation: u64, jpeg: Vec<u8>) -> bool {
        if !self.overlay_is_current(overlay_generation) {
            return false;
        }
        self.overlay_backdrop.jpeg = Some(jpeg);
        true
    }

    pub fn take_overlay_backdrop(&mut self, overlay_generation: u64) -> Option<Vec<u8>> {
        if !self.overlay_is_current(overlay_generation) {
            return None;
        }
        self.overlay_backdrop.jpeg.take()
    }
}

pub struct SharedState {
    pub inner: Mutex<AppState>,
    pub hibernate_cvar: Condvar,
    pub icon_io: Mutex<()>,
}

pub fn lock_state(shared: &SharedState) -> MutexGuard<'_, AppState> {
    shared.inner.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn keep_alive_ids_from_apps(apps: &[AppConfigEntry]) -> HashSet<String> {
    apps.iter()
        .filter(|a| a.keep_alive)
        .map(|a| a.id.clone())
        .collect()
}

/// Keep alive covers only the first tab of a site.
pub fn is_keep_alive_state(st: &AppState, id: &str) -> bool {
    let site = site_of(id);
    st.keep_alive_ids.contains(site) && st.first_tab_of(site) == id
}

pub fn can_hibernate_tab(st: &AppState, id: &str, allow_minimized_active: bool) -> bool {
    !is_keep_alive_state(st, id)
        && (!st.is_active_tab(id) || (allow_minimized_active && st.minimized))
        && st.live_labels.contains_key(id)
}

pub fn sleep_all_inactive_ids(st: &AppState) -> Vec<String> {
    st.live_labels
        .keys()
        .filter(|id| can_hibernate_tab(st, id, false))
        .cloned()
        .collect()
}

pub fn set_keep_alive_state(
    st: &mut AppState,
    id: &str,
    enabled: Option<bool>,
    now: Instant,
) -> Option<AppConfigEntry> {
    let entry = st.config.apps.iter_mut().find(|entry| entry.id == id)?;
    let enabled = enabled.unwrap_or(!entry.keep_alive);
    entry.keep_alive = enabled;
    if enabled {
        st.keep_alive_ids.insert(id.to_owned());
    } else {
        st.keep_alive_ids.remove(id);
    }

    let entry = entry.clone();
    let tab = st.first_tab_of(id).to_owned();
    if !enabled && (st.minimized || !st.is_active_tab(&tab)) && st.live_labels.contains_key(&tab) {
        st.inactive_since.entry(tab).or_insert(now);
    } else {
        st.inactive_since.remove(&tab);
    }

    Some(entry)
}

pub fn mark_minimized_active_tab(st: &mut AppState, now: Instant) {
    let id = st.active_tab().to_owned();
    if !is_keep_alive_state(st, &id) && st.live_labels.contains_key(&id) {
        st.inactive_since.entry(id).or_insert(now);
    }
}

pub fn is_suspended_background_tab(st: &AppState, id: &str, label: &str) -> bool {
    (st.minimized || !st.is_active_tab(id))
        && !is_keep_alive_state(st, id)
        && st.power_low.contains(label)
}

pub fn take_post_restore_actions(st: &mut AppState, chrome_ready: bool) -> Vec<PostRestoreAction> {
    let asleep = ["sidebar", crate::TITLEBAR_LABEL]
        .iter()
        .any(|label| st.power_low.contains(*label));
    if chrome_ready && !st.minimized && !asleep {
        std::mem::take(&mut st.pending_restore_actions)
    } else {
        Vec::new()
    }
}

pub fn plan_startup_tabs(
    apps: &[AppConfigEntry],
    preferred_active_id: Option<&str>,
) -> Vec<StartupTabSpec> {
    let mut plan = Vec::new();
    let Some(initial) = preferred_active_id
        .and_then(|wanted| apps.iter().find(|a| a.id == wanted))
        .or_else(|| apps.first())
    else {
        return plan;
    };

    plan.push(StartupTabSpec {
        id: initial.id.clone(),
        url: initial.url.clone(),
        visible: true,
    });

    for app in apps {
        if app.id != initial.id && app.keep_alive {
            plan.push(StartupTabSpec {
                id: app.id.clone(),
                url: app.url.clone(),
                visible: false,
            });
        }
    }
    plan
}

pub fn build_rail_state(st: &AppState) -> RailState {
    let (can_go_back, can_go_forward) = st
        .nav_history
        .get(st.active_tab())
        .copied()
        .unwrap_or((false, false));

    let tabs: Vec<_> = st
        .config
        .apps
        .iter()
        .map(|app| {
            let keep_alive = st.keep_alive_ids.contains(&app.id);
            let tab_ids = st.tab_ids(&app.id);
            let live: Vec<_> = tab_ids
                .iter()
                .filter_map(|id| st.live_labels.get(id).map(|label| (id, label)))
                .collect();
            // The most awake tab speaks for the whole site.
            let status = if !st.minimized && live.iter().any(|(id, _)| st.is_active_tab(id)) {
                TabPowerStatus::Active
            } else if live
                .iter()
                .any(|(id, label)| is_keep_alive_state(st, id) || !st.power_low.contains(*label))
            {
                TabPowerStatus::Awake
            } else if !live.is_empty() {
                TabPowerStatus::Suspended
            } else {
                TabPowerStatus::Hibernated
            };

            TabStateInfo {
                id: app.id.clone(),
                name: app.name.clone(),
                icon: app.icon.clone(),
                keep_alive,
                status,
                loading: tab_ids.iter().any(|id| st.loading_tabs.contains(id)),
                tab_count: tab_ids.len(),
            }
        })
        .collect();

    let awake = tabs
        .iter()
        .filter(|tab| matches!(tab.status, TabPowerStatus::Active | TabPowerStatus::Awake))
        .count();
    let power = TabPowerSummary {
        awake,
        sleeping: tabs.len() - awake,
    };

    RailState {
        home: st.home,
        active_id: st.active_id.clone(),
        can_go_back,
        can_go_forward,
        tabs,
        power,
        accent_color: st.config.accent_color().to_owned(),
        language: st.config.language,
        zoom_percent: (st
            .config
            .apps
            .iter()
            .find(|app| app.id == st.active_id)
            .and_then(|app| app.zoom_factor)
            .unwrap_or(DEFAULT_ZOOM)
            * 100.0)
            .round() as u32,
    }
}

pub fn hibernate_timeout_for(st: &AppState) -> Duration {
    Duration::from_secs(if st.minimized {
        st.config.minimized_hibernate_after_secs
    } else {
        st.config.hibernate_after_secs
    })
}

pub fn is_hibernation_due(st: &AppState, id: &str, now: Instant) -> bool {
    !is_keep_alive_state(st, id)
        && (st.minimized || !st.is_active_tab(id))
        && st
            .inactive_since
            .get(id)
            .is_some_and(|since| now.saturating_duration_since(*since) >= hibernate_timeout_for(st))
}

pub fn collect_due_hibernations(st: &AppState, now: Instant) -> Vec<String> {
    st.inactive_since
        .keys()
        .filter(|id| is_hibernation_due(st, id, now))
        .cloned()
        .collect()
}

pub fn next_hibernate_wait(st: &AppState, now: Instant) -> Option<Duration> {
    let timeout = hibernate_timeout_for(st);
    st.inactive_since
        .iter()
        .filter(|(id, _)| !is_keep_alive_state(st, id) && (st.minimized || !st.is_active_tab(id)))
        .map(|(_, since)| timeout.saturating_sub(now.saturating_duration_since(*since)))
        .min()
}

pub fn resolve_shortcut(
    app_count: usize,
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<ShortcutAction> {
    match vk {
        0x31..=0x39 if ctrl && !alt && !shift => {
            let idx = (vk - 0x31) as usize;
            (idx < app_count).then_some(ShortcutAction::SwitchIndex(idx))
        }
        0x09 if ctrl && !alt => Some(ShortcutAction::CycleTab { forward: !shift }),
        0x25 if alt && !ctrl && !shift => Some(ShortcutAction::GoBack),
        0x27 if alt && !ctrl && !shift => Some(ShortcutAction::GoForward),
        0x24 if alt && !ctrl && !shift => Some(ShortcutAction::ResetHome),
        0x74 if !alt => Some(ShortcutAction::Reload),
        0x52 if ctrl && !alt => Some(ShortcutAction::Reload),
        0x54 if ctrl && !alt && !shift => Some(ShortcutAction::NewTab),
        0x57 if ctrl && !alt && !shift => Some(ShortcutAction::CloseTab),
        0x4C if ctrl && !alt && !shift => Some(ShortcutAction::FocusUrlBar),
        _ => None,
    }
}

pub fn next_tab_id(apps: &[AppConfigEntry], active_id: &str, forward: bool) -> Option<String> {
    if apps.is_empty() {
        return None;
    }
    let Some(idx) = apps.iter().position(|a| a.id == active_id) else {
        return apps.first().map(|a| a.id.clone());
    };
    let next = if forward {
        (idx + 1) % apps.len()
    } else {
        (idx + apps.len() - 1) % apps.len()
    };
    Some(apps[next].id.clone())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{default_config, DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS};
    use std::{sync::Arc, thread};

    pub(crate) fn make_test_state(active_id: &str) -> AppState {
        let config = default_config();
        let keep_alive_ids = keep_alive_ids_from_apps(&config.apps);
        AppState {
            branding: crate::ARKESIA_BRANDING,
            config,
            config_dir: PathBuf::new(),
            editor_view: None,
            editor_generation: 0,
            editor_picked_read_files: Vec::new(),
            hotkey_recording: None,
            pending_app_save: None,
            editor_close: EditorCloseRecovery::default(),
            overlay_backdrop: OverlayBackdrop::default(),
            editor_revealed: false,
            active_id: active_id.to_string(),
            home: false,
            site_before_home: String::new(),
            light_theme: false,
            next_gen: 3,
            minimized: false,
            shutting_down: false,
            quitting: false,
            window_bounds: None,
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
        }
    }

    #[test]
    fn a_tab_created_after_the_user_switched_away_goes_to_the_background() {
        let mut st = make_test_state("loa-sim");
        st.live_labels.insert("loa-sim".into(), "loa-sim-4".into());
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Active);

        // The switch marks the label as powered down before its webview exists.
        st.active_id = "loseii".into();
        st.live_labels.insert("loseii".into(), "loseii-5".into());
        st.power_low.insert("loa-sim-4".into());
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Background);
        assert!(st.power_low.contains("loa-sim-4"));
        assert_eq!(st.settle_spawned_tab("loseii", "loseii-5"), SpawnedTab::Active);

        // Switching back before it settles shows it again.
        st.active_id = "loa-sim".into();
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Active);
        assert!(!st.power_low.contains("loa-sim-4"));

        st.minimized = true;
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Background);
    }

    #[test]
    fn a_tab_removed_or_replaced_during_creation_is_retired() {
        let mut st = make_test_state("loa-sim");
        st.power_low.insert("loa-sim-4".into());
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Retired);
        assert!(st.power_low.is_empty());
        st.live_labels.insert("loa-sim".into(), "loa-sim-5".into());
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-4"), SpawnedTab::Retired);
        assert_eq!(st.settle_spawned_tab("loa-sim", "loa-sim-5"), SpawnedTab::Active);
    }

    #[test]
    fn tab_recovery_is_capped_per_app_within_a_rolling_window() {
        let mut st = make_test_state("loa-sim");
        let start = Instant::now();
        for second in 0..MAX_TAB_RECOVERIES as u64 {
            assert!(st.allow_tab_recovery("loa-sim", start + Duration::from_secs(second)));
        }
        assert!(!st.allow_tab_recovery("loa-sim", start + Duration::from_secs(10)));
        assert!(st.allow_tab_recovery("loseii", start + Duration::from_secs(10)));
        // Only the oldest recovery has left the window.
        assert!(st.allow_tab_recovery("loa-sim", start + TAB_RECOVERY_WINDOW));
        assert!(!st.allow_tab_recovery("loa-sim", start + TAB_RECOVERY_WINDOW));
    }

    #[test]
    fn rail_state_reports_the_active_app_zoom_in_percent() {
        let mut st = make_test_state("neria");
        assert_eq!(build_rail_state(&st).zoom_percent, 100);
        st.config.apps[0].zoom_factor = Some(1.1);
        assert_eq!(build_rail_state(&st).zoom_percent, 110);
        st.active_id = "loa-sim".into();
        assert_eq!(build_rail_state(&st).zoom_percent, 100);
    }

    fn queued_save(generation: u64) -> PendingAppSave {
        PendingAppSave {
            editor_generation: generation,
            reply_received: false,
            id: "neria".into(),
            name: "Neria".into(),
            is_new: false,
            keep_alive: false,
            navigate_to: None,
            retire: Some(("https://neria.lol".into(), true)),
        }
    }

    #[test]
    fn normal_reply_then_actual_editor_close_completes_once() {
        let mut state = make_test_state("neria");
        state.editor_view = Some(EditorView::App(Some("neria".into())));
        state.editor_generation = 7;
        state.pending_app_save = Some(queued_save(7));
        assert!(state.take_save_after_editor_closed(true).is_none());
        state.acknowledge_app_save(6);
        assert!(!state.pending_app_save.as_ref().unwrap().reply_received);
        state.acknowledge_app_save(7);
        assert!(state.take_save_after_editor_closed(true).is_none());
        state.editor_view = None;
        assert!(state.take_save_after_editor_closed(false).is_none());
        assert!(state.pending_app_save.is_some());
        let pending = state.take_save_after_editor_closed(true).unwrap();
        assert_eq!(pending.id, "neria");
        assert_eq!(pending.retire, Some(("https://neria.lol".into(), true)));
        assert!(state.take_save_after_editor_closed(true).is_none());
    }

    #[test]
    fn early_actual_editor_close_drains_unacknowledged_save_exactly_once() {
        let mut state = make_test_state("neria");
        state.editor_view = Some(EditorView::App(Some("neria".into())));
        state.pending_app_save = Some(queued_save(9));
        state.begin_editor_close();
        assert!(state.take_save_after_editor_closed(false).is_none());
        let save = state.take_save_after_editor_closed(true).unwrap();
        assert!(!save.reply_received);
        assert_eq!(save.retire, Some(("https://neria.lol".into(), true)));
        state.acknowledge_app_save(9);
        assert!(state.take_save_after_editor_closed(true).is_none());
        assert!(state.can_open_editor_overlay());
    }

    #[test]
    fn close_error_retries_without_draining_beneath_a_live_controller() {
        let mut state = make_test_state("neria");
        state.editor_view = Some(EditorView::App(Some("neria".into())));
        state.pending_app_save = Some(queued_save(0));
        state.begin_editor_close();
        assert!(state.editor_view.is_none());
        assert!(state.take_save_after_editor_closed(false).is_none());
        assert!(!state.can_open_editor_overlay());
        let retry = state.schedule_editor_close_retry().unwrap();
        assert!(state.schedule_editor_close_retry().is_none());
        assert!(state.claim_editor_close_retry(retry));
        assert!(!state.claim_editor_close_retry(retry));
        // A second failed native close reschedules; only actual success releases the save.
        assert!(state.take_save_after_editor_closed(false).is_none());
        let retry = state.schedule_editor_close_retry().unwrap();
        assert!(state.claim_editor_close_retry(retry));
        let save = state.take_save_after_editor_closed(true).unwrap();
        assert!(save.retire.unwrap().1);
        assert!(state.can_open_editor_overlay());
        assert!(state.take_save_after_editor_closed(true).is_none());
    }

    #[test]
    fn process_failure_cleanup_and_stale_retries_do_not_poison_reopened_overlays() {
        let mut state = make_test_state("neria");
        state.editor_close.controller_generation = 3;
        state.editor_view = Some(EditorView::Settings(None));
        state.pending_app_save = Some(queued_save(0));
        assert!(state.is_current_editor_controller(3));
        state.begin_editor_close();
        assert!(!state.editor_revealed);
        let stale_retry = state.schedule_editor_close_retry().unwrap();
        assert!(state.take_save_after_editor_closed(true).is_some());
        assert!(state.can_open_editor_overlay());
        state.editor_close.controller_generation += 1;
        state.editor_view = Some(EditorView::App(None));
        assert!(!state.is_current_editor_controller(3));
        assert!(!state.claim_editor_close_retry(stale_retry));
        assert!(state.editor_view.is_some());
        assert!(state.pending_app_save.is_none());
    }

    #[test]
    fn failed_editor_cleanup_without_a_save_releases_all_overlay_kinds() {
        let mut state = make_test_state("neria");
        for view in [
            EditorView::App(None),
            EditorView::App(Some("neria".into())),
            EditorView::Settings(None),
        ] {
            state.editor_view = Some(view);
            state.begin_editor_close();
            let retry = state.schedule_editor_close_retry().unwrap();
            assert!(state.claim_editor_close_retry(retry));
            assert!(!state.can_open_editor_overlay());
            assert!(state.take_save_after_editor_closed(true).is_none());
            assert!(state.can_open_editor_overlay());
            assert!(state.schedule_editor_close_retry().is_none());
        }
    }

    #[test]
    fn minimize_and_tab_switch_closures_still_retire_the_committed_save_once() {
        for minimized in [true, false] {
            let mut state = make_test_state("neria");
            state.editor_view = Some(EditorView::App(Some("neria".into())));
            state.pending_app_save = Some(queued_save(0));
            state.minimized = minimized;
            if !minimized {
                state.active_id = "maxroll".into();
            }
            state.begin_editor_close();
            assert!(
                state
                    .take_save_after_editor_closed(true)
                    .unwrap()
                    .retire
                    .unwrap()
                    .1
            );
            assert!(state.pending_app_save.is_none());
            assert!(state.take_save_after_editor_closed(true).is_none());
            state.minimized = false;
            assert!(state.can_open_editor_overlay());
        }
    }

    #[test]
    fn qa_editor_close_retry_stops_on_shutdown() {
        let mut state = make_test_state("neria");
        state.editor_view = Some(EditorView::App(Some("neria".into())));
        state.pending_app_save = Some(queued_save(0));
        state.begin_editor_close();
        let generation = state.schedule_editor_close_retry().unwrap();
        state.shutting_down = true;
        assert!(!state.claim_editor_close_retry(generation));
        assert!(state.schedule_editor_close_retry().is_none());
    }

    #[test]
    fn hotkey_recording_ends_with_its_settings_view() {
        let mut state = make_test_state("neria");
        state.editor_generation = 4;
        state.hotkey_recording = Some(4);
        assert!(!state.is_recording_hotkey());
        state.editor_view = Some(EditorView::Settings(None));
        assert!(state.is_recording_hotkey());
        state.minimized = true;
        assert!(!state.is_recording_hotkey());
        state.minimized = false;
        state.editor_generation = 5;
        assert!(!state.is_recording_hotkey());
    }

    #[test]
    fn native_selections_require_eligible_editor_generation_and_cap_registration() {
        let mut state = make_test_state("neria");
        let file = r"C:\data\encounters.db".to_owned();
        for view in [
            None,
            Some(EditorView::App(None)),
            Some(EditorView::Settings(None)),
            Some(EditorView::App(Some("maxroll".into()))),
        ] {
            state.editor_view = view;
            assert!(state
                .register_editor_read_files(0, vec![file.clone()])
                .is_empty());
            assert!(state.editor_picked_read_files.is_empty());
        }
        state.editor_view = Some(EditorView::App(Some("neria".into())));
        for url in [
            "https://maxroll.gg",
            "https://evil.neria.lol",
            "http://neria.lol",
            "https://neria.lol:444",
        ] {
            state
                .config
                .apps
                .iter_mut()
                .find(|entry| entry.id == "neria")
                .unwrap()
                .url = url.into();
            assert!(
                state
                    .register_editor_read_files(0, vec![file.clone()])
                    .is_empty(),
                "{url}"
            );
        }
        state
            .config
            .apps
            .iter_mut()
            .find(|entry| entry.id == "neria")
            .unwrap()
            .url = "https://neria.lol".into();
        assert!(state
            .register_editor_read_files(1, vec![file.clone()])
            .is_empty());
        state.minimized = true;
        assert!(state
            .register_editor_read_files(0, vec![file.clone()])
            .is_empty());
        state.minimized = false;
        state.pending_app_save = Some(queued_save(0));
        assert!(state
            .register_editor_read_files(0, vec![file.clone()])
            .is_empty());
        state.pending_app_save = None;
        assert_eq!(
            state.register_editor_read_files(
                0,
                vec![file.clone(), file.to_uppercase(), "relative.db".into()]
            ),
            vec![file.clone()]
        );
        let extra = (0..12).map(|i| format!(r"C:\data\{i}.db")).collect();
        assert_eq!(state.register_editor_read_files(0, extra).len(), 7);
        assert_eq!(state.editor_picked_read_files.len(), 8);
        assert_eq!(
            state
                .register_editor_read_files(0, vec![file.to_uppercase()])
                .len(),
            1
        );
        assert_eq!(state.editor_picked_read_files.len(), 8);
    }

    #[test]
    fn backdrop_rejects_a_closed_generation_after_reopen() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::App(None));
        let first = state.overlay_backdrop.generation;
        assert!(state.store_overlay_backdrop(first, vec![1]));
        assert_eq!(state.invalidate_editor_overlay(), Some(first));
        state.editor_view = None;
        assert!(state.overlay_backdrop.jpeg.is_none());
        assert!(!state.store_overlay_backdrop(first, vec![2]));

        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::Settings(None));
        let second = state.overlay_backdrop.generation;
        assert!(second > first);
        assert!(state.store_overlay_backdrop(second, vec![3]));
        assert_eq!(state.take_overlay_backdrop(first), None);
        assert!(!state.store_overlay_backdrop(first, vec![4]));
        assert_eq!(state.take_overlay_backdrop(second), Some(vec![3]));
    }

    #[test]
    fn backdrop_survives_an_overlay_mode_change_and_is_fetched_once() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::App(None));
        let generation = state.overlay_backdrop.generation;
        assert!(state.store_overlay_backdrop(generation, vec![1]));
        state.editor_view = Some(EditorView::Settings(None));
        state.editor_generation += 1;
        assert_eq!(state.take_overlay_backdrop(generation), Some(vec![1]));
        assert_eq!(state.take_overlay_backdrop(generation), None);
        assert!(state.overlay_backdrop.jpeg.is_none());
    }

    #[test]
    fn minimizing_clears_the_slot_and_invalidates_in_flight_backdrops() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::Settings(None));
        let generation = state.overlay_backdrop.generation;
        assert!(state.store_overlay_backdrop(generation, vec![1]));
        assert_eq!(state.mark_window_minimized(), Some(generation));
        assert!(state.overlay_backdrop.jpeg.is_none());
        assert_eq!(state.take_overlay_backdrop(generation), None);
        assert!(!state.store_overlay_backdrop(generation, vec![2]));
        assert!(!state.store_overlay_backdrop(state.overlay_backdrop.generation, vec![3]));
        state.minimized = false;
        assert!(!state.store_overlay_backdrop(generation, vec![4]));
    }

    #[test]
    fn editor_reveal_requires_the_current_overlay_and_latest_mode_once() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::App(None));
        let overlay = state.overlay_backdrop.generation;
        state.editor_generation = 12;
        assert!(!state.claim_editor_reveal(overlay - 1, 12));
        assert!(!state.claim_editor_reveal(overlay + 1, 12));
        state.editor_view = Some(EditorView::Settings(None));
        state.editor_generation += 1;
        assert!(!state.claim_editor_reveal(overlay, 12));
        assert!(!state.editor_revealed);
        assert!(state.claim_editor_reveal(overlay, 13));
        assert!(!state.claim_editor_reveal(overlay, 13));
        state.editor_generation += 1;
        assert!(!state.claim_editor_reveal(overlay, 14));
    }

    #[test]
    fn closing_or_minimizing_clears_editor_reveal() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::App(None));
        let first = state.overlay_backdrop.generation;
        assert!(state.claim_editor_reveal(first, 0));

        assert_eq!(state.invalidate_editor_overlay(), Some(first));
        state.editor_view = None;
        assert!(!state.editor_revealed);
        assert!(!state.claim_editor_reveal(first, 0));

        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::Settings(None));
        let reopened = state.overlay_backdrop.generation;
        assert!(state.claim_editor_reveal(reopened, 0));
        assert_eq!(state.mark_window_minimized(), Some(reopened));
        assert!(!state.editor_revealed);
        assert!(!state.claim_editor_reveal(state.overlay_backdrop.generation, 0));
        state.minimized = false;
        assert!(!state.claim_editor_reveal(reopened, 0));
    }

    #[test]
    fn qa_editor_reveal_rejected_when_shutting_down() {
        let mut state = make_test_state("neria");
        state.invalidate_editor_overlay();
        state.editor_view = Some(EditorView::Settings(None));
        let generation = state.overlay_backdrop.generation;
        state.shutting_down = true;
        assert!(!state.claim_editor_reveal(generation, state.editor_generation));
        assert!(!state.editor_revealed);
    }

    #[test]
    fn hibernate_scheduler_respects_keep_alive_and_minimized_timeout() {
        let now = Instant::now();
        let mut st = make_test_state("maxroll");

        st.inactive_since
            .insert("neria".to_string(), now - Duration::from_secs(3600));
        assert!(collect_due_hibernations(&st, now).is_empty());
        assert_eq!(next_hibernate_wait(&st, now), None);

        st.inactive_since.insert(
            "maxroll".to_string(),
            now - Duration::from_secs(DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS + 10),
        );
        assert!(collect_due_hibernations(&st, now).is_empty());

        st.minimized = true;
        assert_eq!(
            collect_due_hibernations(&st, now),
            vec!["maxroll".to_string()]
        );

        st.config.minimized_hibernate_after_secs = 300;
        assert!(!is_hibernation_due(&st, "maxroll", now));
        st.config.minimized_hibernate_after_secs = DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS;
        st.inactive_since
            .insert("maxroll".to_string(), now - Duration::from_secs(10));
        assert_eq!(
            next_hibernate_wait(&st, now),
            Some(Duration::from_secs(
                DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS - 10
            ))
        );
    }

    #[test]
    fn keep_alive_changes_update_persisted_preferences_and_live_idle_timers() {
        let now = Instant::now();
        let mut st = make_test_state("lostark-bible");
        st.live_labels.insert("maxroll".into(), "maxroll-1".into());
        st.inactive_since.insert("maxroll".into(), now);

        let entry = set_keep_alive_state(&mut st, "maxroll", None, now).unwrap();
        assert!(entry.keep_alive);
        assert!(keep_alive_ids_from_apps(&st.config.apps).contains("maxroll"));
        assert!(is_keep_alive_state(&st, "maxroll"));
        assert!(!st.inactive_since.contains_key("maxroll"));

        let entry = set_keep_alive_state(&mut st, "maxroll", Some(false), now).unwrap();
        assert!(!entry.keep_alive);
        assert!(!keep_alive_ids_from_apps(&st.config.apps).contains("maxroll"));
        assert!(!is_keep_alive_state(&st, "maxroll"));
        assert_eq!(st.inactive_since.get("maxroll"), Some(&now));

        st.active_id = "maxroll".into();
        set_keep_alive_state(&mut st, "maxroll", Some(false), now).unwrap();
        assert!(!st.inactive_since.contains_key("maxroll"));
        st.minimized = true;
        set_keep_alive_state(&mut st, "maxroll", Some(false), now).unwrap();
        assert_eq!(st.inactive_since.get("maxroll"), Some(&now));
    }

    #[test]
    fn tray_actions_wait_for_chrome_and_drain_in_order() {
        let mut st = make_test_state("lostark-bible");
        st.minimized = true;
        st.power_low.insert("sidebar".into());
        st.pending_restore_actions
            .push(PostRestoreAction::CheckForUpdates);
        st.pending_restore_actions
            .push(PostRestoreAction::SwitchApp("maxroll".into()));
        assert!(take_post_restore_actions(&mut st, true).is_empty());

        st.minimized = false;
        assert!(take_post_restore_actions(&mut st, true).is_empty());
        st.power_low.remove("sidebar");
        st.power_low.insert(crate::TITLEBAR_LABEL.into());
        assert!(take_post_restore_actions(&mut st, true).is_empty());
        st.power_low.remove(crate::TITLEBAR_LABEL);
        assert!(take_post_restore_actions(&mut st, false).is_empty());
        let actions = take_post_restore_actions(&mut st, true);
        assert!(matches!(
            actions.as_slice(),
            [PostRestoreAction::CheckForUpdates, PostRestoreAction::SwitchApp(id)] if id == "maxroll"
        ));
        assert!(take_post_restore_actions(&mut st, true).is_empty());
    }

    #[test]
    fn zero_timers_hibernate_the_active_tab_when_minimized() {
        let now = Instant::now();
        let mut st = make_test_state("maxroll");
        st.config.hibernate_after_secs = 0;
        st.config.minimized_hibernate_after_secs = 0;
        st.live_labels.insert("maxroll".into(), "maxroll-1".into());
        st.live_labels.insert("neria".into(), "neria-2".into());
        assert_eq!(next_hibernate_wait(&st, now), None);

        st.minimized = true;
        mark_minimized_active_tab(&mut st, now);
        assert_eq!(collect_due_hibernations(&st, now), ["maxroll"]);
        st.active_id = "neria".into();
        mark_minimized_active_tab(&mut st, now);
        assert_eq!(collect_due_hibernations(&st, now), ["maxroll"]);
    }

    #[test]
    fn background_reload_requires_activation_only_for_suspended_tabs() {
        let mut st = make_test_state("lostark-bible");
        assert!(!is_suspended_background_tab(&st, "maxroll", "maxroll-1"));
        st.power_low.insert("maxroll-1".into());
        st.power_low.insert("neria-2".into());
        assert!(is_suspended_background_tab(&st, "maxroll", "maxroll-1"));
        assert!(!is_suspended_background_tab(&st, "neria", "neria-2"));
    }

    #[test]
    fn qa_keep_alive_unknown_id_is_noop_and_zero_timers_hibernate_multiple_tabs() {
        let now = Instant::now();
        let mut st = make_test_state("lostark-bible");
        assert!(set_keep_alive_state(&mut st, "nonexistent", Some(true), now).is_none());

        st.config.hibernate_after_secs = 0;
        st.config.minimized_hibernate_after_secs = 0;
        st.live_labels.insert("lostark-bible".into(), "lostark-bible-1".into());
        st.live_labels.insert("maxroll".into(), "maxroll-2".into());
        st.live_labels.insert("neria".into(), "neria-3".into());
        st.inactive_since.insert("maxroll".into(), now);
        st.minimized = true;
        mark_minimized_active_tab(&mut st, now);

        let mut due = collect_due_hibernations(&st, now);
        due.sort();
        assert_eq!(due, vec!["lostark-bible".to_string(), "maxroll".to_string()]);
    }

    #[test]
    fn startup_plan_respects_persisted_active_app_and_spawns_keep_alive_hidden() {
        let apps = default_config().apps;

        // With neria first by default, cold start opens neria directly (no duplicate hidden tab)
        assert_eq!(
            plan_startup_tabs(&apps, None),
            vec![StartupTabSpec {
                id: "neria".to_string(),
                url: "https://neria.lol/".to_string(),
                visible: true,
            }]
        );

        // Persisted last active app is maxroll -> maxroll visible, neria hidden
        assert_eq!(
            plan_startup_tabs(&apps, Some("maxroll")),
            vec![
                StartupTabSpec {
                    id: "maxroll".to_string(),
                    url: "https://maxroll.gg/lost-ark/upgrade-calculator".to_string(),
                    visible: true,
                },
                StartupTabSpec {
                    id: "neria".to_string(),
                    url: "https://neria.lol/".to_string(),
                    visible: false,
                },
            ]
        );

        // Persisted last active app is neria itself -> no duplicate
        assert_eq!(
            plan_startup_tabs(&apps, Some("neria")),
            vec![StartupTabSpec {
                id: "neria".to_string(),
                url: "https://neria.lol/".to_string(),
                visible: true,
            }]
        );
    }

    #[test]
    fn lock_state_recovers_from_poisoned_mutex_and_respects_shutdown() {
        let shared = Arc::new(SharedState {
            inner: Mutex::new(make_test_state("lostark-bible")),
            hibernate_cvar: Condvar::new(),
            icon_io: Mutex::new(()),
        });

        let cloned = shared.clone();
        let _ = thread::spawn(move || {
            let mut guard = cloned.inner.lock().unwrap();
            guard.shutting_down = true;
            panic!("simulated panic while holding lock");
        })
        .join();

        let guard = lock_state(&shared);
        assert!(guard.shutting_down);
    }

    #[test]
    fn rail_state_reports_active_awake_suspended_hibernated_and_loading_tabs() {
        let mut st = make_test_state("lostark-bible");
        st.live_labels
            .insert("lostark-bible".to_string(), "lostark-bible-1".to_string());
        st.live_labels
            .insert("neria".to_string(), "neria-2".to_string());
        st.live_labels
            .insert("loa-sim".to_string(), "loa-sim-3".to_string());
        st.power_low.insert("neria-2".to_string());
        st.power_low.insert("loa-sim-3".to_string());
        st.loading_tabs.insert("lostark-bible".to_string());
        st.nav_history
            .insert("lostark-bible".to_string(), (true, false));

        let rail = build_rail_state(&st);
        assert_eq!(rail.active_id, "lostark-bible");
        assert!(rail.can_go_back);
        assert!(!rail.can_go_forward);

        let by_id = |id: &str| rail.tabs.iter().find(|t| t.id == id).unwrap();
        assert_eq!(by_id("lostark-bible").status, TabPowerStatus::Active);
        assert!(by_id("lostark-bible").loading);
        assert_eq!(by_id("neria").status, TabPowerStatus::Awake);
        assert!(by_id("neria").keep_alive);
        assert_eq!(by_id("loa-sim").status, TabPowerStatus::Suspended);
        assert_eq!(by_id("maxroll").status, TabPowerStatus::Hibernated);
        assert_eq!(
            rail.power,
            TabPowerSummary {
                awake: 2,
                sleeping: 5
            }
        );

        st.minimized = true;
        st.power_low.insert("lostark-bible-1".to_string());
        assert_eq!(
            build_rail_state(&st).power,
            TabPowerSummary {
                awake: 1,
                sleeping: 6
            }
        );
        st.live_labels.clear();
        assert_eq!(
            build_rail_state(&st).power,
            TabPowerSummary {
                awake: 0,
                sleeping: 7
            }
        );
    }

    #[test]
    fn sleep_all_excludes_active_keep_alive_and_already_hibernated_tabs() {
        let mut st = make_test_state("lostark-bible");
        for id in ["lostark-bible", "neria", "loa-sim", "loseii"] {
            st.live_labels.insert(id.to_string(), format!("{id}-1"));
        }
        st.power_low.insert("loa-sim-1".to_string());
        for minimized in [false, true] {
            st.minimized = minimized;
            let mut eligible = sleep_all_inactive_ids(&st);
            eligible.sort();
            assert_eq!(eligible, ["loa-sim", "loseii"]);
            assert_eq!(can_hibernate_tab(&st, "lostark-bible", true), minimized);
        }
        st.active_id = "loa-sim".to_string();
        assert!(!can_hibernate_tab(&st, "loa-sim", false));
        set_keep_alive_state(&mut st, "loseii", Some(true), Instant::now()).unwrap();
        assert!(!can_hibernate_tab(&st, "loseii", false));
    }

    #[test]
    fn shortcut_resolver_maps_app_switches_navigation_and_ignores_plain_keys() {
        assert_eq!(
            resolve_shortcut(7, 0x31, true, false, false),
            Some(ShortcutAction::SwitchIndex(0))
        );
        assert_eq!(
            resolve_shortcut(7, 0x37, true, false, false),
            Some(ShortcutAction::SwitchIndex(6))
        );
        assert_eq!(resolve_shortcut(7, 0x39, true, false, false), None);
        assert_eq!(
            resolve_shortcut(7, 0x09, true, false, false),
            Some(ShortcutAction::CycleTab { forward: true })
        );
        assert_eq!(
            resolve_shortcut(7, 0x09, true, false, true),
            Some(ShortcutAction::CycleTab { forward: false })
        );
        assert_eq!(
            resolve_shortcut(7, 0x25, false, true, false),
            Some(ShortcutAction::GoBack)
        );
        assert_eq!(
            resolve_shortcut(7, 0x27, false, true, false),
            Some(ShortcutAction::GoForward)
        );
        assert_eq!(
            resolve_shortcut(7, 0x24, false, true, false),
            Some(ShortcutAction::ResetHome)
        );
        assert_eq!(
            resolve_shortcut(7, 0x74, false, false, false),
            Some(ShortcutAction::Reload)
        );
        assert_eq!(
            resolve_shortcut(7, 0x52, true, false, false),
            Some(ShortcutAction::Reload)
        );
        for (key, action) in [
            (b'T', ShortcutAction::NewTab),
            (b'W', ShortcutAction::CloseTab),
            (b'L', ShortcutAction::FocusUrlBar),
        ] {
            let key = u32::from(key);
            assert_eq!(resolve_shortcut(7, key, true, false, false), Some(action));
            assert_eq!(action.ignores_key_repeat(), action != ShortcutAction::FocusUrlBar);
            // Plain typing, AltGr and the Ctrl+Shift+L global hotkey stay out of the way.
            for (ctrl, alt, shift) in [(false, false, false), (true, true, false), (true, false, true)] {
                assert_eq!(resolve_shortcut(7, key, ctrl, alt, shift), None);
            }
        }
        assert_eq!(resolve_shortcut(7, 0x31, false, false, false), None);
        assert_eq!(resolve_shortcut(7, 0x52, false, false, false), None);
        assert_eq!(resolve_shortcut(7, 0x43, true, false, false), None);
    }

    #[test]
    fn tab_cycling_wraps_forward_and_backward() {
        let apps = default_config().apps;
        assert_eq!(next_tab_id(&apps, "neria", true).as_deref(), Some("lostark-bible"));
        assert_eq!(next_tab_id(&apps, "bid-calc", true).as_deref(), Some("neria"));
        assert_eq!(next_tab_id(&apps, "neria", false).as_deref(), Some("bid-calc"));
        assert_eq!(next_tab_id(&apps, "lostark-bible", false).as_deref(), Some("neria"));
        assert_eq!(next_tab_id(&apps, "unknown-id", true).as_deref(), Some("neria"));
    }

    #[test]
    fn context_menu_actions_accept_only_known_names() {
        for (name, action) in [
            ("reload", ContextMenuAction::Reload),
            ("reset-home", ContextMenuAction::ResetHome),
            ("copy-url", ContextMenuAction::CopyUrl),
            ("open-browser", ContextMenuAction::OpenBrowser),
            ("hibernate-now", ContextMenuAction::HibernateNow),
            ("toggle-keep-alive", ContextMenuAction::ToggleKeepAlive),
            ("move-up", ContextMenuAction::MoveUp),
            ("move-down", ContextMenuAction::MoveDown),
            ("edit-app", ContextMenuAction::EditApp),
            ("remove-app", ContextMenuAction::RemoveApp),
        ] {
            assert_eq!(
                serde_json::from_value::<ContextMenuAction>(name.into()).unwrap(),
                action
            );
        }
        assert!(serde_json::from_value::<ContextMenuAction>("unknown".into()).is_err());
    }

    #[test]
    fn hibernate_scheduler_respects_runtime_keep_alive_toggle() {
        let now = Instant::now();
        let mut st = make_test_state("lostark-bible");

        st.inactive_since
            .insert("maxroll".to_string(), now - Duration::from_secs(3600));
        st.keep_alive_ids.insert("maxroll".to_string());
        assert!(collect_due_hibernations(&st, now).is_empty());

        st.keep_alive_ids.remove("maxroll");
        assert_eq!(
            collect_due_hibernations(&st, now),
            vec!["maxroll".to_string()]
        );
    }

    #[test]
    fn resize_classifier_ignores_hidden_window_events_and_prevents_restore_ping_pong() {
        // Hidden window receiving non-zero WM_SIZE from SetWindowPos(SWP_FRAMECHANGED) must NOT restore!
        assert_eq!(
            classify_window_resize(false, 1400, 900, true),
            ResizeAction::Ignore
        );
        assert_eq!(
            classify_window_resize(false, 1400, 900, false),
            ResizeAction::Ignore
        );
        assert_eq!(
            classify_window_resize(false, 0, 0, true),
            ResizeAction::Ignore
        );

        // Visible window minimizing to 0x0 triggers Minimize once
        assert_eq!(
            classify_window_resize(true, 0, 0, false),
            ResizeAction::Minimize
        );
        assert_eq!(
            classify_window_resize(true, 0, 0, true),
            ResizeAction::Ignore
        );

        // Visible window restoring from minimized state triggers Restore
        assert_eq!(
            classify_window_resize(true, 1400, 900, true),
            ResizeAction::Restore
        );

        // Normal visible resize triggers Layout
        assert_eq!(
            classify_window_resize(true, 1280, 720, false),
            ResizeAction::Layout
        );
    }
}
