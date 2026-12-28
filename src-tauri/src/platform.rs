#[cfg(windows)]
use crate::{
    config::{sanitize_zoom, ZoomStep, DEFAULT_ZOOM},
    hibernation::{resolve_shortcut, ShortcutAction},
    logging::log_warn,
    security::is_safe_external_browser_url,
};
#[cfg(windows)]
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
#[cfg(windows)]
use tauri::{AppHandle, Url, Webview, Window};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(any(target_os = "linux", test))]
mod xdg;

#[cfg(windows)]
mod persistent;
#[cfg(windows)]
pub use persistent::{
    clear_file_permission, has_encounters_db, is_regular_read_file,
    start_app_webview,
};

#[cfg(windows)]
use webview2_com::{
    AcceleratorKeyPressedEventHandler, HistoryChangedEventHandler,
    Microsoft::Web::WebView2::Win32::{
        ICoreWebView2ProcessFailedEventArgs2, ICoreWebView2_19, ICoreWebView2_3, ICoreWebView2_8,
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
        COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
    },
    ProcessFailedEventHandler, TrySuspendCompletedHandler, ZoomFactorChangedEventHandler,
};
#[cfg(windows)]
use windows_core::{Interface, BOOL};

#[derive(Debug, PartialEq, Eq)]
struct Hotkey {
    modifiers: u32,
    key: u32,
}

fn parse_hotkey(value: &str) -> Result<Option<Hotkey>, &'static str> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }

    let value = value.to_ascii_uppercase();
    let mut parts = value.split('+').map(str::trim);
    let key = parts.next_back().unwrap_or_default();
    let mut modifiers = 0;
    for part in parts {
        let flag = match part {
            "ALT" => 0x0001,
            "CTRL" => 0x0002,
            "SHIFT" => 0x0004,
            "WIN" => 0x0008,
            _ => return Err("expected Ctrl, Alt, Shift or Win before the key"),
        };
        if modifiers & flag != 0 {
            return Err("duplicate modifier");
        }
        modifiers |= flag;
    }
    if modifiers == 0 {
        return Err("at least one modifier is required");
    }

    let key = match key.as_bytes() {
        [key @ (b'A'..=b'Z' | b'0'..=b'9')] => u32::from(*key),
        [b'F', key @ b'1'..=b'9'] => 0x70 + u32::from(*key - b'1'),
        [b'F', b'1', key @ b'0'..=b'2'] => 0x79 + u32::from(*key - b'0'),
        b"SPACE" => 0x20,
        b"TAB" => 0x09,
        b"`" | b"~" => 0xC0,
        _ => return Err("unsupported key"),
    };
    Ok(Some(Hotkey { modifiers, key }))
}

pub fn validate_global_hotkey(value: Option<&str>) -> Result<Option<String>, &'static str> {
    let value = value.unwrap_or_default().trim();
    Ok(parse_hotkey(value)?.map(|_| value.to_owned()))
}

#[cfg(any(windows, test))]
fn quote_startup_executable(path: &str) -> Result<String, &'static str> {
    let invalid = "The executable path cannot be used for Windows startup.";
    let path = match path.strip_prefix(r"\\?\") {
        Some(path) => match path.strip_prefix(r"UNC\") {
            Some(unc) => format!(r"\\{unc}"),
            None => path.to_owned(),
        },
        None => path.to_owned(),
    };
    let drive_path = matches!(
        path.as_bytes(),
        [b'A'..=b'Z' | b'a'..=b'z', b':', b'\\', ..]
    );
    let unc_path = path.strip_prefix(r"\\").is_some_and(|unc| {
        let mut parts = unc.splitn(3, '\\');
        matches!(parts.next(), Some(server) if !matches!(server, "" | "." | "?"))
            && parts.next().is_some_and(|share| !share.is_empty())
            && parts.next().is_some_and(|file| !file.is_empty())
    });
    let body = if drive_path { &path[2..] } else { &path };
    if !(drive_path || unc_path)
        || path.ends_with('\\')
        || body
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | ':' | '<' | '>' | '|' | '?' | '*' | '/'))
        || body.split('\\').any(|part| part.ends_with(['.', ' ']))
    {
        return Err(invalid);
    }
    Ok(format!("\"{path}\""))
}

#[cfg(any(windows, test))]
fn startup_command_matches(data: &[u16], command: &str) -> bool {
    data.iter().copied().eq(command.encode_utf16().chain([0]))
}

#[cfg(windows)]
pub mod startup_registry {
    use super::{quote_startup_executable, startup_command_matches, to_wide_null};
    use std::{ffi::c_void, io, mem::size_of_val, ptr::null_mut};

