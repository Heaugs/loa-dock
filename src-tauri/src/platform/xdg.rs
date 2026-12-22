//! Linux logic without GTK or system calls, so its tests also run on Windows.

use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
};
use tauri::Url;

/// `xdg-open` picks the handler from the scheme, so only a full `https://` URL may reach it.
pub fn is_https_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
}

/// File name of the autostart entry: `LOA Dock` becomes `loa-dock.desktop`.
pub fn autostart_file_name(brand: &str) -> String {
    format!("{}.desktop", brand.to_ascii_lowercase().replace(' ', "-"))
}

/// `$XDG_CONFIG_HOME/autostart`, or `~/.config/autostart`. The specification says to ignore
/// relative values.
pub fn autostart_dir(config_home: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let absolute = |value: Option<&OsStr>| {
        value
            .filter(|value| value.as_encoded_bytes().starts_with(b"/"))
            .map(PathBuf::from)
    };
    absolute(config_home)
        .or_else(|| Some(absolute(home)?.join(".config")))
        .map(|dir| dir.join("autostart"))
}

/// Autostart entry that runs `executable` without arguments. Nothing passes through a shell.
pub fn autostart_entry(brand: &str, executable: &str) -> Result<String, &'static str> {
    if !executable.starts_with('/')
        || executable.contains('=')
        || executable.contains(char::is_control)
    {
        return Err("The executable path cannot be used for autostart.");
    }
    // Two layers from the Desktop Entry specification: quoting inside Exec, then the escaping
    // that applies to every string value. `%%` is a literal percent sign.
    let mut exec = String::with_capacity(executable.len() + 2);
    for c in executable.chars() {
        match c {
            '"' | '`' | '$' => {
                exec.push_str(r"\\");
                exec.push(c);
            }
            '\\' => exec.push_str(r"\\\\"),
            '%' => exec.push_str("%%"),
            _ => exec.push(c),
        }
    }
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName={brand}\nExec=\"{exec}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    ))
}

