//! Sub-tabs of each pinned site. They live only in memory: `config.json` still has one entry per site.
//!
//! Every per-tab map in `AppState` is keyed by tab id. A site's primary tab uses the site id itself and the
//! others use `<site>:<n>`, which cannot clash because site ids never contain `:`. `AppState::active_id`
//! is always a site id; `AppState::active_tab` is the sub-tab showing in it.
//!
//! **Keep alive** covers only a site's first tab, so extra tabs still hibernate and free their memory.

use crate::{
    config::AppConfigEntry,
    hibernation::{is_keep_alive_state, AppState},
};
use serde::Serialize;
use std::time::Instant;
use tauri::Url;

pub const MAX_TABS_PER_SITE: usize = 12;
const MAX_TITLE_CHARS: usize = 120;

#[derive(Debug)]
struct PageTitle {
    text: String,
    /// Host that set it, so a tab that moves to another site does not keep the old title.
    host: String,
}

#[derive(Debug)]
struct SiteTab {
    id: String,
    title: Option<PageTitle>,
}

#[derive(Debug)]
pub struct SiteTabs {
    tabs: Vec<SiteTab>,
    active: String,
}

impl SiteTabs {
    fn new(site: &str) -> Self {
        Self {
            tabs: vec![SiteTab {
                id: site.to_owned(),
                title: None,
            }],
            active: site.to_owned(),
        }
    }

    fn position(&self, tab: &str) -> Option<usize> {
        self.tabs.iter().position(|entry| entry.id == tab)
    }
}

/// Site that gets the tab for a link `decide_new_window` routed to `routed`, the first site with that
/// origin. The site that opened the link keeps it when its own origin matches too.
pub fn new_window_site(apps: &[AppConfigEntry], opener: &str, url: &Url, routed: String) -> String {
    let opener = site_of(opener);
    let owns_link = apps.iter().any(|entry| {
        entry.id == opener
            && entry
                .url
                .parse::<Url>()
                .is_ok_and(|configured| configured.origin() == url.origin())
    });
    if owns_link {
        opener.to_owned()
    } else {
        routed
    }
}

#[derive(Debug, Clone, Copy)]
pub enum TabTarget<'a> {
    /// The sub-tab the site showed last.
    LastActive,
    Existing(&'a str),
    New,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Activation {
    pub tab: String,
    /// Tab that was showing before, when it is another one.
    pub previous: Option<String>,
    pub site_changed: bool,
    /// `previous` now has a running sleep timer, so the hibernation thread must be woken.
    pub timer_started: bool,
}

/// What `AppState::open_home` changed.
#[derive(Debug, PartialEq, Eq)]
pub struct HomeOpened {
    pub previous: String,
    pub timer_started: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ClosedTab {
    /// WebView to destroy; `None` when the tab was asleep.
    pub label: Option<String>,
    /// The site was showing this tab, so another one took its place.
    pub was_active: bool,
    /// Tab that inherited the site's **Keep alive** because the first tab closed.
    pub kept_alive: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SiteTabInfo {
    pub id: String,
    /// Full page title, for the tooltip.
    pub title: String,
    /// `title` without the website's name at the end, for the tab itself.
    pub label: String,
    pub url: String,
    pub loading: bool,
}

/// Tab strip of the active site, sent to the titlebar.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SiteTabsState {
    pub site_id: String,
    pub active_tab_id: String,
    pub can_create: bool,
    pub tabs: Vec<SiteTabInfo>,
}

/// Site id that owns a tab id.
pub fn site_of(tab: &str) -> &str {
    tab.split_once(':').map_or(tab, |(site, _)| site)
}

pub fn is_web_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
}

fn clean_title(raw: &str) -> Option<String> {
    let words: Vec<_> = raw
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let title: String = words.join(" ").chars().take(MAX_TITLE_CHARS).collect();
    (!title.is_empty() && title != "about:blank").then_some(title)
}

/// Drops the website's name from the end of a page title: whatever follows the last ` | `, ` • `, ` · ` or
/// ` — `, or what follows a hyphen or en dash when it names the site or its address. Never leaves the tab
/// without a label.
fn tab_label<'a>(title: &'a str, site: &AppConfigEntry, page: &Url) -> &'a str {
    if title == site.name {
        return title;
    }
    let before_last = |separator: &str| {
        let (label, brand) = title.rsplit_once(separator)?;
        (!label.trim().is_empty()).then_some((label, brand))
    };
    // The longest label is the one before the last of these separators.
    let shortened = [" | ", " • ", " · ", " — "]
        .into_iter()
        .filter_map(before_last)
        .max_by_key(|(label, _)| label.len());
    if let Some((label, _)) = shortened {
        return label;
    }
    let configured = site.url.parse::<Url>().ok();
    let is_brand = |text: &str| {
        let text = text.to_lowercase();
        text == site.name.trim().to_lowercase()
            || [Some(page), configured.as_ref()]
                .into_iter()
                .flatten()
                .filter_map(Url::domain)
                .any(|host| {
                    let host = host.strip_prefix("www.").unwrap_or(host);
                    // `maxroll` in both `maxroll.gg` and `www.maxroll.gg`.
                    text == host || host.rsplit('.').nth(1) == Some(text.as_str())
                })
    };
    [" - ", " – "]
        .into_iter()
        .filter_map(before_last)
        .find(|(_, brand)| is_brand(brand))
        .map_or(title, |(label, _)| label)
}