    type Hkey = *mut c_void;
    const HKCU: Hkey = 0x8000_0001_u32 as i32 as isize as Hkey;
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_MORE_DATA: i32 = 234;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: Hkey,
            subkey: *const u16,
            options: u32,
            access: u32,
            result: *mut Hkey,
        ) -> i32;
        fn RegQueryValueExW(
            key: Hkey,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            bytes: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            key: Hkey,
            name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            bytes: u32,
        ) -> i32;
        fn RegDeleteValueW(key: Hkey, name: *const u16) -> i32;
        fn RegCloseKey(key: Hkey) -> i32;
    }

    struct RunKey(Hkey);

    impl RunKey {
        fn open(access: u32) -> io::Result<Option<Self>> {
            let mut key = null_mut();
            match unsafe {
                RegOpenKeyExW(HKCU, to_wide_null(RUN_KEY).as_ptr(), 0, access, &mut key)
            } {
                0 => Ok(Some(Self(key))),
                ERROR_FILE_NOT_FOUND => Ok(None),
                error => Err(io::Error::from_raw_os_error(error)),
            }
        }
    }

    impl Drop for RunKey {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn current_command() -> io::Result<String> {
        let path = std::env::current_exe()?;
        path.to_str()
            .ok_or("The executable path is not valid Unicode.")
            .and_then(quote_startup_executable)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
    }

    pub fn is_enabled(brand: &str) -> io::Result<bool> {
        let Some(key) = RunKey::open(KEY_QUERY_VALUE)? else {
            return Ok(false);
        };
        let command = current_command()?;
        let mut data = vec![0_u16; command.encode_utf16().count() + 1];
        let mut bytes = size_of_val(data.as_slice()) as u32;
        let mut kind = 0;
        let name = to_wide_null(brand);
        // The Run value can only confirm the command. Task Manager may retain a separate disablement.
        match unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null_mut(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        } {
            0 => Ok(kind == REG_SZ
                && bytes as usize == size_of_val(data.as_slice())
                && startup_command_matches(&data, &command)),
            ERROR_FILE_NOT_FOUND | ERROR_MORE_DATA => Ok(false),
            error => Err(io::Error::from_raw_os_error(error)),
        }
    }

    pub fn set_enabled(brand: &str, enabled: bool) -> io::Result<()> {
        let Some(key) = RunKey::open(KEY_SET_VALUE)? else {
            return if enabled {
                Err(io::Error::from_raw_os_error(ERROR_FILE_NOT_FOUND))
            } else {
                Ok(())
            };
        };
        let name = to_wide_null(brand);
        let result = if enabled {
            let command = to_wide_null(&current_command()?);
            unsafe {
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    size_of_val(command.as_slice()) as u32,
                )
            }
        } else {
            match unsafe { RegDeleteValueW(key.0, name.as_ptr()) } {
                ERROR_FILE_NOT_FOUND => 0,
                result => result,
            }
        };
        match result {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error)),
        }
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;

    #[test]
    fn hotkey_accepts_documented_keys_and_case_insensitive_modifiers() {
        for (value, modifiers, key) in [
            ("Ctrl+Shift+L", 0x06, 0x4C),
            (" alt + cTrl + WIN + 0 ", 0x0B, 0x30),
            ("Ctrl+9", 0x02, 0x39),
            ("Win+F1", 0x08, 0x70),
            ("Alt+F9", 0x01, 0x78),
            ("Alt+F10", 0x01, 0x79),
            ("Alt+F12", 0x01, 0x7B),
            ("Shift+Space", 0x04, 0x20),
            ("Ctrl+Tab", 0x02, 0x09),
            ("Ctrl+`", 0x02, 0xC0),
            ("Ctrl+Shift+~", 0x06, 0xC0),
        ] {
            assert_eq!(
                parse_hotkey(value),
                Ok(Some(Hotkey { modifiers, key })),
                "{value}"
            );
        }
    }

    #[test]
    fn hotkey_accepts_disabled_and_rejects_malformed_combinations() {
        for disabled in ["", "   ", "none", " None "] {
            assert_eq!(parse_hotkey(disabled), Ok(None));
        }
        for invalid in [
            "A",
            "F1",
            "Ctrl",
            "Ctrl+Shift",
            "Ctrl+F0",
            "Ctrl+F13",
            "Ctrl+F01",
            "Ctrl+Escape",
            "Control+L",
            "Ctrl+ctrl+L",
            "Shift+Alt+shift+L",
            "Ctrl+L+K",
            "L+Ctrl",
            "Ctrl+",
            "+Ctrl+L",
            "Ctrl++L",
            "Ctrl+L+",
            "Ctrl+Ł",
            "Ctrl+None",
        ] {
            assert!(parse_hotkey(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn qa_hotkey_handles_all_four_modifiers_and_rejects_control_chars() {
        assert_eq!(
            parse_hotkey("Ctrl+Alt+Shift+Win+F12"),
            Ok(Some(Hotkey {
                modifiers: 0x0F,
                key: 0x7B,
            }))
        );
        for invalid in ["Ctrl+\0", "Ctrl+L\0", "Ctrl+ ", "\tCtrl+\n", "Win+Alt+Shift+Ctrl"] {
            assert!(parse_hotkey(invalid).is_err(), "{invalid:?}");
        }
    }
}

#[cfg(test)]
mod startup_command_tests {
    use super::*;

    #[test]
    fn startup_command_quotes_paths_and_strips_verbatim_prefixes() {
        for (path, clean) in [
            (
                r"C:\Program Files\LOA Dock\loa-dock.exe",
                r"C:\Program Files\LOA Dock\loa-dock.exe",
            ),
            (r"\\?\D:\Tools\Arkesia.exe", r"D:\Tools\Arkesia.exe"),
            (
                r"\\?\UNC\server\shared apps\Arkesia.exe",
                r"\\server\shared apps\Arkesia.exe",
            ),
            (
                r"\\server\shared apps\LOA Dock.exe",
                r"\\server\shared apps\LOA Dock.exe",
            ),
        ] {
            assert_eq!(
                quote_startup_executable(path).unwrap(),
                format!("\"{clean}\"")
            );
        }
    }

    #[test]
    fn startup_command_rejects_unsafe_paths() {
        for path in [
            "",
            " ",
            r"\\?\",
            r"arkesia.exe",
            r"C:arkesia.exe",
            r"C:\",
            r"\\.\pipe\arkesia.exe",
            r"\\server\share",
            r#"C:\a"b.exe"#,
            "C:\\a\0b.exe",
            "C:\\a\nb.exe",
            "C:\\a\rb.exe",
            "C:\\a\tb.exe",
            "C:\\a\u{007f}b.exe",
            r"C:\a?.exe",
            r"C:\a.exe:stream",
            r"C:\a.exe ",
        ] {
            assert!(quote_startup_executable(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn startup_command_matches_only_the_quoted_executable() {
        let path = r"C:\Program Files\LOA Dock\loa-dock.exe";
        let command = quote_startup_executable(path).unwrap();
        let valid: Vec<u16> = command.encode_utf16().chain([0]).collect();
        assert!(startup_command_matches(&valid, &command));
        assert!(!startup_command_matches(
            &valid[..valid.len() - 1],
            &command
        ));
        for other in [
            path.to_owned(),
            format!("{command} --argument"),
            command.replace("loa-dock.exe", "arkesia.exe"),
            format!("{command}\0extra"),
        ] {
            let data: Vec<u16> = other.encode_utf16().chain([0]).collect();
            assert!(!startup_command_matches(&data, &command), "{other:?}");
        }
    }

    #[test]
    fn qa_startup_command_rejects_device_namespaces_slashes_and_extra_nuls() {
        for unsafe_path in [
            r"\\?\GlobalRoot\Device\HarddiskVolume1\loa-dock.exe",
            r"\\.\PhysicalDrive0",
            r"\\?\CON",
            "C:/Program Files/LOA Dock/loa-dock.exe",
            r"C:\Program Files\LOA Dock\loa-dock.exe.",
            r#"\\server\share\a"b.exe"#,
        ] {
            assert!(quote_startup_executable(unsafe_path).is_err(), "{unsafe_path:?}");
        }

        let command = quote_startup_executable(r"C:\Tools\loa-dock.exe").unwrap();
        let double_nul: Vec<u16> = command.encode_utf16().chain([0, 0]).collect();
        assert!(!startup_command_matches(&double_nul, &command));
    }
}

#[cfg(windows)]
mod global_hotkey {
    use super::parse_hotkey;
    use std::{
        ffi::c_void,
        io,
        ptr::{null, null_mut},
        sync::mpsc,
        thread::{self, JoinHandle},
    };
    use tauri::AppHandle;

    type Hwnd = *mut c_void;
    const HWND_MESSAGE: Hwnd = -3isize as Hwnd;
    const MOD_NOREPEAT: u32 = 0x4000;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_QUIT: u32 = 0x0012;
    const HOTKEY_ID: i32 = 1;
    const ERROR_HOTKEY_ALREADY_REGISTERED: i32 = 1409;

    #[repr(C)]
    #[derive(Default)]
    struct Message {
        window: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: *mut c_void,
            param: *mut c_void,
        ) -> Hwnd;
        fn RegisterHotKey(window: Hwnd, id: i32, modifiers: u32, key: u32) -> i32;
        fn UnregisterHotKey(window: Hwnd, id: i32) -> i32;
        fn GetMessageW(message: *mut Message, window: Hwnd, min: u32, max: u32) -> i32;
        fn PostThreadMessageW(id: u32, message: u32, wparam: usize, lparam: isize) -> i32;
        fn DestroyWindow(window: Hwnd) -> i32;
    }

    pub struct GlobalHotkey {
        thread_id: u32,
        thread: JoinHandle<()>,
    }

    impl GlobalHotkey {
        pub fn start(
            app: AppHandle,
            value: Option<&str>,
            on_hotkey: fn(&AppHandle),
        ) -> Result<Option<Self>, String> {
            let Some(hotkey) = parse_hotkey(value.unwrap_or_default())
                .map_err(|error| format!("Invalid global hotkey: {error}."))?
            else {
                return Ok(None);
            };
            let (ready_tx, ready) = mpsc::channel();
            let thread = thread::Builder::new()
                .name("global-hotkey".into())
                .spawn(move || unsafe {
                    let class = super::to_wide_null("STATIC");
                    let window = CreateWindowExW(
                        0,
                        class.as_ptr(),
                        null(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    );
                    if window.is_null() {
                        let _ = ready_tx.send(Err(format!(
                            "Could not create global hotkey window: {}",
                            io::Error::last_os_error()
                        )));
                        return;
                    }
                    if RegisterHotKey(
                        window,
                        HOTKEY_ID,
                        hotkey.modifiers | MOD_NOREPEAT,
                        hotkey.key,
                    ) == 0
                    {
                        let error = io::Error::last_os_error();
                        let warning =
                            if error.raw_os_error() == Some(ERROR_HOTKEY_ALREADY_REGISTERED) {
                                "Global hotkey is already in use.".to_owned()
                            } else {
                                format!("Could not register global hotkey: {error}")
                            };
                        let _ = ready_tx.send(Err(warning));
                    } else {
                        if ready_tx.send(Ok(GetCurrentThreadId())).is_ok() {
                            let mut message = Message::default();
                            // No message filter: it would also hold back the WM_QUIT that `stop` posts.
                            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                                if message.message == WM_HOTKEY
                                    && message.window == window
                                    && message.wparam == HOTKEY_ID as usize
                                {
                                    // Keep UI dispatch off this thread so it can always be joined.
                                    let app = app.clone();
                                    tauri::async_runtime::spawn(async move { on_hotkey(&app) });
                                }
                            }
                        }
                        let _ = UnregisterHotKey(window, HOTKEY_ID);
                    }
                    let _ = DestroyWindow(window);
                })
                .map_err(|error| format!("Could not start global hotkey thread: {error}"))?;
            match ready
                .recv()
                .map_err(|error| format!("Global hotkey thread exited: {error}"))
                .and_then(|result| result)
            {
                Ok(thread_id) => Ok(Some(Self { thread_id, thread })),
                Err(error) => {
                    let _ = thread.join();
                    Err(error)
                }
            }
        }

        pub fn stop(self) -> Result<(), (Self, io::Error)> {
            // Creating the message-only window guarantees the queue exists before this post.
            if !self.thread.is_finished()
                && unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } == 0
            {
                let error = io::Error::last_os_error();
                if !self.thread.is_finished() {
                    return Err((self, error));
                }
            }
            let _ = self.thread.join();
            Ok(())
        }
    }
}

#[cfg(windows)]
pub use global_hotkey::GlobalHotkey;

#[derive(Clone, Copy)]
pub enum NavAction {
    Back,
    Forward,
    Reload,
}

#[cfg(windows)]
pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) mod winhttp {
    use super::to_wide_null;
    use std::{ffi::c_void, ptr::null};
    use tauri::Url;

    type HInternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
    pub(crate) const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    pub(crate) const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    pub(crate) const WINHTTP_QUERY_LOCATION: u32 = 33;
    pub(crate) const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            psz_agent_w: *const u16,
            dw_access_type: u32,
            psz_proxy_w: *const u16,
            psz_proxy_bypass_w: *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            h_internet: HInternet,
            n_resolve_timeout: i32,
            n_connect_timeout: i32,
            n_send_timeout: i32,
            n_receive_timeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            h_session: HInternet,
            pswz_server_name: *const u16,
            n_server_port: u16,
            dw_reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            h_connect: HInternet,
            pwsz_verb: *const u16,
            pwsz_object_name: *const u16,
            pwsz_version: *const u16,
            pwsz_referrer: *const u16,
            ppwsz_accept_types: *const *const u16,
            dw_flags: u32,
        ) -> HInternet;
        fn WinHttpSetOption(
            h_internet: HInternet,
            dw_option: u32,
            lp_buffer: *const c_void,
            dw_buffer_length: u32,
        ) -> i32;
        pub(crate) fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;
        pub(crate) fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        pub(crate) fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut c_void)
            -> i32;
        pub(crate) fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        pub(crate) fn WinHttpQueryDataAvailable(
            h_request: HInternet,
            lpdw_number_of_bytes: *mut u32,
        ) -> i32;
        pub(crate) fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    pub(crate) struct Handle(HInternet);

    impl Handle {
        pub(crate) fn raw(&self) -> HInternet {
            self.0
        }

        pub(crate) fn open(
            user_agent: &str,
            [resolve, connect, send, receive]: [i32; 4],
        ) -> Result<Self, String> {
            let user_agent = to_wide_null(user_agent);
            let session = Self(unsafe {
                WinHttpOpen(
                    user_agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    null(),
                    null(),
                    0,
                )
            });
            if session.0.is_null() {
                return Err("Could not open HTTP session.".to_string());
            }
            if unsafe { WinHttpSetTimeouts(session.0, resolve, connect, send, receive) } == 0 {
                return Err("Could not set HTTP timeouts.".to_string());
            }
            Ok(session)
        }

        pub(crate) fn get(&self, url: &Url) -> Result<(Self, Self), String> {
            let host = to_wide_null(url.host_str().ok_or("Missing host in URL.")?);
            let port = url.port_or_known_default().unwrap_or(443);
            let connect = Self(unsafe { WinHttpConnect(self.0, host.as_ptr(), port, 0) });
            if connect.0.is_null() {
                return Err("Could not connect to host.".to_string());
            }

            let mut path = url.path().to_string();
            if path.is_empty() {
                path.push('/');
            }
            if let Some(query) = url.query() {
                path.push('?');
                path.push_str(query);
            }
            let path = to_wide_null(&path);
            let verb = to_wide_null("GET");
            let flags = if url.scheme() == "https" {
                WINHTTP_FLAG_SECURE
            } else {
                0
            };
            let request = Self(unsafe {
                WinHttpOpenRequest(
                    connect.0,
                    verb.as_ptr(),
                    path.as_ptr(),
                    null(),
                    null(),
                    null(),
                    flags,
                )
            });
            if request.0.is_null() {
                return Err("Could not create HTTP request.".to_string());
            }
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            if unsafe {
                WinHttpSetOption(
                    request.0,
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    (&never as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            } == 0
            {
                return Err("Could not disable automatic HTTP redirects.".to_string());
            }
            Ok((connect, request))
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
}

#[cfg(windows)]
struct SendHandle(*mut std::ffi::c_void);
#[cfg(windows)]
unsafe impl Send for SendHandle {}

#[cfg(windows)]
pub struct SingleInstanceGuard {
    mutex: *mut std::ffi::c_void,
    wake_event: *mut std::ffi::c_void,
    stop: Arc<AtomicBool>,
}

#[cfg(windows)]
pub struct SingleInstanceWake {
    event: SendHandle,
    stop: Arc<AtomicBool>,
}

#[cfg(windows)]
impl SingleInstanceWake {
    pub fn start<F>(self, app: AppHandle, on_wake: F)
    where
        F: Fn(&AppHandle) + Send + Sync + 'static,
    {
        if self.event.0.is_null() {
            return;
        }
        const INFINITE: u32 = 0xFFFF_FFFF;
        const WAIT_OBJECT_0: u32 = 0;

        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(h_handle: *mut std::ffi::c_void, dw_milliseconds: u32) -> u32;
            fn CloseHandle(hobject: *mut std::ffi::c_void) -> i32;
        }

        let cb = Arc::new(on_wake);
        std::thread::spawn(move || {
            let h = self.event;
            let stop = self.stop;
            loop {
                let res = unsafe { WaitForSingleObject(h.0, INFINITE) };
                if stop.load(Ordering::Acquire) || res != WAIT_OBJECT_0 {
                    break;
                }
                let app_clone = app.clone();
                let cb_clone = Arc::clone(&cb);
                tauri::async_runtime::spawn(async move {
                    cb_clone(&app_clone);
                });
            }
            unsafe {
                let _ = CloseHandle(h.0);
            }
        });
    }
}

#[cfg(windows)]
impl SingleInstanceGuard {
    pub fn take_wake_listener(&self) -> Option<SingleInstanceWake> {
        if self.wake_event.is_null() {
            return None;
        }
        const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
        #[link(name = "kernel32")]
        extern "system" {
            fn DuplicateHandle(
                h_source_process: *mut std::ffi::c_void,
                h_source_handle: *mut std::ffi::c_void,
                h_target_process: *mut std::ffi::c_void,
                lp_target_handle: *mut *mut std::ffi::c_void,
                dw_desired_access: u32,
                b_inherit_handle: i32,
                dw_options: u32,
            ) -> i32;
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
        }

        let mut dup: *mut std::ffi::c_void = std::ptr::null_mut();
        let ok = unsafe {
            let proc = GetCurrentProcess();
            DuplicateHandle(
                proc,
                self.wake_event,
                proc,
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) != 0
        };
        if !ok || dup.is_null() {
            return None;
        }
        Some(SingleInstanceWake {
            event: SendHandle(dup),
            stop: Arc::clone(&self.stop),
        })
    }
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetEvent(h_event: *mut std::ffi::c_void) -> i32;
            fn CloseHandle(hobject: *mut std::ffi::c_void) -> i32;
        }
        self.stop.store(true, Ordering::Release);
        if !self.wake_event.is_null() {
            unsafe {
                let _ = SetEvent(self.wake_event);
                let _ = CloseHandle(self.wake_event);
            }
        }
        if !self.mutex.is_null() {
            unsafe {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

#[cfg(windows)]
fn wake_event_name(mutex_name: &str) -> String {
    format!("{mutex_name}_WakeEvent")
}

#[cfg(windows)]
pub fn acquire_single_instance(mutex_name: &str, _window_title: &str) -> Option<SingleInstanceGuard> {
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const EVENT_MODIFY_STATE: u32 = 0x0002;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lpmutexattributes: *mut std::ffi::c_void,
            binitialowner: i32,
            lpname: *const u16,
        ) -> *mut std::ffi::c_void;
        fn CreateEventW(
            lp_event_attributes: *mut std::ffi::c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn OpenEventW(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            lp_name: *const u16,
        ) -> *mut std::ffi::c_void;
        fn SetEvent(h_event: *mut std::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
        fn CloseHandle(hobject: *mut std::ffi::c_void) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
    }

    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    let name = to_wide_null(mutex_name);
    let wake_name = to_wide_null(&wake_event_name(mutex_name));
    unsafe {
        let handle = CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr());
        if handle.is_null() {
            return Some(SingleInstanceGuard {
                mutex: std::ptr::null_mut(),
                wake_event: std::ptr::null_mut(),
                stop: Arc::new(AtomicBool::new(false)),
            });
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Grant foreground activation rights before waking the primary instance so Windows
            // brings the restored window straight to the front (e.g. from a pinned taskbar click).
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let ev = OpenEventW(EVENT_MODIFY_STATE, 0, wake_name.as_ptr());
            if !ev.is_null() {
                let _ = SetEvent(ev);
                let _ = CloseHandle(ev);
            }
            let _ = CloseHandle(handle);
            return None;
        }
        let wake_event = CreateEventW(std::ptr::null_mut(), 0, 0, wake_name.as_ptr());
        Some(SingleInstanceGuard {
            mutex: handle,
            wake_event,
            stop: Arc::new(AtomicBool::new(false)),
        })
    }
}

#[cfg(windows)]
pub fn is_window_really_visible(window: &Window) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
    }
    if let Ok(hwnd) = window.hwnd() {
        unsafe { IsWindowVisible(hwnd.0) != 0 }
    } else {
        window.is_visible().unwrap_or(false)
    }
}

#[cfg(windows)]
pub fn hide_window_reliable(window: &Window) {
    const SW_HIDE: i32 = 0;

    #[link(name = "user32")]
    extern "system" {
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
        fn ShowWindow(hwnd: *mut std::ffi::c_void, ncmdshow: i32) -> i32;
    }

    let _ = window.hide();
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            if IsWindowVisible(hwnd.0) != 0 {
                let _ = ShowWindow(hwnd.0, SW_HIDE);
            }
        }
    }
}

#[cfg(windows)]
pub fn show_window_reliable(window: &Window) {
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;

    #[link(name = "user32")]
    extern "system" {
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
        fn IsIconic(hwnd: *mut std::ffi::c_void) -> i32;
        fn ShowWindow(hwnd: *mut std::ffi::c_void, ncmdshow: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut std::ffi::c_void) -> i32;
    }

    // Must call show() BEFORE unminimize(): in tao on Windows, unminimize() re-applies
    // WindowFlags::VISIBLE and calls ShowWindow(SW_HIDE) if VISIBLE is still false.
    let _ = window.show();
    let _ = window.unminimize();
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            if IsWindowVisible(hwnd.0) == 0 {
                let _ = ShowWindow(hwnd.0, SW_SHOW);
            }
            if IsIconic(hwnd.0) != 0 {
                let _ = ShowWindow(hwnd.0, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd.0);
        }
    }
    let _ = window.set_focus();
}

#[cfg(windows)]
pub fn open_in_system_browser(url: &Url) -> Result<(), String> {
    if !is_safe_external_browser_url(url) {
        return Err("Only http:// and https:// links can open in the browser.".to_owned());
    }

    const SW_SHOW: i32 = 5;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lpoperation: *const u16,
            lpfile: *const u16,
            lpparameters: *const u16,
            lpdirectory: *const u16,
            nshowcmd: i32,
        ) -> isize;
    }

    let op = to_wide_null("open");
    let target = to_wide_null(url.as_str());
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOW,
        )
    };
    // ShellExecuteW reports success with any value above 32.
    if code > 32 {
        Ok(())
    } else {
        Err(format!("Windows could not open the link (code {code})."))
    }
}

