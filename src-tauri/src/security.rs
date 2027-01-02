#[cfg(any(windows, test))]
use crate::config::same_https_origin;
use crate::config::AppConfigEntry;
use tauri::{
    webview::{PermissionKind, PermissionResponse},
    Url,
};

// Independent of keepAlive and scoped to the default HTTPS port.
#[cfg(any(windows, test))]
const TRUSTED_FS_ACCESS_HOSTS: &[&str] = &["neria.lol"];

#[derive(Debug, PartialEq, Eq)]
pub enum NewWindowDecision {
    AllowInAppPopup,
    RouteToApp(String),
    OpenInSystemBrowser,
    Deny,
}

fn normalize_host(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

pub fn find_app_for_url<'a>(apps: &'a [AppConfigEntry], url: &Url) -> Option<&'a AppConfigEntry> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    let target_host = normalize_host(url.host_str()?).to_ascii_lowercase();

    apps.iter().find(|entry| {
        let Ok(app_url) = entry.url.parse::<Url>() else {
            return false;
        };
        let Some(app_host) = app_url.host_str() else {
            return false;
        };
        let app_host = normalize_host(app_host).to_ascii_lowercase();
        target_host == app_host || target_host.ends_with(&format!(".{app_host}"))
    })
}

pub fn evaluate_permission_request(
    apps: &[AppConfigEntry],
    url: Option<&Url>,
    kind: PermissionKind,
) -> PermissionResponse {
    let Some(url) = url else {
        return PermissionResponse::Deny;
    };
    if url.scheme() != "https" {
        return PermissionResponse::Deny;
    }

    match kind {
        // Windows makes this decision using the native requesting URI.
        PermissionKind::FileSystemAccess => PermissionResponse::Deny,
        PermissionKind::ClipboardRead
        | PermissionKind::Notifications
        | PermissionKind::Autoplay => {
            if find_app_for_url(apps, url).is_some() {
                PermissionResponse::Default
            } else {
                PermissionResponse::Deny
            }
        }
        _ => PermissionResponse::Deny,
    }
}

#[cfg(any(windows, test))]
pub fn evaluate_file_permission(
    app: Option<&AppConfigEntry>,
    requesting_url: Option<&Url>,
    top_url: Option<&Url>,
    user_initiated: bool,
) -> PermissionResponse {
    let Some((app, (requesting, top))) = app.zip(requesting_url.zip(top_url)) else {
        return PermissionResponse::Deny;
    };
    let Ok(configured) = Url::parse(&app.url) else {
        return PermissionResponse::Deny;
    };
    let trusted = requesting.port().is_none()
        && requesting
            .host_str()
            .is_some_and(|host| TRUSTED_FS_ACCESS_HOSTS.contains(&host));
    if same_https_origin(&configured, requesting)
        && same_https_origin(&configured, top)
        && (!app.persistent_read_files.is_empty() || trusted)
        && user_initiated
    {
        // FILE_READ_WRITE gives no file path or mode. Require the browser's own consent.
        PermissionResponse::Default
    } else {
        PermissionResponse::Deny
    }
}

pub fn is_oauth_url(url: &Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let path = url.path();

    match host.as_str() {
        "accounts.google.com" | "login.microsoftonline.com" | "id.twitch.tv" => true,
        "discord.com" => path.starts_with("/oauth2") || path.starts_with("/login"),
        "steamcommunity.com" => path.starts_with("/openid") || path.starts_with("/login"),
        "github.com" => path.starts_with("/login"),
        _ => false,
    }
}

pub fn decide_new_window(
    apps: &[AppConfigEntry],
    url: &Url,
    has_explicit_size: bool,
) -> NewWindowDecision {
    if has_explicit_size && url.as_str() == "about:blank" {
        return NewWindowDecision::AllowInAppPopup;
    }

    if !is_safe_external_browser_url(url) {
        return NewWindowDecision::Deny;
    }

    if is_oauth_url(url) {
        return NewWindowDecision::AllowInAppPopup;
    }

    if url.scheme() == "https" {
        let origin = url.origin();
        let target_app = apps.iter().find(|entry| {
            entry.url.parse::<Url>().is_ok_and(|configured| {
                configured.scheme() == "https" && configured.origin() == origin
            })
        });
        if let Some(target_app) = target_app {
            return if has_explicit_size {
                NewWindowDecision::AllowInAppPopup
            } else {
                NewWindowDecision::RouteToApp(target_app.id.clone())
            };
        }
    }

    NewWindowDecision::OpenInSystemBrowser
}