fn title_from_url(site: &AppConfigEntry, url: &Url) -> String {
    if url.as_str() == site.url {
        return site.name.clone();
    }
    let Some(host) = url.host_str() else {
        return site.name.clone();
    };
    let host = host.strip_prefix("www.").unwrap_or(host);
    let title = format!("{host}{}", url.path().trim_end_matches('/'));
    clean_title(&title).unwrap_or_else(|| site.name.clone())
}

impl AppState {
    fn has_site(&self, site: &str) -> bool {
        self.config.apps.iter().any(|entry| entry.id == site)
    }

    pub fn has_tab(&self, tab: &str) -> bool {
        let site = site_of(tab);
        self.has_site(site)
            && self
                .site_tabs
                .get(site)
                .map_or(tab == site, |tabs| tabs.position(tab).is_some())
    }

    pub fn active_tab_of<'a>(&'a self, site: &'a str) -> &'a str {
        self.site_tabs
            .get(site)
            .map_or(site, |tabs| tabs.active.as_str())
    }

    pub fn active_tab(&self) -> &str {
        self.active_tab_of(&self.active_id)
    }

    pub fn is_active_tab(&self, tab: &str) -> bool {
        self.active_tab() == tab
    }

    /// WebView showing the active tab, unless it is asleep.
    pub fn active_label(&self) -> Option<&String> {
        self.live_labels.get(self.active_tab())
    }

    pub fn first_tab_of<'a>(&'a self, site: &'a str) -> &'a str {
        self.site_tabs
            .get(site)
            .and_then(|tabs| tabs.tabs.first())
            .map_or(site, |tab| tab.id.as_str())
    }

    pub fn tab_ids(&self, site: &str) -> Vec<String> {
        self.site_tabs.get(site).map_or_else(
            || vec![site.to_owned()],
            |tabs| tabs.tabs.iter().map(|tab| tab.id.clone()).collect(),
        )
    }

    pub fn tab_count(&self, site: &str) -> usize {
        self.site_tabs.get(site).map_or(1, |tabs| tabs.tabs.len())
    }

    /// WebViews of every awake tab in a site.
    pub fn live_site_labels(&self, site: &str) -> Vec<String> {
        self.tab_ids(site)
            .iter()
            .filter_map(|tab| self.live_labels.get(tab).cloned())
            .collect()
    }

    /// Makes a tab the active one and starts the sleep timer of the tab it replaces.
    /// Changes nothing when it fails.
    pub fn activate_tab(
        &mut self,
        site: &str,
        target: TabTarget,
        now: Instant,
    ) -> Result<Activation, String> {
        if !self.has_site(site) {
            return Err("Website not found.".to_owned());
        }
        let before = self.active_tab().to_owned();
        match target {
            TabTarget::LastActive => {}
            TabTarget::Existing(tab) => {
                if site_of(tab) != site || !self.has_tab(tab) {
                    return Err("Tab not found.".to_owned());
                }
                if let Some(tabs) = self.site_tabs.get_mut(site) {
                    tabs.active = tab.to_owned();
                }
            }
            TabTarget::New => {
                if self.tab_count(site) >= MAX_TABS_PER_SITE {
                    return Err(format!(
                        "This website already has {MAX_TABS_PER_SITE} open tabs."
                    ));
                }
                self.next_gen += 1;
                let id = format!("{site}:{}", self.next_gen);
                let tabs = self
                    .site_tabs
                    .entry(site.to_owned())
                    .or_insert_with(|| SiteTabs::new(site));
                tabs.tabs.push(SiteTab {
                    id: id.clone(),
                    title: None,
                });
                tabs.active = id;
            }
        }
        let site_changed = self.active_id != site;
        self.active_id = site.to_owned();
        self.home = false;
        let tab = self.active_tab().to_owned();
        self.inactive_since.remove(&tab);

        let previous = (before != tab).then_some(before);
        let timer_started = previous
            .as_ref()
            .is_some_and(|old| self.start_sleep_timer(old, now));
        Ok(Activation {
            tab,
            previous,
            site_changed,
            timer_started,
        })
    }

    /// Replaces the active site with Home, which has no tabs, and starts the sleep timer of its tab.
    /// `None` when Home was already showing.
    pub fn open_home(&mut self, now: Instant) -> Option<HomeOpened> {
        if self.home {
            return None;
        }
        let previous = self.active_tab().to_owned();
        self.home = true;
        self.site_before_home = std::mem::take(&mut self.active_id);
        let timer_started = self.start_sleep_timer(&previous, now);
        Some(HomeOpened {
            previous,
            timer_started,
        })
    }

    /// Site to reopen at the next start.
    pub fn session_site(&self) -> Option<&String> {
        let site = if self.home {
            &self.site_before_home
        } else {
            &self.active_id
        };
        (!site.is_empty()).then_some(site)
    }

    /// WebView in the content area: Home or the active tab, unless that one is asleep.
    pub fn content_label(&self) -> Option<String> {
        if self.home {
            Some(crate::HOME_LABEL.to_owned())
        } else {
            self.active_label().cloned()
        }
    }