#[cfg(windows)]
pub fn open_folder_in_file_manager(dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    let Some(path_str) = dir.to_str() else {
        return;
    };

    const SW_SHOW: i32 = 5;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lpoperation: *const u16,
            lpfile: *const u16,
            lpparameters: *const u16,
            lpdirectory: *const u16,
            nshowcmd: i32,
        ) -> isize;
    }

    let op = to_wide_null("open");
    let target = to_wide_null(path_str);
    unsafe {
        let _ = ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOW,
        );
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GlobalLock(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn GlobalUnlock(hmem: *mut std::ffi::c_void) -> i32;
}

#[cfg(windows)]
pub fn copy_text_to_clipboard(window: &Window, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwndnewowner: *mut std::ffi::c_void) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(uformat: u32, hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn CloseClipboard() -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(uflags: u32, dwbytes: usize) -> *mut std::ffi::c_void;
        fn GlobalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    if text.contains('\0') {
        return false;
    }
    let wide = to_wide_null(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(hwnd.0) == 0 {
            let _ = GlobalFree(hmem);
            return false;
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, hmem).is_null();
        if !ok {
            let _ = GlobalFree(hmem);
        }
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(windows)]
pub fn suspend_webview(wv: &Webview) {
    let _ = wv.hide();
    let _ = wv.with_webview(|pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            if let Ok(wv8) = core.cast::<ICoreWebView2_8>() {
                let _ = wv8.SetIsMuted(true);
            }
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = wv3.TrySuspend(&handler);
            }
        }
    });
}