/// Changes that hide the AppImage's bundled libraries and settings from a child process.
/// `None` removes the variable.
pub fn host_environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    app_dir: &str,
) -> Vec<(OsString, Option<OsString>)> {
    // Set by the AppImage runtime and its GTK start script.
    const OWN: &[&str] = &["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME"];
    let app_dir = app_dir.trim_end_matches('/');
    let bundled = |entry: &str| {
        entry
            .strip_prefix(app_dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let mut changes = Vec::new();
    for (name, value) in vars {
        if name.to_str().is_some_and(|name| OWN.contains(&name)) {
            changes.push((name, None));
            continue;
        }
        let Some(text) = value.to_str().filter(|text| text.split(':').any(bundled)) else {
            continue;
        };
        let kept: Vec<&str> = text
            .split(':')
            .filter(|entry| !entry.is_empty() && !bundled(entry))
            .collect();
        let kept = (!kept.is_empty()).then(|| kept.join(":").into());
        changes.push((name, kept));
    }
    changes
}

/// Windows virtual-key code for a GDK key, as `resolve_shortcut` expects.
/// `keycode` finds the digit row on layouts where it types other characters.
pub fn virtual_key(keyval: u32, keycode: u16) -> Option<u32> {
    Some(match keyval {
        0x30..=0x39 => keyval,
        0x41..=0x5a => keyval,
        0x61..=0x7a => keyval - 0x20,
        0x2b | 0x3d => 0xBB,     // + =
        0x2d => 0xBD,            // -
        0xffab => 0x6B,          // Keypad +
        0xffad => 0x6D,          // Keypad -
        0xffb0 => 0x60,          // Keypad 0
        0xff09 | 0xfe20 => 0x09, // Tab, Shift+Tab
        0xff50 => 0x24,          // Home
        0xff51 => 0x25,          // Left
        0xff53 => 0x27,          // Right
        0xffc2 => 0x74,          // F5
        _ => match keycode {
            10..=18 => 0x31 + u32::from(keycode - 10),
            19 => 0x30,
            _ => return None,
        },
    })
}

/// Window edge under the pointer as a `GdkWindowEdge` and its cursor name.
pub fn resize_edge(x: i32, y: i32, width: i32, height: i32) -> Option<(i32, &'static str)> {
    const BORDER: i32 = 5;
    let (left, right) = (x < BORDER, x >= width - BORDER);
    let (top, bottom) = (y < BORDER, y >= height - BORDER);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => (0, "nw-resize"),
        (_, true, true, _) => (2, "ne-resize"),
        (true, _, _, true) => (5, "sw-resize"),
        (_, true, _, true) => (7, "se-resize"),
        (_, _, true, _) => (1, "n-resize"),
        (true, _, _, _) => (3, "w-resize"),
        (_, true, _, _) => (4, "e-resize"),
        (_, _, _, true) => (6, "s-resize"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_urls_reach_xdg_open() {
        let allowed = |url: &str| is_https_url(&Url::parse(url).unwrap());
        assert!(allowed("https://discord.com/channels/1/2"));
        assert!(allowed("https://example.com/?q=$(id);`id`&x='\""));
        for url in [
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:a@example.com",
            "https://user:secret@example.com/",
            "https://user@example.com/",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }

    #[test]
    fn autostart_folder_follows_the_xdg_rules() {
        let dir = |config: Option<&str>, home: Option<&str>| {
            autostart_dir(config.map(OsStr::new), home.map(OsStr::new))
        };
        assert_eq!(
            dir(Some("/cfg"), Some("/home/test")),
            Some(PathBuf::from("/cfg/autostart"))
        );
        for ignored in [None, Some(""), Some("relative"), Some("../cfg")] {
            assert_eq!(
                dir(ignored, Some("/home/test")),
                Some(PathBuf::from("/home/test/.config/autostart"))
            );
        }
        assert_eq!(dir(None, None), None);
        assert_eq!(dir(Some("cfg"), Some("home")), None);
        assert_eq!(autostart_file_name("LOA Dock"), "loa-dock.desktop");
        assert_eq!(autostart_file_name("Arkesia"), "arkesia.desktop");
    }

    #[test]
    fn autostart_entry_is_a_valid_desktop_file() {
        assert_eq!(
            autostart_entry(
                "LOA Dock",
                "/home/test/My Apps/LOA-Dock_1.1.1_amd64.AppImage"
            )
            .unwrap(),
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=LOA Dock\n\
             Exec=\"/home/test/My Apps/LOA-Dock_1.1.1_amd64.AppImage\"\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n"
        );
    }

    /// Reads `Exec` back the way a desktop does: string escapes, then quoting, then field codes.
    fn parse_exec(entry: &str) -> String {
        let value = entry
            .lines()
            .find_map(|line| line.strip_prefix("Exec="))
            .unwrap();
        let unescape = |text: &str| {
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                out.push(if c == '\\' { chars.next().unwrap() } else { c });
            }
            out
        };
        let quoted = value.replace(r"\\", "\u{1}");
        assert!(!quoted.contains('\\'), "invalid string escape in {value}");
        let quoted = quoted.replace('\u{1}', "\\");
        let inner = quoted.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
        // Reserved characters must be escaped inside the quotes.
        let mut escaped = false;
        for c in inner.chars() {
            assert!(escaped || !matches!(c, '"' | '`' | '$'), "unescaped {c}");
            escaped = !escaped && c == '\\';
        }
        let unquoted = unescape(inner);
        assert!(!unquoted.replace("%%", "").contains('%'), "field code left");
        unquoted.replace("%%", "%")
    }

    #[test]
    fn autostart_exec_escapes_every_special_character() {
        for path in [
            "/opt/loa-dock",
            "/home/test/a b/x",
            r#"/home/test/a"b/x"#,
            "/home/test/$(touch pwned)/`id`/$HOME",
            r"/home/test/back\slash\\x",
            "/home/test/100%/%f %U/x",
            "/home/test/a;b&c|d>e'f#g*?~/x",
            "/home/test/ação/日本",
        ] {
            let entry = autostart_entry("LOA Dock", path).unwrap();
            assert_eq!(entry.lines().count(), 6, "{path}");
            assert_eq!(parse_exec(&entry), path);
        }
        assert!(autostart_entry("LOA Dock", "/a$b")
            .unwrap()
            .contains(r#"Exec="/a\\$b""#));
        assert!(autostart_entry("LOA Dock", r"/a\b")
            .unwrap()
            .contains(r#"Exec="/a\\\\b""#));
    }

    #[test]
    fn autostart_rejects_paths_that_could_add_lines_or_are_not_absolute() {
        for path in [
            "",
            "loa-dock",
            "./loa-dock",
            "/x\nExec=/bin/sh",
            "/x\rHidden=true",
            "/x\0",
            "/x\t",
            "/A=b/x",
        ] {
            assert!(autostart_entry("LOA Dock", path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn child_processes_do_not_inherit_the_appimage_environment() {
        let vars = [
            ("APPDIR", "/tmp/.mount_LOA"),
            ("APPIMAGE", "/home/test/LOA.AppImage"),
            ("GTK_THEME", "Adwaita:dark"),
            ("GTK_PATH", "/tmp/.mount_LOA/usr/lib/gtk-3.0"),
            ("XDG_DATA_DIRS", "/tmp/.mount_LOA/usr/share:/usr/share:"),
            ("PATH", "/usr/bin:/bin"),
            ("OTHER", "/tmp/.mount_LOA2/x"),
            ("HOME", "/home/test"),
        ];
        let changes = host_environment(
            vars.map(|(name, value)| (name.into(), value.into())),
            "/tmp/.mount_LOA/",
        );
        assert_eq!(
            changes,
            [
                ("APPDIR", None),
                ("APPIMAGE", None),
                ("GTK_THEME", None),
                ("GTK_PATH", None),
                ("XDG_DATA_DIRS", Some("/usr/share")),
            ]
            .map(|(name, value)| (name.into(), value.map(OsString::from)))
        );
    }

    #[test]
    fn gdk_keys_map_to_the_shortcuts_windows_uses() {
        use crate::hibernation::{resolve_shortcut, ShortcutAction};

        let ctrl = |keyval, keycode| {
            resolve_shortcut(9, virtual_key(keyval, keycode)?, true, false, false)
        };
        assert_eq!(ctrl(0x31, 10), Some(ShortcutAction::SwitchIndex(0)));
        // AZERTY types `&` with the first digit key.
        assert_eq!(ctrl(0x26, 10), Some(ShortcutAction::SwitchIndex(0)));
        assert_eq!(ctrl(0x72, 27), Some(ShortcutAction::Reload));
        assert_eq!(ctrl(0x52, 27), Some(ShortcutAction::Reload));
        assert_eq!(
            resolve_shortcut(9, virtual_key(0xfe20, 23).unwrap(), true, false, true),
            Some(ShortcutAction::CycleTab { forward: false })
        );
        for (keyval, action) in [
            (0xff51, ShortcutAction::GoBack),
            (0xff53, ShortcutAction::GoForward),
            (0xff50, ShortcutAction::ResetHome),
        ] {
            let vk = virtual_key(keyval, 100).unwrap();
            assert_eq!(resolve_shortcut(9, vk, false, true, false), Some(action));
        }
        assert_eq!(virtual_key(0x30, 19), Some(0x30));
        assert_eq!(virtual_key(0xe0, 19), Some(0x30));
        assert_eq!(virtual_key(0xffe3, 37), None);
    }

    #[test]
    fn resize_edges_cover_the_border_only() {
        let edge = |x, y| resize_edge(x, y, 800, 600).map(|(edge, _)| edge);
        assert_eq!(edge(0, 0), Some(0));
        assert_eq!(edge(400, 4), Some(1));
        assert_eq!(edge(799, 0), Some(2));
        assert_eq!(edge(0, 300), Some(3));
        assert_eq!(edge(795, 300), Some(4));
        assert_eq!(edge(4, 599), Some(5));
        assert_eq!(edge(400, 595), Some(6));
        assert_eq!(edge(799, 599), Some(7));
        for (x, y) in [(5, 5), (400, 300), (794, 594)] {
            assert_eq!(edge(x, y), None);
        }
    }
}