    fn start_sleep_timer(&mut self, tab: &str, now: Instant) -> bool {
        let starts = !is_keep_alive_state(self, tab) && self.live_labels.contains_key(tab);
        if starts {
            self.inactive_since.insert(tab.to_owned(), now);
        }
        starts
    }

    /// Forgets a tab and picks its neighbor. A site always keeps at least one tab.
    pub fn close_tab(&mut self, tab: &str) -> Option<ClosedTab> {
        let site = site_of(tab).to_owned();
        let kept_alive_before = is_keep_alive_state(self, tab);
        let tabs = self.site_tabs.get_mut(&site)?;
        let index = tabs.position(tab)?;
        if tabs.tabs.len() <= 1 {
            return None;
        }
        tabs.tabs.remove(index);
        let was_active = tabs.active == tab;
        if was_active {
            tabs.active = tabs.tabs[index.min(tabs.tabs.len() - 1)].id.clone();
        }
        let label = self.take_live_tab(tab);
        self.last_urls.remove(tab);
        self.tab_recoveries.remove(tab);

        let kept_alive = kept_alive_before.then(|| self.first_tab_of(&site).to_owned());
        if let Some(next) = &kept_alive {
            self.inactive_since.remove(next);
        }
        Some(ClosedTab {
            label,
            was_active,
            kept_alive,
        })
    }

    /// Detaches a tab from its WebView, which the caller must close. The tab itself stays, asleep.
    pub fn take_live_tab(&mut self, tab: &str) -> Option<String> {
        self.loading_tabs.remove(tab);
        self.nav_history.remove(tab);
        self.inactive_since.remove(tab);
        let label = self.live_labels.remove(tab)?;
        self.power_low.remove(&label);
        Some(label)
    }

    /// Like `take_live_tab`, for every tab of a site.
    pub fn take_live_site(&mut self, site: &str) -> Vec<String> {
        self.tab_ids(site)
            .iter()
            .filter_map(|tab| self.take_live_tab(tab))
            .collect()
    }

    /// Forgets every tab of a site, leaving a fresh primary tab if the site itself stays.
    /// The caller must close the returned WebViews.
    pub fn reset_site_tabs(&mut self, site: &str) -> Vec<String> {
        let labels = self.take_live_site(site);
        for tab in self.tab_ids(site) {
            self.last_urls.remove(&tab);
            self.tab_recoveries.remove(&tab);
        }
        self.site_tabs.remove(site);
        labels
    }

    /// Remembers where a tab is, for its URL bar and for when it wakes up. True when that changed.
    pub fn record_url(&mut self, tab: &str, url: &Url) -> bool {
        if !is_web_url(url) || !self.has_tab(tab) {
            return false;
        }
        let host = url.host_str().unwrap_or_default();
        if let Some(entry) = self.site_tab_mut(tab) {
            entry.title.take_if(|title| title.host != host);
        }
        self.last_urls.insert(tab.to_owned(), url.clone()).as_ref() != Some(url)
    }

    pub fn has_title(&self, tab: &str) -> bool {
        self.site_tabs
            .get(site_of(tab))
            .and_then(|tabs| tabs.tabs.iter().find(|entry| entry.id == tab))
            .is_some_and(|entry| entry.title.is_some())
    }

    /// Stores the document title of the page at `url`. True when it changed.
    pub fn record_title(&mut self, tab: &str, url: &Url, raw: &str) -> bool {
        if !is_web_url(url) || !self.has_tab(tab) {
            return false;
        }
        let title = clean_title(raw).map(|text| PageTitle {
            text,
            host: url.host_str().unwrap_or_default().to_owned(),
        });
        let site = site_of(tab);
        self.site_tabs
            .entry(site.to_owned())
            .or_insert_with(|| SiteTabs::new(site));
        let Some(entry) = self.site_tab_mut(tab) else {
            return false;
        };
        let changed =
            entry.title.as_ref().map(|old| &old.text) != title.as_ref().map(|new| &new.text);
        entry.title = title;
        changed
    }

    fn site_tab_mut(&mut self, tab: &str) -> Option<&mut SiteTab> {
        let tabs = self.site_tabs.get_mut(site_of(tab))?;
        tabs.tabs.iter_mut().find(|entry| entry.id == tab)
    }
}