#[cfg(any(windows, test))]
const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

#[cfg(any(windows, test))]
fn preview_length(logical_size: u64, capacity: usize) -> Option<usize> {
    let len = usize::try_from(logical_size).ok()?;
    ((5..=MAX_PREVIEW_BYTES).contains(&len) && len <= capacity).then_some(len)
}

#[cfg(any(windows, test))]
fn is_jpeg_preview(bytes: &[u8]) -> bool {
    preview_length(bytes.len() as u64, bytes.len()).is_some()
        && bytes.starts_with(&[0xff, 0xd8, 0xff])
        && bytes.ends_with(&[0xff, 0xd9])
}

#[cfg(windows)]
mod webview_preview {
    use super::{is_jpeg_preview, preview_length, GlobalLock, GlobalUnlock, Webview};
    use std::{ffi::c_void, ptr::null_mut, slice};
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_3, COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
        },
    };
    use windows_core::{IUnknown, Interface, BOOL, HRESULT};

    type HGlobal = *mut c_void;

    #[link(name = "ole32")]
    extern "system" {
        fn CreateStreamOnHGlobal(
            global: HGlobal,
            delete_on_release: BOOL,
            stream: *mut *mut c_void,
        ) -> HRESULT;
        fn GetHGlobalFromStream(stream: *mut c_void, global: *mut HGlobal) -> HRESULT;
    }

    #[link(name = "shlwapi")]
    extern "system" {
        fn IStream_Size(stream: *mut c_void, size: *mut u64) -> HRESULT;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalSize(global: HGlobal) -> usize;
    }

    struct LockedGlobal(HGlobal);

    impl Drop for LockedGlobal {
        fn drop(&mut self) {
            unsafe { GlobalUnlock(self.0) };
        }
    }

    fn read_jpeg(stream: &IUnknown) -> Option<Vec<u8>> {
        let mut global = null_mut();
        let mut logical_size = 0;
        unsafe {
            IStream_Size(stream.as_raw(), &mut logical_size).ok().ok()?;
            GetHGlobalFromStream(stream.as_raw(), &mut global)
                .ok()
                .ok()?;
            let len = preview_length(logical_size, GlobalSize(global))?;
            let ptr = GlobalLock(global).cast::<u8>();
            if ptr.is_null() {
                return None;
            }
            let _lock = LockedGlobal(global);
            let bytes = slice::from_raw_parts(ptr, len);
            is_jpeg_preview(bytes).then(|| bytes.to_vec())
        }
    }

    struct Completion<F: FnOnce(Option<Vec<u8>>)>(Option<F>);

    impl<F: FnOnce(Option<Vec<u8>>)> Drop for Completion<F> {
        fn drop(&mut self) {
            if let Some(on_complete) = self.0.take() {
                on_complete(None);
            }
        }
    }

    pub fn capture_webview_preview(
        wv: &Webview,
        is_current: impl FnOnce() -> bool + Send + 'static,
        on_complete: impl FnOnce(Option<Vec<u8>>) + Send + 'static,
    ) {
        let mut completion = Completion(Some(on_complete));
        let _ = wv.with_webview(move |pw| unsafe {
            let Ok(core) = pw.controller().CoreWebView2() else {
                return;
            };
            let Ok(core3) = core.cast::<ICoreWebView2_3>() else {
                return;
            };
            let mut suspended = BOOL::default();
            if core3.IsSuspended(&mut suspended).is_err() || suspended.as_bool() {
                return;
            }

            let mut stream = null_mut();
            if CreateStreamOnHGlobal(null_mut(), BOOL::from(true), &mut stream).is_err()
                || stream.is_null()
            {
                return;
            }
            // The generated ABI accepts IStream directly; IUnknown owns its COM reference.
            let stream = IUnknown::from_raw(stream);
            let completed_stream = stream.clone();
            let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                let on_complete = completion.0.take().expect("capture completion called once");
                let jpeg = result
                    .ok()
                    .filter(|()| is_current())
                    .and_then(|()| read_jpeg(&completed_stream));
                on_complete(jpeg);
                Ok(())
            }));
            let _ = (core.vtable().CapturePreview)(
                core.as_raw(),
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_JPEG,
                stream.as_raw(),
                handler.as_raw(),
            );
        });
    }
}