pub fn is_safe_external_browser_url(url: &Url) -> bool {
    (url.scheme() == "http" || url.scheme() == "https")
        && url.host_str().is_some()
        && !url
            .as_str()
            .bytes()
            .any(|b| b == 0 || b < 0x20 || b == 0x7f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_config;

    #[test]
    fn matches_configured_apps_by_host() {
        let apps = default_config().apps;
        let cases = [
            ("https://lostark.bible/logs/abc123", Some("lostark-bible")),
            ("https://www.lostark.bible/character/foo", Some("lostark-bible")),
            ("https://sub.lostark.bible/test", Some("lostark-bible")),
            ("https://neria.lol/dashboard", Some("neria")),
            ("https://loseii.com/tools", Some("loseii")),
            ("https://www.loseii.com/tools", Some("loseii")),
            ("https://notlostark.bible/logs", None),
            ("https://discord.com/oauth2/authorize", None),
            ("about:blank", None),
        ];

        for (raw_url, expected_id) in cases {
            let url = raw_url.parse::<Url>().unwrap();
            let actual = find_app_for_url(&apps, &url).map(|a| a.id.as_str());
            assert_eq!(actual, expected_id, "URL: {raw_url}");
        }
    }

    #[test]
    fn file_permission_uses_requesting_frame_top_origin_and_explicit_consent() {
        use PermissionResponse::{Default, Deny};
        let apps = default_config().apps;
        let neria = apps.iter().find(|app| app.id == "neria").unwrap();
        let top = Url::parse(&neria.url).unwrap();
        for (request, expected) in [
            ("https://NERIA.lol:443/sync", Default),
            ("https://ads.example/frame", Deny),
            ("http://neria.lol/sync", Deny),
            ("https://evil.neria.lol/", Deny),
            ("https://www.neria.lol/", Deny),
            ("https://neria.lol:444/", Deny),
        ] {
            let request = Url::parse(request).unwrap();
            assert_eq!(
                evaluate_file_permission(Some(neria), Some(&request), Some(&top), true),
                expected
            );
            assert_eq!(
                evaluate_file_permission(Some(neria), Some(&request), Some(&top), false),
                Deny
            );
        }
        let wrong_top = Url::parse("https://ads.example/").unwrap();
        assert_eq!(
            evaluate_file_permission(Some(neria), Some(&top), Some(&wrong_top), true),
            Deny
        );
        assert_eq!(
            evaluate_file_permission(Some(neria), None, Some(&top), true),
            Deny
        );
        assert_eq!(
            evaluate_file_permission(None, Some(&top), Some(&top), true),
            Deny
        );

        let mut custom = neria.clone();
        custom.url = "https://tools.example:9443/".into();
        let top = Url::parse(&custom.url).unwrap();
        assert_eq!(
            evaluate_file_permission(Some(&custom), Some(&top), Some(&top), true),
            Deny
        );
        custom.persistent_read_files = vec![r"C:\fixtures\example.db".into()];
        assert_eq!(
            evaluate_file_permission(Some(&custom), Some(&top), Some(&top), true),
            Default
        );
        for request in [
            "https://tools.example/",
            "https://sub.tools.example:9443/",
            "https://neria.lol/",
        ] {
            assert_eq!(
                evaluate_file_permission(
                    Some(&custom),
                    Url::parse(request).ok().as_ref(),
                    Some(&top),
                    true
                ),
                Deny
            );
        }
    }

    #[test]
    fn qa_generic_permission_policy_always_denies_file_system_access() {
        let apps = default_config().apps;
        let neria = Url::parse("https://neria.lol/sync").unwrap();
        assert_eq!(
            evaluate_permission_request(&apps, Some(&neria), PermissionKind::FileSystemAccess),
            PermissionResponse::Deny
        );
    }

    #[test]
    fn permission_policy_denies_sensitive_hardware_and_untrusted_origins() {
        let apps = default_config().apps;
        let neria = Url::parse("https://neria.lol/").unwrap();
        let bible = Url::parse("https://lostark.bible/").unwrap();
        let untrusted = Url::parse("https://untrusted.example/").unwrap();

        for kind in [
            PermissionKind::Camera,
            PermissionKind::Microphone,
            PermissionKind::Geolocation,
            PermissionKind::DisplayCapture,
            PermissionKind::Midi,
            PermissionKind::Sensors,
            PermissionKind::LocalFonts,
            PermissionKind::WindowManagement,
            PermissionKind::AutomaticDownloads,
        ] {
            assert_eq!(
                evaluate_permission_request(&apps, Some(&neria), kind),
                PermissionResponse::Deny,
                "neria should be denied {kind}"
            );
            assert_eq!(
                evaluate_permission_request(&apps, Some(&bible), kind),
                PermissionResponse::Deny,
                "bible should be denied {kind}"
            );
        }

        assert_eq!(
            evaluate_permission_request(&apps, Some(&bible), PermissionKind::ClipboardRead),
            PermissionResponse::Default
        );
        assert_eq!(
            evaluate_permission_request(&apps, Some(&bible), PermissionKind::Notifications),
            PermissionResponse::Default
        );
        assert_eq!(
            evaluate_permission_request(&apps, Some(&untrusted), PermissionKind::ClipboardRead),
            PermissionResponse::Deny
        );
        assert_eq!(
            evaluate_permission_request(&apps, Some(&untrusted), PermissionKind::Notifications),
            PermissionResponse::Deny
        );
    }

    #[test]
    fn new_window_policy_routes_apps_allows_oauth_and_blocks_dangerous_schemes() {
        let apps = default_config().apps;
        let cases = [
            (
                "https://maxroll.gg/lost-ark/upgrade-calculator",
                false,
                NewWindowDecision::RouteToApp("maxroll".to_string()),
            ),
            (
                "https://discord.com/oauth2/authorize?client_id=123",
                false,
                NewWindowDecision::AllowInAppPopup,
            ),
            (
                "https://accounts.google.com/o/oauth2/v2/auth",
                true,
                NewWindowDecision::AllowInAppPopup,
            ),
            ("about:blank", true, NewWindowDecision::AllowInAppPopup),
            ("about:blank", false, NewWindowDecision::Deny),
            (
                "https://github.com/tauri-apps/tauri",
                false,
                NewWindowDecision::OpenInSystemBrowser,
            ),
            (
                "file:///C:/Windows/System32/calc.exe",
                true,
                NewWindowDecision::Deny,
            ),
            (
                "file:///C:/Windows/System32/calc.exe",
                false,
                NewWindowDecision::Deny,
            ),
            ("javascript:alert(1)", true, NewWindowDecision::Deny),
            ("ms-msdt:/id%20PCWDiagnostic", false, NewWindowDecision::Deny),
        ];

        for (raw_url, has_size, expected) in cases {
            let url = Url::parse(raw_url).unwrap();
            assert_eq!(
                decide_new_window(&apps, &url, has_size),
                expected,
                "URL: {raw_url}, has_size: {has_size}"
            );
        }
    }

    #[test]
    fn external_url_validation_allows_only_http_and_https() {
        assert!(is_safe_external_browser_url(
            &Url::parse("https://github.com/foo/bar?x=1").unwrap()
        ));
        assert!(is_safe_external_browser_url(
            &Url::parse("http://example.com").unwrap()
        ));
        assert!(!is_safe_external_browser_url(
            &Url::parse("file:///C:/Windows/System32/cmd.exe").unwrap()
        ));
        assert!(!is_safe_external_browser_url(
            &Url::parse("javascript:alert(1)").unwrap()
        ));
    }

    #[test]
    fn new_window_policy_requires_the_exact_configured_https_origin() {
        use NewWindowDecision::{AllowInAppPopup, OpenInSystemBrowser};

        let mut app = default_config().apps.remove(0);
        app.url = "https://tools.example:443/home".into();
        let mut http_app = app.clone();
        http_app.url = "http://other.example/".into();
        let mut non_https_app = app.clone();
        non_https_app.url = "blob:https://assets.example/placeholder".into();
        let apps = [app, http_app, non_https_app];
        for (raw_url, expected) in [
            ("https://tools.example/popup", AllowInAppPopup),
            ("https://tools.example:443/popup", AllowInAppPopup),
            ("https://tools.example:8443/popup", OpenInSystemBrowser),
            ("http://tools.example/popup", OpenInSystemBrowser),
            ("https://www.tools.example/popup", OpenInSystemBrowser),
            ("https://other.example/popup", OpenInSystemBrowser),
            ("http://other.example/popup", OpenInSystemBrowser),
            ("https://assets.example/popup", OpenInSystemBrowser),
            ("https://example.org/popup", OpenInSystemBrowser),
        ] {
            let url = Url::parse(raw_url).unwrap();
            assert_eq!(decide_new_window(&apps, &url, true), expected, "{raw_url}");
            if expected == OpenInSystemBrowser {
                assert_eq!(decide_new_window(&apps, &url, false), expected, "{raw_url}");
            }
        }
    }

    #[test]
    fn ipc_capabilities_are_scoped_to_their_exact_local_webviews() {
        for (label, source) in [
            ("titlebar", include_str!("../capabilities/titlebar.json")),
            ("sidebar", include_str!("../capabilities/sidebar.json")),
            ("app-editor", include_str!("../capabilities/editor.json")),
        ] {
            let capability: serde_json::Value = serde_json::from_str(source).unwrap();
            assert_eq!(capability["identifier"], label);
            assert_eq!(capability["local"], true);
            assert_eq!(capability["webviews"], serde_json::json!([label]));
            assert!(capability.get("windows").is_none());
            assert!(capability.get("remote").is_none());
        }
    }

    #[test]
    fn qa_csp_allows_blob_only_in_img_src_without_weakening_other_directives() {
        for (name, source) in [
            ("tauri.conf.json", include_str!("../tauri.conf.json")),
            (
                "tauri.loadock.conf.json",
                include_str!("../tauri.loadock.conf.json"),
            ),
        ] {
            let conf: serde_json::Value = serde_json::from_str(source).unwrap();
            let csp = conf["app"]["security"]["csp"].as_str().unwrap();
            let mut saw_img_src = false;
            for directive in csp.split(';').map(str::trim).filter(|d| !d.is_empty()) {
                let mut tokens = directive.split_whitespace();
                let key = tokens.next().unwrap();
                let values: Vec<&str> = tokens.collect();
                if key == "img-src" {
                    saw_img_src = true;
                    assert!(values.contains(&"blob:"), "{name}: img-src missing blob:");
                } else {
                    assert!(
                        !values.contains(&"blob:"),
                        "{name}: unexpected blob: in {key}"
                    );
                }
            }
            assert!(saw_img_src, "{name}: missing img-src directive");
        }
    }

    #[test]
    fn qa_decide_new_window_blocks_sized_popup_bypasses_and_malformed_schemes() {
        use NewWindowDecision::{AllowInAppPopup, Deny, OpenInSystemBrowser};

        let apps = default_config().apps;
        for (raw_url, has_size, expected) in [
            ("https://neria.lol.evil.com/popup", true, OpenInSystemBrowser),
            ("https://sub.neria.lol/popup", true, OpenInSystemBrowser),
            ("http://neria.lol/popup", true, OpenInSystemBrowser),
            ("https://neria.lol:8443/popup", true, OpenInSystemBrowser),
            ("https://neria.lol/popup", true, AllowInAppPopup),
            ("about:blank?next=https://evil.example", true, Deny),
            ("about:blank#frag", true, Deny),
            ("blob:https://neria.lol/550e8400-e29b-41d4-a716-446655440000", true, Deny),
            ("data:text/html,<script>alert(1)</script>", true, Deny),
            ("http://127.0.0.1:8080/local", true, OpenInSystemBrowser),
            ("https://discord.com/channels/123/456", true, OpenInSystemBrowser),
            ("https://discord.com/oauth2/authorize?client_id=1", true, AllowInAppPopup),
        ] {
            let url = Url::parse(raw_url).unwrap();
            assert_eq!(
                decide_new_window(&apps, &url, has_size),
                expected,
                "URL: {raw_url} (has_size={has_size})"
            );
        }
    }
}