pub fn build_site_tabs(st: &AppState) -> SiteTabsState {
    let Some(site) = st.config.apps.iter().find(|app| app.id == st.active_id) else {
        return SiteTabsState::default();
    };
    let saved = st.site_tabs.get(&site.id);
    let tabs: Vec<_> = st
        .tab_ids(&site.id)
        .into_iter()
        .map(|id| {
            let url = st
                .last_urls
                .get(&id)
                .cloned()
                .or_else(|| Url::parse(&site.url).ok());
            let title = saved
                .and_then(|tabs| tabs.tabs.iter().find(|tab| tab.id == id))
                .and_then(|tab| tab.title.as_ref())
                .map(|title| title.text.clone())
                .or_else(|| url.as_ref().map(|url| title_from_url(site, url)))
                .unwrap_or_else(|| site.name.clone());
            let label = url
                .as_ref()
                .map_or(title.as_str(), |url| tab_label(&title, site, url))
                .to_owned();
            SiteTabInfo {
                title,
                label,
                url: url.map(Into::into).unwrap_or_default(),
                loading: st.loading_tabs.contains(&id),
                id,
            }
        })
        .collect();
    SiteTabsState {
        site_id: site.id.clone(),
        active_tab_id: st.active_tab().to_owned(),
        can_create: tabs.len() < MAX_TABS_PER_SITE,
        tabs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hibernation::{
        build_rail_state, can_hibernate_tab, collect_due_hibernations, is_hibernation_due,
        mark_minimized_active_tab, set_keep_alive_state, tests::make_test_state, SpawnedTab,
        TabPowerStatus,
    };
    use crate::security::{decide_new_window, NewWindowDecision};
    use std::time::Duration;

    const SITE: &str = "maxroll";

    fn url(raw: &str) -> Url {
        Url::parse(raw).unwrap()
    }

    /// State showing `SITE`, whose primary tab is awake.
    fn state() -> AppState {
        let mut st = make_test_state(SITE);
        wake(&mut st, SITE);
        st
    }

    fn wake(st: &mut AppState, tab: &str) -> String {
        st.next_gen += 1;
        let label = format!("{tab}-{}", st.next_gen);
        st.live_labels.insert(tab.to_owned(), label.clone());
        label
    }

    fn open(st: &mut AppState, site: &str) -> String {
        let tab = st
            .activate_tab(site, TabTarget::New, Instant::now())
            .unwrap()
            .tab;
        wake(st, &tab);
        tab
    }

    #[test]
    fn a_site_starts_with_one_primary_tab_named_after_it() {
        let st = state();
        let strip = build_site_tabs(&st);
        assert_eq!((strip.site_id.as_str(), strip.active_tab_id.as_str()), (SITE, SITE));
        assert!(strip.can_create);
        assert_eq!(strip.tabs.len(), 1);
        let site = st.config.apps.iter().find(|app| app.id == SITE).unwrap();
        assert_eq!((&strip.tabs[0].title, &strip.tabs[0].url), (&site.name, &site.url));
        assert!(st.site_tabs.is_empty());
    }

    #[test]
    fn new_tabs_become_active_get_unique_valid_ids_and_stop_at_the_cap() {
        let mut st = state();
        let mut ids = vec![SITE.to_owned()];
        for _ in 1..MAX_TABS_PER_SITE {
            let tab = open(&mut st, SITE);
            assert_eq!(site_of(&tab), SITE);
            assert!(st.is_active_tab(&tab) && st.has_tab(&tab));
            // Tauri rejects webview labels with any other character.
            assert!(tab
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/' | b':' | b'_')));
            assert!(!ids.contains(&tab));
            ids.push(tab);
        }
        assert_eq!(st.tab_ids(SITE), ids);
        assert!(!build_site_tabs(&st).can_create);
        let active = st.active_tab().to_owned();
        assert!(st.activate_tab(SITE, TabTarget::New, Instant::now()).is_err());
        assert_eq!((st.tab_count(SITE), st.active_tab()), (MAX_TABS_PER_SITE, active.as_str()));
        // The cap is per site.
        open(&mut st, "loseii");
        assert_eq!(st.tab_count("loseii"), 2);
    }

    #[test]
    fn each_site_returns_to_its_last_active_tab() {
        let mut st = state();
        let second = open(&mut st, SITE);
        let other = open(&mut st, "loseii");
        let back = st
            .activate_tab(SITE, TabTarget::LastActive, Instant::now())
            .unwrap();
        assert_eq!(back.tab, second);
        assert_eq!(back.previous.as_deref(), Some(other.as_str()));
        assert!(back.site_changed && back.timer_started);
        assert_eq!(st.active_tab_of("loseii"), other);

        let same_site = st
            .activate_tab(SITE, TabTarget::Existing(SITE), Instant::now())
            .unwrap();
        assert!(!same_site.site_changed);
        assert_eq!(same_site.previous, Some(second));
        let again = st
            .activate_tab(SITE, TabTarget::LastActive, Instant::now())
            .unwrap();
        assert_eq!((again.previous, again.timer_started), (None, false));
    }

    #[test]
    fn unknown_tabs_and_sites_are_rejected_without_changes() {
        let mut st = state();
        let other = open(&mut st, "loseii");
        let second = open(&mut st, SITE);
        for target in ["loseii", other.as_str(), "maxroll:999", "", "sidebar"] {
            let result = st.activate_tab(SITE, TabTarget::Existing(target), Instant::now());
            assert!(result.is_err(), "{target}");
            assert_eq!((st.active_id.as_str(), st.active_tab()), (SITE, second.as_str()));
        }
        assert!(st.activate_tab("gone", TabTarget::New, Instant::now()).is_err());
        assert!(!st.site_tabs.contains_key("gone"));
        assert!(st.close_tab("maxroll:999").is_none());
        assert!(!st.record_url("maxroll:999", &url("https://maxroll.gg/")));
        assert!(!st.last_urls.contains_key("maxroll:999"));
    }

    #[test]
    fn closing_picks_the_neighbor_and_frees_every_trace_of_the_tab() {
        let mut st = state();
        let second = open(&mut st, SITE);
        let third = open(&mut st, SITE);
        st.activate_tab(SITE, TabTarget::Existing(&second), Instant::now())
            .unwrap();
        let label = st.live_labels[&second].clone();
        st.power_low.insert(label.clone());
        st.loading_tabs.insert(second.clone());
        st.nav_history.insert(second.clone(), (true, true));
        st.record_url(&second, &url("https://maxroll.gg/a"));
        st.allow_tab_recovery(&second, Instant::now());

        let closed = st.close_tab(&second).unwrap();
        assert_eq!(closed.label, Some(label.clone()));
        assert!(closed.was_active);
        assert_eq!(st.active_tab(), third);
        assert!(!st.has_tab(&second));
        assert!(!st.live_labels.contains_key(&second) && !st.power_low.contains(&label));
        assert!(!st.loading_tabs.contains(&second) && !st.nav_history.contains_key(&second));
        assert!(!st.last_urls.contains_key(&second) && !st.tab_recoveries.contains_key(&second));
        assert!(!st.inactive_since.contains_key(&second));

        // The last position falls back to the previous tab, and a background one changes nothing.
        assert!(st.close_tab(&third).unwrap().was_active);
        assert_eq!(st.active_tab(), SITE);
        let fourth = open(&mut st, SITE);
        assert!(!st.close_tab(SITE).unwrap().was_active);
        assert_eq!(st.active_tab(), fourth);
    }

    /// What `on_new_window` does with a link, without the webview.
    fn follow_new_window(st: &mut AppState, opener: &str, link: &str) -> Option<Result<String, String>> {
        let link = url(link);
        let NewWindowDecision::RouteToApp(routed) = decide_new_window(&st.config.apps, &link, false)
        else {
            return None;
        };
        let site = new_window_site(&st.config.apps, opener, &link, routed);
        Some(st.activate_tab(&site, TabTarget::New, Instant::now()).map(|opened| {
            st.record_url(&opened.tab, &link);
            opened.tab
        }))
    }

    #[test]
    fn new_window_links_open_an_active_tab_and_keep_the_current_page() {
        let mut st = state();
        let page = url("https://maxroll.gg/lost-ark/guide");
        st.record_url(SITE, &page);
        let link = "https://maxroll.gg/lost-ark/upgrade-calculator";
        let opened = follow_new_window(&mut st, SITE, link).unwrap().unwrap();
        assert_ne!(opened, SITE);
        assert_eq!((st.active_tab(), st.tab_count(SITE)), (opened.as_str(), 2));
        assert_eq!(st.last_urls.get(&opened), Some(&url(link)));
        assert_eq!(st.last_urls.get(SITE), Some(&page));

        // A link to another pinned site opens a tab there.
        let other = st.config.apps.iter().find(|app| app.id == "loseii").unwrap().url.clone();
        let opened = follow_new_window(&mut st, &opened, &other).unwrap().unwrap();
        assert_eq!((site_of(&opened), st.active_id.as_str()), ("loseii", "loseii"));
        assert_eq!((st.tab_count(SITE), st.tab_count("loseii")), (2, 2));
    }

    #[test]
    fn new_window_links_stay_in_the_opener_when_two_sites_share_an_origin() {
        let mut st = state();
        let mut twin = st.config.apps.iter().find(|app| app.id == SITE).unwrap().clone();
        twin.id = "twin".to_owned();
        st.config.apps.push(twin);
        let link = "https://maxroll.gg/lost-ark/a";
        let opened = follow_new_window(&mut st, "twin:7", link).unwrap().unwrap();
        assert_eq!(site_of(&opened), "twin");
        // Any other opener falls back to the first match.
        let opened = follow_new_window(&mut st, "loseii", link).unwrap().unwrap();
        assert_eq!(site_of(&opened), SITE);
    }

    #[test]
    fn new_window_links_at_the_tab_limit_change_nothing() {
        let mut st = state();
        while st.tab_count(SITE) < MAX_TABS_PER_SITE {
            open(&mut st, SITE);
        }
        let last = st.active_tab().to_owned();
        let page = url("https://maxroll.gg/lost-ark/kept");
        st.record_url(&last, &page);
        let (tabs, urls) = (st.tab_ids(SITE), st.last_urls.clone());
        let link = "https://maxroll.gg/lost-ark/blocked";
        let error = follow_new_window(&mut st, &last, link).unwrap().unwrap_err();
        assert!(error.contains("12 open tabs"), "{error}");
        assert_eq!((st.tab_ids(SITE), &st.last_urls), (tabs, &urls));
        assert_eq!(st.active_tab(), last);

        // From another site it does not switch either, and closing a tab makes room again.
        st.activate_tab("loseii", TabTarget::LastActive, Instant::now()).unwrap();
        assert!(follow_new_window(&mut st, "loseii", link).unwrap().is_err());
        assert_eq!(st.active_id, "loseii");
        st.close_tab(&last).unwrap();
        assert!(follow_new_window(&mut st, "loseii", link).unwrap().is_ok());
    }

    #[test]
    fn new_window_links_that_are_unsafe_external_or_oauth_never_open_a_tab() {
        let mut st = state();
        for link in [
            "javascript:alert(1)",
            "vbscript:msgbox(1)",
            "file:///C:/Windows/System32/calc.exe",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://maxroll.gg/550e8400-e29b-41d4-a716-446655440000",
            "about:blank",
            "http://maxroll.gg/lost-ark",
            "https://maxroll.gg.evil.example/",
            "https://github.com/tauri-apps/tauri",
            "https://discord.com/oauth2/authorize?client_id=1",
        ] {
            assert!(follow_new_window(&mut st, SITE, link).is_none(), "{link}");
        }
        assert_eq!((st.tab_count(SITE), st.active_tab()), (1, SITE));
    }

    #[test]
    fn home_replaces_the_active_site_and_starts_its_sleep_timer() {
        let mut st = state();
        let start = Instant::now();
        let second = open(&mut st, SITE);
        let label = st.live_labels[&second].clone();
        assert_eq!(st.content_label(), Some(label.clone()));

        let opened = st.open_home(start).unwrap();
        assert_eq!(opened, HomeOpened { previous: second.clone(), timer_started: true });
        assert!(st.open_home(start).is_none());
        assert_eq!(st.content_label().as_deref(), Some(crate::HOME_LABEL));
        assert_eq!(st.session_site().map(String::as_str), Some(SITE));
        assert!(st.active_label().is_none() && !st.is_active_tab(&second));

        // The titlebar gets no tabs, history or zoom, and no website is marked active.
        let rail = build_rail_state(&st);
        assert!(rail.home && rail.active_id.is_empty());
        assert!(!rail.can_go_back && !rail.can_go_forward && rail.zoom_percent == 100);
        assert!(rail.tabs.iter().all(|tab| tab.status != TabPowerStatus::Active));
        assert!(build_site_tabs(&st).tabs.is_empty());

        // Normal hibernation applies to the site left behind, and one still loading goes to the background.
        let later = start + Duration::from_secs(st.config.hibernate_after_secs);
        assert!(collect_due_hibernations(&st, later).contains(&second));
        assert_eq!(st.settle_spawned_tab(&second, &label), SpawnedTab::Background);
    }

    #[test]
    fn leaving_home_returns_to_the_last_tab_of_the_site() {
        let mut st = state();
        let second = open(&mut st, SITE);
        st.open_home(Instant::now()).unwrap();
        assert!(st.activate_tab("missing", TabTarget::LastActive, Instant::now()).is_err());
        assert!(st.home);

        let back = st.activate_tab(SITE, TabTarget::LastActive, Instant::now()).unwrap();
        assert_eq!(back.tab, second);
        assert!(back.site_changed && !back.timer_started && !st.home);
        assert!(!st.inactive_since.contains_key(&second));
        assert_eq!(st.session_site().map(String::as_str), Some(SITE));
        assert!(!build_rail_state(&st).home);
    }

    #[test]
    fn home_keeps_a_kept_alive_site_awake() {
        let mut st = make_test_state("neria");
        wake(&mut st, "neria");
        assert!(!st.open_home(Instant::now()).unwrap().timer_started);
        assert!(st.inactive_since.is_empty() && st.live_labels.contains_key("neria"));
        // Minimizing on Home has no active tab to put to sleep.
        st.minimized = true;
        mark_minimized_active_tab(&mut st, Instant::now());
        assert!(st.inactive_since.is_empty());
    }

    #[test]
    fn a_site_named_home_is_not_mistaken_for_the_home_page() {
        let mut st = state();
        let mut site = st.config.apps[0].clone();
        site.id = crate::HOME_LABEL.to_owned();
        st.config.apps.push(site);
        st.activate_tab(crate::HOME_LABEL, TabTarget::LastActive, Instant::now()).unwrap();
        assert!(!st.home && !build_rail_state(&st).home);
        assert_eq!(st.content_label(), None);
        st.open_home(Instant::now()).unwrap();
        assert!(!st.is_active_tab(crate::HOME_LABEL));
    }

    #[test]
    fn the_last_tab_of_a_site_cannot_be_closed() {
        let mut st = state();
        assert!(st.close_tab(SITE).is_none());
        let second = open(&mut st, SITE);
        // Also when the primary tab is the one that went first.
        assert!(st.close_tab(SITE).is_some());
        assert!(st.close_tab(&second).is_none());
        assert_eq!((st.tab_count(SITE), st.active_tab()), (1, second.as_str()));
        assert!(st.live_labels.contains_key(&second));
    }

    #[test]
    fn a_tab_closed_while_its_webview_is_created_is_retired() {
        let mut st = state();
        let second = open(&mut st, SITE);
        let label = st.live_labels[&second].clone();
        st.close_tab(&second).unwrap();
        assert_eq!(st.settle_spawned_tab(&second, &label), SpawnedTab::Retired);
        // Switching to a sibling during creation sends it to the background, like another site.
        let third = open(&mut st, SITE);
        let label = st.live_labels[&third].clone();
        st.activate_tab(SITE, TabTarget::Existing(SITE), Instant::now())
            .unwrap();
        assert_eq!(st.settle_spawned_tab(&third, &label), SpawnedTab::Background);
        let primary = st.live_labels[SITE].clone();
        assert_eq!(st.settle_spawned_tab(SITE, &primary), SpawnedTab::Active);
    }

    #[test]
    fn inactive_siblings_hibernate_on_the_same_timer_and_keep_their_page() {
        let mut st = state();
        let start = Instant::now();
        let page = url("https://maxroll.gg/lost-ark/guide#raid");
        st.record_url(SITE, &page);
        st.record_title(SITE, &page, "Raid guide");
        let second = st.activate_tab(SITE, TabTarget::New, start).unwrap().tab;
        wake(&mut st, &second);
        assert!(can_hibernate_tab(&st, SITE, false) && !can_hibernate_tab(&st, &second, false));
        assert!(collect_due_hibernations(&st, start).is_empty());
        let later = start + Duration::from_secs(st.config.hibernate_after_secs);
        assert_eq!(collect_due_hibernations(&st, later), [SITE]);

        assert!(st.take_live_tab(SITE).is_some());
        assert!(collect_due_hibernations(&st, later).is_empty());
        let strip = build_site_tabs(&st);
        assert_eq!((strip.tabs[0].title.as_str(), strip.tabs[0].url.as_str()), ("Raid guide", page.as_str()));
        assert_eq!(st.last_urls.get(SITE), Some(&page));

        // Minimizing puts the active sub-tab on the timer, not the site's primary tab.
        st.minimized = true;
        mark_minimized_active_tab(&mut st, start);
        assert!(st.inactive_since.contains_key(&second) && !st.inactive_since.contains_key(SITE));
    }

    #[test]
    fn keep_alive_covers_only_the_first_tab_and_passes_on_when_it_closes() {
        let mut st = make_test_state("neria");
        wake(&mut st, "neria");
        let second = open(&mut st, "neria");
        let third = open(&mut st, "neria");
        assert!(is_keep_alive_state(&st, "neria"));
        assert!(!is_keep_alive_state(&st, &second) && !is_keep_alive_state(&st, &third));
        assert!(st.inactive_since.contains_key(&second) && !st.inactive_since.contains_key("neria"));
        assert_eq!(st.close_tab("neria").unwrap().kept_alive, Some(second.clone()));
        assert!(is_keep_alive_state(&st, &second));
        assert!(!is_hibernation_due(&st, &second, Instant::now() + Duration::from_secs(86_400)));
        assert_eq!(st.close_tab(&third).unwrap().kept_alive, None);

        // Turning it off starts the timer of the tab that had it.
        open(&mut st, "neria");
        set_keep_alive_state(&mut st, "neria", Some(false), Instant::now()).unwrap();
        assert!(st.inactive_since.contains_key(&second));
    }

    #[test]
    fn deleting_or_resetting_a_site_returns_every_live_webview() {
        let mut st = state();
        open(&mut st, "loseii");
        let second = open(&mut st, SITE);
        let asleep = open(&mut st, SITE);
        st.take_live_tab(&asleep);
        st.record_url(&asleep, &url("https://maxroll.gg/b"));
        let mut expected = vec![st.live_labels[SITE].clone(), st.live_labels[&second].clone()];
        expected.sort();
        assert_eq!(st.live_site_labels(SITE).len(), 2);

        st.config.apps.retain(|app| app.id != SITE);
        let mut labels = st.reset_site_tabs(SITE);
        labels.sort();
        assert_eq!(labels, expected);
        assert!(!st.has_tab(SITE) && !st.site_tabs.contains_key(SITE));
        assert!(st.live_labels.keys().all(|tab| site_of(tab) == "loseii"));
        assert!(st.last_urls.keys().all(|tab| site_of(tab) != SITE));
        assert!(st.inactive_since.keys().all(|tab| site_of(tab) != SITE));
        assert_eq!(st.tab_count("loseii"), 2);
    }

    #[test]
    fn retiring_webviews_for_an_edit_keeps_the_tabs() {
        let mut st = state();
        let second = open(&mut st, SITE);
        st.record_url(&second, &url("https://maxroll.gg/b"));
        assert_eq!(st.take_live_site(SITE).len(), 2);
        assert_eq!((st.tab_count(SITE), st.active_tab()), (2, second.as_str()));
        assert_eq!(st.last_urls[&second], url("https://maxroll.gg/b"));
        assert!(st.live_labels.is_empty() && st.active_label().is_none());
    }

    #[test]
    fn titles_follow_the_page_and_fall_back_to_the_address() {
        let mut st = state();
        let title = |st: &AppState| build_site_tabs(st).tabs[0].title.clone();
        let page = url("https://www.example.com/guides/");
        assert!(st.record_url(SITE, &page));
        assert!(!st.record_url(SITE, &page));
        assert_eq!(title(&st), "example.com/guides");
        assert!(!st.has_title(SITE));
        assert!(st.record_title(SITE, &page, "  My\n\u{0} guide  "));
        assert!(!st.record_title(SITE, &page, "My guide"));
        assert_eq!(title(&st), "My guide");
        assert!(st.has_title(SITE));
        // In-page navigation keeps it; another host does not.
        st.record_url(SITE, &url("https://www.example.com/guides/2"));
        assert_eq!(title(&st), "My guide");
        st.record_url(SITE, &url("https://other.example/"));
        assert_eq!(title(&st), "other.example");
        st.record_title(SITE, &url("https://other.example/"), &"x".repeat(5000));
        assert_eq!(title(&st).chars().count(), MAX_TITLE_CHARS);
        st.record_title(SITE, &url("https://other.example/"), " ");
        assert_eq!(title(&st), "other.example");
        for ignored in ["about:blank", "data:text/html,x", "file:///C:/a", "blob:https://a.b/c"] {
            assert!(!st.record_url(SITE, &url(ignored)), "{ignored}");
            assert!(!st.record_title(SITE, &url(ignored), "Fake"), "{ignored}");
        }
        assert_eq!(st.last_urls[SITE], url("https://other.example/"));
    }

    #[test]
    fn tab_labels_drop_the_website_name_and_titles_keep_it() {
        let st = state();
        let mut site = st.config.apps[0].clone();
        let mut check = |name: &str, address: &str, cases: &[(&str, &str)]| {
            site.name = name.to_owned();
            site.url = address.to_owned();
            for (title, label) in cases {
                assert_eq!(tab_label(title, &site, &url(address)), *label, "{title}");
            }
        };
        check("Neria", "https://neria.lol/", &[
            ("Dashboard | Neria", "Dashboard"),
            ("Aegir HM | Logs | Neria", "Aegir HM | Logs"),
            ("| Neria", "| Neria"),
            ("- Neria", "- Neria"),
            ("Neria", "Neria"),
            ("A|B", "A|B"),
        ]);
        check("Bible", "https://lostark.bible/", &[
            ("Statistics | lostark.bible", "Statistics"),
            ("Raid Leaderboards | lostark.bible", "Raid Leaderboards"),
            ("Classes · LostArk.Bible", "Classes"),
            ("Classes • BIBLE", "Classes"),
        ]);
        check("Guides", "https://www.maxroll.gg/lost-ark", &[
            ("Honing Calculator - Maxroll", "Honing Calculator"),
            ("Honing - Tier 4 – maxroll.gg", "Honing - Tier 4"),
            ("Honing — guides", "Honing"),
            ("Character - Something Unrelated", "Character - Something Unrelated"),
            ("Maxroll - Lost Ark builds", "Maxroll - Lost Ark builds"),
        ]);
        check("Neria", "https://neria.lol/", &[
            // These separators need no matching name.
            ("Raids • Anything", "Raids"),
            ("Raids · Anything", "Raids"),
            ("Raids — Anything", "Raids"),
            // Only the last one counts, whichever it is.
            ("Aegir • Logs • Neria", "Aegir • Logs"),
            ("Aegir | Logs · Neria", "Aegir | Logs"),
            ("Aegir · Logs | Neria", "Aegir · Logs"),
            ("Aegir • Hard — Logs", "Aegir • Hard"),
            ("Aegir — Logs - Hard", "Aegir"),
            ("• Neria", "• Neria"),
            ("· Neria", "· Neria"),
            ("— Neria", "— Neria"),
            (" • Neria", " • Neria"),
            ("Raids•Neria", "Raids•Neria"),
            ("Raids – Anything", "Raids – Anything"),
        ]);
        for name in ["LOA | Tools", "LOA • Tools", "LOA · Tools", "LOA — Tools"] {
            check(name, "https://tools.example/", &[(name, name)]);
        }
        // The page can be on another host than the configured one; both names count.
        site.url = "https://www.maxroll.gg/lost-ark".to_owned();
        assert_eq!(tab_label("Login - Other", &site, &url("https://other.example/")), "Login");
        assert_eq!(tab_label("Login - Maxroll", &site, &url("https://other.example/")), "Login");

        let mut st = state();
        let page = url("https://maxroll.gg/lost-ark/honing");
        st.record_url(SITE, &page);
        st.record_title(SITE, &page, "Honing  • Maxroll");
        let tab = &build_site_tabs(&st).tabs[0];
        assert_eq!((tab.title.as_str(), tab.label.as_str()), ("Honing • Maxroll", "Honing"));
    }

    #[test]
    fn the_rail_counts_tabs_and_shows_the_most_awake_one() {
        let mut st = state();
        let second = open(&mut st, SITE);
        st.nav_history.insert(SITE.to_owned(), (true, true));
        st.nav_history.insert(second.clone(), (true, false));
        st.loading_tabs.insert(SITE.to_owned());
        let of = |st: &AppState| {
            let rail = build_rail_state(st);
            let tab = rail.tabs.iter().find(|tab| tab.id == SITE).unwrap().clone();
            (rail, tab)
        };
        let (rail, tab) = of(&st);
        assert_eq!((rail.active_id.as_str(), rail.can_go_back, rail.can_go_forward), (SITE, true, false));
        assert_eq!((tab.tab_count, tab.status, tab.loading), (2, TabPowerStatus::Active, true));

        st.activate_tab("loseii", TabTarget::LastActive, Instant::now())
            .unwrap();
        st.power_low.extend(st.live_labels.values().cloned().collect::<Vec<_>>());
        assert_eq!(of(&st).1.status, TabPowerStatus::Suspended);
        st.take_live_site(SITE);
        let (_, tab) = of(&st);
        assert_eq!((tab.tab_count, tab.status), (2, TabPowerStatus::Hibernated));
    }
}