#[cfg(windows)]
pub use webview_preview::capture_webview_preview;

#[cfg(windows)]
pub fn post_webview_message(wv: &Webview, message: String) {
    let message = to_wide_null(&message);
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            let _ = core.PostWebMessageAsJson(windows_core::PCWSTR(message.as_ptr()));
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub radius: i32,
}

/// Limits what a WebView shows, and which clicks it takes, to `rects` (physical pixels) and raises
/// it above the other WebViews. `None` removes the limit.
#[cfg(windows)]
pub fn clip_webview(wv: &Webview, rects: Option<Vec<ClipRect>>) {
    use std::ffi::c_void;

    const RGN_OR: i32 = 2;
    const HWND_TOP: *mut c_void = std::ptr::null_mut();
    const SWP_NOSIZE_NOMOVE_NOACTIVATE: u32 = 0x0001 | 0x0002 | 0x0010;

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> *mut c_void;
        fn CreateRoundRectRgn(
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            ellipse_width: i32,
            ellipse_height: i32,
        ) -> *mut c_void;
        fn CombineRgn(dest: *mut c_void, a: *mut c_void, b: *mut c_void, mode: i32) -> i32;
        fn DeleteObject(object: *mut c_void) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowRgn(hwnd: *mut c_void, region: *mut c_void, redraw: i32) -> i32;
        fn SetWindowPos(
            hwnd: *mut c_void,
            insert_after: *mut c_void,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> i32;
    }

    let _ = wv.with_webview(move |pw| unsafe {
        let mut parent = Default::default();
        if pw.controller().ParentWindow(&mut parent).is_err() {
            return;
        }
        let Some(rects) = rects else {
            SetWindowRgn(parent.0, std::ptr::null_mut(), 1);
            return;
        };
        let region = CreateRectRgn(0, 0, 0, 0);
        for r in rects {
            let part = if r.radius > 0 {
                // Round-rect regions leave out their last row and column.
                CreateRoundRectRgn(
                    r.left,
                    r.top,
                    r.right + 1,
                    r.bottom + 1,
                    r.radius * 2,
                    r.radius * 2,
                )
            } else {
                CreateRectRgn(r.left, r.top, r.right, r.bottom)
            };
            CombineRgn(region, region, part, RGN_OR);
            DeleteObject(part);
        }
        // Windows owns the region once this succeeds.
        if SetWindowRgn(parent.0, region, 1) == 0 {
            DeleteObject(region);
        }
        SetWindowPos(parent.0, HWND_TOP, 0, 0, 0, 0, SWP_NOSIZE_NOMOVE_NOACTIVATE);
    });
}

/// Logical size of the rounded top-left corner of the content area. `ui/src/home/app.svelte` draws a
/// circle of the same size, which stays inside this curve.
#[cfg(any(windows, test))]
const CONTENT_CORNER: f64 = 16.0;
/// How far the curve's control points reach toward the corner. 0.55 draws a circle; more is squarer.
#[cfg(any(windows, test))]
const CONTENT_CORNER_PULL: f64 = 0.7;

/// Bezier points of the squircle corner in physical pixels, from the left edge to the top edge.
#[cfg(any(windows, test))]
fn content_corner(scale: f64) -> [(i32, i32); 4] {
    let size = (CONTENT_CORNER * scale).round() as i32;
    let control = (CONTENT_CORNER * (1.0 - CONTENT_CORNER_PULL) * scale).round() as i32;
    [(0, size), (0, control), (control, 0), (size, 0)]
}

#[cfg(windows)]
#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn DeleteDC(dc: *mut std::ffi::c_void) -> i32;
    fn BeginPath(dc: *mut std::ffi::c_void) -> i32;
    fn EndPath(dc: *mut std::ffi::c_void) -> i32;
    fn MoveToEx(dc: *mut std::ffi::c_void, x: i32, y: i32, previous: *mut [i32; 2]) -> i32;
    fn LineTo(dc: *mut std::ffi::c_void, x: i32, y: i32) -> i32;
    fn PolyBezierTo(dc: *mut std::ffi::c_void, points: *const [i32; 2], count: u32) -> i32;
    fn CloseFigure(dc: *mut std::ffi::c_void) -> i32;
    fn PathToRegion(dc: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn EqualRgn(a: *mut std::ffi::c_void, b: *mut std::ffi::c_void) -> i32;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> *mut std::ffi::c_void;
    fn DeleteObject(object: *mut std::ffi::c_void) -> i32;
}

/// Region with only the top-left corner rounded, or null. `outset` moves its edge outward by that many pixels. The caller owns it. The other edges lie beyond any
/// window, so growing the window never cuts the page before the next layout.
#[cfg(windows)]
unsafe fn content_region(scale: f64, outset: i32) -> *mut std::ffi::c_void {
    const FAR: i32 = i16::MAX as i32;
    let dc = CreateCompatibleDC(std::ptr::null_mut());
    if dc.is_null() {
        return dc;
    }
    let [start, curve @ ..] = content_corner(scale).map(|(x, y)| [x - outset, y - outset]);
    BeginPath(dc);
    MoveToEx(dc, start[0], start[1], std::ptr::null_mut());
    PolyBezierTo(dc, curve.as_ptr(), curve.len() as u32);
    LineTo(dc, FAR, -outset);
    LineTo(dc, FAR, FAR);
    LineTo(dc, -outset, FAR);
    CloseFigure(dc);
    EndPath(dc);
    let region = PathToRegion(dc);
    DeleteDC(dc);
    region
}

/// Rounds the top-left corner of a webview in the content area, so the window shows behind it.
/// Cheap to call on every layout: it changes nothing until the display scale does.
#[cfg(windows)]
pub fn round_content_corner(wv: &Webview) {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
        fn GetWindowRgn(hwnd: *mut c_void, region: *mut c_void) -> i32;
        fn SetWindowRgn(hwnd: *mut c_void, region: *mut c_void, redraw: i32) -> i32;
    }

    // Home draws its own smooth corner, which this hard edge must not cut.
    let outset = i32::from(wv.label() == crate::HOME_LABEL);
    let _ = wv.with_webview(move |pw| unsafe {
        let mut parent = Default::default();
        if pw.controller().ParentWindow(&mut parent).is_err() {
            return;
        }
        let region = content_region(f64::from(GetDpiForWindow(parent.0).max(96)) / 96.0, outset);
        if region.is_null() {
            return;
        }
        let current = CreateRectRgn(0, 0, 0, 0);
        // GetWindowRgn returns 0 when the window has no region.
        let unchanged = GetWindowRgn(parent.0, current) != 0 && EqualRgn(current, region) != 0;
        DeleteObject(current);
        // Windows owns the region once SetWindowRgn succeeds.
        if unchanged || SetWindowRgn(parent.0, region, 1) == 0 {
            DeleteObject(region);
        }
    });
}

#[cfg(windows)]
pub fn focus_visible_webview(
    wv: &Webview,
    on_focus: impl FnOnce(bool) + Send + 'static,
) -> tauri::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC;

    #[link(name = "user32")]
    extern "system" {
        fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
    }

    wv.with_webview(move |pw| unsafe {
        let controller = pw.controller();
        let mut parent = Default::default();
        let mut visible = BOOL::default();
        // Wry logs controller visibility/focus errors without returning them to Tauri.
        let focused = controller.ParentWindow(&mut parent).is_ok()
            && IsWindowVisible(parent.0) != 0
            && controller.IsVisible(&mut visible).is_ok()
            && visible.as_bool()
            && controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                .is_ok();
        on_focus(focused);
    })
}

#[cfg(test)]
mod webview_preview_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_hung_renderer_is_not_reported_as_exited() {
        for (kind, browser, render) in [
            (COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, true, false),
            (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, false, true),
            (COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, false, false),
        ] {
            let (name, is_browser, is_render) = describe_process_failed_kind(kind);
            assert_eq!((is_browser, is_render), (browser, render), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn unsafe_links_are_refused_before_reaching_the_shell() {
        for raw in ["file:///C:/Windows/win.ini", "javascript:alert(1)", "ms-settings:about"] {
            assert!(open_in_system_browser(&Url::parse(raw).unwrap()).is_err(), "{raw}");
        }
    }

    #[test]
    fn preview_length_respects_stream_size_and_allocation() {
        let limit = MAX_PREVIEW_BYTES as u64;
        assert_eq!(preview_length(0, MAX_PREVIEW_BYTES), None);
        assert_eq!(preview_length(32, 31), None);
        assert_eq!(preview_length(32, 64), Some(32));
        assert_eq!(
            preview_length(limit, MAX_PREVIEW_BYTES + 1),
            Some(MAX_PREVIEW_BYTES)
        );
        assert_eq!(preview_length(limit + 1, MAX_PREVIEW_BYTES + 1), None);
    }

    #[test]
    fn jpeg_preview_rejects_empty_malformed_and_oversized_buffers() {
        // A 1×1 grayscale JPEG with a single zero block.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
        jpeg.extend([1; 64]);
        jpeg.extend([0xff, 0xc0, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0]);
        jpeg.extend([0xff, 0xc4, 0, 38]);
        for table in [0, 0x10] {
            jpeg.extend([table, 1]);
            jpeg.extend([0; 16]);
        }
        jpeg.extend([0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0, 0x3f, 0xff, 0xd9]);
        assert!(is_jpeg_preview(&jpeg));
        assert!(!is_jpeg_preview(&[]));
        assert!(!is_jpeg_preview(&[0xff, 0xd8, 0xff, 0xd9]));
        assert!(!is_jpeg_preview(&jpeg[1..]));
        assert!(!is_jpeg_preview(&jpeg[..jpeg.len() - 1]));
        jpeg.resize(MAX_PREVIEW_BYTES + 1, 0);
        jpeg[MAX_PREVIEW_BYTES - 1..].copy_from_slice(&[0xff, 0xd9]);
        assert!(!is_jpeg_preview(&jpeg));
    }

    #[test]
    fn the_content_corner_scales_and_stays_a_squircle() {
        assert_eq!(content_corner(1.0), [(0, 16), (0, 5), (5, 0), (16, 0)]);
        assert_eq!(content_corner(1.5), [(0, 24), (0, 7), (7, 0), (24, 0)]);
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let [start, a, b, end] = content_corner(scale);
            // Mirrored on the diagonal, so both edges curve alike.
            assert_eq!((start, a), ((end.1, end.0), (b.1, b.0)));
            assert_eq!(f64::from(start.1), (CONTENT_CORNER * scale).round());
            // The middle of the curve is nearer the corner than a circle of the same size.
            let middle = f64::from(start.0 + 3 * a.0 + 3 * b.0 + end.0) / 8.0;
            assert!(middle > 0.0 && middle < CONTENT_CORNER * scale * 0.2929);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_content_region_cuts_only_the_top_left_corner() {
        #[link(name = "gdi32")]
        extern "system" {
            fn PtInRegion(region: *mut std::ffi::c_void, x: i32, y: i32) -> i32;
        }
        for (scale, outset) in [(1.0, 0), (1.0, 1), (1.25, 0), (1.5, 1), (2.0, 0)] {
            let (width, height) = ((1220.0 * scale) as i32, (756.0 * scale) as i32);
            unsafe {
                let region = content_region(scale, outset);
                assert!(!region.is_null());
                let inside = |x, y| PtInRegion(region, x, y) != 0;
                assert!(!inside(0, 0) && !inside(1, 1), "scale {scale}");
                let size = content_corner(scale)[0].1;
                assert!(inside(size, 0) && inside(0, size) && inside(size / 2, size / 2));
                assert!(inside(width - 1, 0) && inside(0, height - 1) && inside(width - 1, height - 1));
                DeleteObject(region);
            }
        }
    }

    #[test]
    fn qa_preview_bounds_reject_u64_max_and_non_jpeg_magic() {
        assert_eq!(preview_length(u64::MAX, usize::MAX), None);
        assert_eq!(preview_length(4, 100), None);
        assert_eq!(preview_length(5, 5), Some(5));
        assert!(!is_jpeg_preview(&[0x89, b'P', b'N', b'G', 0xff, 0xd9]));
        assert!(!is_jpeg_preview(&[0xff, 0xd8, 0x00, 0xff, 0xd9]));
        assert!(!is_jpeg_preview(b"<html>\xff\xd9"));
    }
}

#[cfg(windows)]
pub fn resume_webview(wv: &Webview) {
    let _ = wv.with_webview(|pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                let _ = wv3.Resume();
            }
            if let Ok(wv8) = core.cast::<ICoreWebView2_8>() {
                let _ = wv8.SetIsMuted(false);
            }
        }
    });
}

#[cfg(windows)]
pub fn set_keep_alive_low_memory(wv: &Webview, low: bool) {
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                let level = if low {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
                } else {
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
                };
                let _ = wv19.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

#[cfg(windows)]
pub fn perform_webview_navigation(wv: &Webview, action: NavAction) {
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            match action {
                NavAction::Back => {
                    let _ = core.GoBack();
                }
                NavAction::Forward => {
                    let _ = core.GoForward();
                }
                NavAction::Reload => {
                    let _ = core.Reload();
                }
            }
        }
    });
}

#[cfg(windows)]
pub fn trim_process_working_set() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetProcessWorkingSetSize(
            hprocess: *mut std::ffi::c_void,
            dwminimumworkingsetsize: usize,
            dwmaximumworkingsetsize: usize,
        ) -> i32;
    }
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(windows)]
pub fn attach_shortcut_hook<C, F>(
    app: &AppHandle,
    wv: &Webview,
    is_content: bool,
    app_count_fn: C,
    on_shortcut: F,
) where
    C: Fn(&AppHandle) -> usize + Send + Sync + 'static,
    F: Fn(&AppHandle, &str, ShortcutAction) + Send + Sync + 'static,
{
    #[link(name = "user32")]
    extern "system" {
        fn GetKeyState(nvirtkey: i32) -> i16;
    }

    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;

    let app_handle = app.clone();
    let label = Arc::new(wv.label().to_owned());
    let count_cb = std::sync::Arc::new(app_count_fn);
    let callback = std::sync::Arc::new(on_shortcut);
    let _ = wv.with_webview(move |pw| unsafe {
        let controller = pw.controller();
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = Default::default();
            if args.KeyEventKind(&mut kind).is_err() {
                return Ok(());
            }
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }
            let mut vk = 0u32;
            if args.VirtualKey(&mut vk).is_err() {
                return Ok(());
            }
            if label.as_str() == "app-editor" && crate::is_recording_hotkey(&app_handle) {
                return Ok(());
            }
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            let alt = GetKeyState(VK_MENU) < 0;
            let shift = GetKeyState(VK_SHIFT) < 0;
            let win = GetKeyState(VK_LWIN) < 0 || GetKeyState(VK_RWIN) < 0;
            let action = if ctrl && shift && !alt && !win && vk == u32::from(b'P') {
                let _ = args.SetHandled(true);
                let mut status = Default::default();
                if args.PhysicalKeyStatus(&mut status).is_ok() && status.WasKeyDown.as_bool() {
                    return Ok(());
                }
                Some(ShortcutAction::ToggleAlwaysOnTop)
            } else if label.as_str() == "app-editor" {
                None
            } else {
                let zoom = if is_content && ctrl && !alt && !win {
                    match (vk, shift) {
                        (0xBB, _) | (0x6B, false) => Some(ZoomStep::In),
                        (0xBD | 0x6D, false) => Some(ZoomStep::Out),
                        (0x30 | 0x60, false) => Some(ZoomStep::Reset),
                        _ => None,
                    }
                } else {
                    None
                };
                zoom.map(ShortcutAction::Zoom)
                    .or_else(|| resolve_shortcut(count_cb(&app_handle), vk, ctrl, alt, shift))
            };

            if let Some(action) = action {
                let _ = args.SetHandled(true);
                let mut status = Default::default();
                if action.ignores_key_repeat()
                    && args.PhysicalKeyStatus(&mut status).is_ok()
                    && status.WasKeyDown.as_bool()
                {
                    return Ok(());
                }
                let handle = app_handle.clone();
                let cb = callback.clone();
                let label = label.clone();
                tauri::async_runtime::spawn(async move {
                    cb(&handle, &label, action);
                });
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = controller.add_AcceleratorKeyPressed(&handler, &mut token);
    });
}

#[cfg(windows)]
pub fn attach_zoom_hook<F>(app: &AppHandle, wv: &Webview, stored_factor: Option<f64>, on_zoom: F)
where
    F: Fn(&AppHandle, &str, f64) + Send + 'static,
{
    use tauri::Manager;

    let app = app.clone();
    let label = wv.label().to_owned();
    let initial = stored_factor
        .and_then(sanitize_zoom)
        .unwrap_or(DEFAULT_ZOOM);
    let _ = wv.with_webview(move |pw| unsafe {
        let controller = pw.controller();
        if let Err(error) = controller.SetZoomFactor(initial) {
            log_warn(format!(
                "Could not apply WebView2 zoom for '{label}': {error}"
            ));
        }

        let log_label = label.clone();
        let handler = ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
            let Some(controller) = sender else {
                return Ok(());
            };
            let mut factor = DEFAULT_ZOOM;
            controller.ZoomFactor(&mut factor)?;
            if let Some(sanitized) = sanitize_zoom(factor) {
                on_zoom(&app, &label, sanitized);
            }
            if !(0.50..=2.00).contains(&factor) {
                let app = app.clone();
                let label = label.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(wv) = app.get_webview(&label) {
                        let _ = wv.with_webview(move |pw| {
                            let controller = pw.controller();
                            let mut current = DEFAULT_ZOOM;
                            if controller.ZoomFactor(&mut current).is_ok()
                                && !(0.50..=2.00).contains(&current)
                            {
                                let _ = controller
                                    .SetZoomFactor(sanitize_zoom(current).unwrap_or(DEFAULT_ZOOM));
                            }
                        });
                    }
                });
            }
            Ok(())
        }));
        let mut token = 0;
        if let Err(error) = controller.add_ZoomFactorChanged(&handler, &mut token) {
            log_warn(format!(
                "Could not observe WebView2 zoom for '{log_label}': {error}"
            ));
        }
    });
}

#[cfg(windows)]
pub fn attach_history_hook<F>(app: &AppHandle, tab_id: String, wv: &Webview, on_history: F)
where
    F: Fn(&AppHandle, &str, bool, bool) + Send + Sync + 'static,
{
    let app_handle = app.clone();
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(core_wv) = sender {
                    let mut can_back = BOOL::from(false);
                    let mut can_fwd = BOOL::from(false);
                    let _ = core_wv.CanGoBack(&mut can_back);
                    let _ = core_wv.CanGoForward(&mut can_fwd);
                    on_history(&app_handle, &tab_id, can_back.as_bool(), can_fwd.as_bool());
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_HistoryChanged(&handler, &mut token);
        }
    });
}

#[derive(Debug, Clone)]
pub struct ProcessFailedReport {
    pub kind_name: String,
    pub reason: Option<i32>,
    pub exit_code: Option<i32>,
    pub is_browser_process: bool,
    pub is_render_process: bool,
    /// The renderer is hung but alive. It may recover, and closing it would lose unsaved input.
    pub is_unresponsive: bool,
}

#[cfg(windows)]
fn describe_process_failed_kind(kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> (&'static str, bool, bool) {
    match kind {
        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
            ("BrowserProcessExited", true, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
            ("RenderProcessExited", false, true)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => {
            ("RenderProcessUnresponsive", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED => {
            ("FrameRenderProcessExited", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED => {
            ("UtilityProcessExited", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED => {
            ("SandboxHelperProcessExited", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED => {
            ("GpuProcessExited", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED => {
            ("PpapiPluginProcessExited", false, false)
        }
        COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED => {
            ("PpapiBrokerProcessExited", false, false)
        }
        _ => ("UnknownProcessExited", false, false),
    }
}

#[cfg(windows)]
pub fn attach_process_failed_hook<F>(app: &AppHandle, target_id: String, wv: &Webview, on_failed: F)
where
    F: Fn(&AppHandle, &str, ProcessFailedReport) + Send + Sync + 'static,
{
    let app_handle = app.clone();
    let callback = std::sync::Arc::new(on_failed);
    let _ = wv.with_webview(move |pw| unsafe {
        if let Ok(core) = pw.controller().CoreWebView2() {
            let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut kind = Default::default();
                let _ = args.ProcessFailedKind(&mut kind);
                let (kind_name, is_browser_process, is_render_process) =
                    describe_process_failed_kind(kind);

                let (reason, exit_code) = if let Ok(args2) =
                    args.cast::<ICoreWebView2ProcessFailedEventArgs2>()
                {
                    let mut r = Default::default();
                    let r_val = args2.Reason(&mut r).ok().map(|()| r.0);
                    let mut code = 0i32;
                    let c_val = args2.ExitCode(&mut code).ok().map(|()| code);
                    (r_val, c_val)
                } else {
                    (None, None)
                };

                let report = ProcessFailedReport {
                    kind_name: kind_name.to_string(),
                    reason,
                    exit_code,
                    is_browser_process,
                    is_render_process,
                    is_unresponsive: kind
                        == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
                };
                let handle = app_handle.clone();
                let id = target_id.clone();
                let cb = callback.clone();
                tauri::async_runtime::spawn(async move {
                    cb(&handle, &id, report);
                });
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_ProcessFailed(&handler, &mut token);
        }
    });
}
