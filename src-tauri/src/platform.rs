use crate::{
    hibernation::{resolve_shortcut, ShortcutAction},
    security::is_safe_external_browser_url,
};
use std::path::Path;
#[cfg(windows)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Url, Webview, Window};

#[cfg(windows)]
use webview2_com::{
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
    AcceleratorKeyPressedEventHandler, HistoryChangedEventHandler, ProcessFailedEventHandler,
    TrySuspendCompletedHandler,
};
#[cfg(windows)]
use windows_core::{Interface, BOOL};

#[derive(Clone, Copy)]
pub enum NavAction {
    Back,
    Forward,
    Reload,
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

#[cfg(not(windows))]
pub struct SingleInstanceGuard;

#[cfg(not(windows))]
pub struct SingleInstanceWake;

#[cfg(not(windows))]
impl SingleInstanceWake {
    pub fn start<F>(self, _app: AppHandle, _on_wake: F)
    where
        F: Fn(&AppHandle) + Send + Sync + 'static,
    {
    }
}

#[cfg(not(windows))]
impl SingleInstanceGuard {
    pub fn take_wake_listener(&self) -> Option<SingleInstanceWake> {
        None
    }
}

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

#[cfg(not(windows))]
pub fn acquire_single_instance(_mutex_name: &str, _window_title: &str) -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard)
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

#[cfg(not(windows))]
pub fn is_window_really_visible(window: &Window) -> bool {
    window.is_visible().unwrap_or(false)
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

#[cfg(not(windows))]
pub fn hide_window_reliable(window: &Window) {
    let _ = window.hide();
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

#[cfg(not(windows))]
pub fn show_window_reliable(window: &Window) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

#[cfg(windows)]
pub fn open_in_system_browser(url: &Url) {
    if !is_safe_external_browser_url(url) {
        return;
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

#[cfg(not(windows))]
pub fn open_in_system_browser(url: &Url) {
    if !is_safe_external_browser_url(url) {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url.as_str()).spawn();
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let _ = std::process::Command::new("xdg-open")
        .arg(url.as_str())
        .spawn();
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

#[cfg(not(windows))]
pub fn open_folder_in_file_manager(dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

#[cfg(windows)]
pub fn copy_text_to_clipboard(text: &str) -> bool {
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
        fn GlobalLock(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn GlobalUnlock(hmem: *mut std::ffi::c_void) -> i32;
        fn GlobalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    }

    let wide = to_wide_null(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        if EmptyClipboard() == 0 {
            let _ = CloseClipboard();
            return false;
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        let ok = !SetClipboardData(CF_UNICODETEXT, hmem).is_null();
        if !ok {
            let _ = GlobalFree(hmem);
        }
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(not(windows))]
pub fn copy_text_to_clipboard(_text: &str) -> bool {
    false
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

#[cfg(not(windows))]
pub fn suspend_webview(wv: &Webview) {
    let _ = wv.hide();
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

#[cfg(not(windows))]
pub fn resume_webview(_wv: &Webview) {}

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

#[cfg(not(windows))]
pub fn set_keep_alive_low_memory(_wv: &Webview, _low: bool) {}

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

#[cfg(not(windows))]
pub fn perform_webview_navigation(wv: &Webview, action: NavAction) {
    let script = match action {
        NavAction::Back => "window.history.back()",
        NavAction::Forward => "window.history.forward()",
        NavAction::Reload => "window.location.reload()",
    };
    let _ = wv.eval(script);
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

#[cfg(not(windows))]
pub fn trim_process_working_set() {}

#[cfg(windows)]
pub fn attach_shortcut_hook<C, F>(
    app: &AppHandle,
    wv: &Webview,
    app_count_fn: C,
    on_shortcut: F,
) where
    C: Fn(&AppHandle) -> usize + Send + Sync + 'static,
    F: Fn(&AppHandle, ShortcutAction) + Send + Sync + 'static,
{
    #[link(name = "user32")]
    extern "system" {
        fn GetKeyState(nvirtkey: i32) -> i16;
    }

    const VK_SHIFT: i32 = 0x10;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;

    let app_handle = app.clone();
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
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            let alt = GetKeyState(VK_MENU) < 0;
            let shift = GetKeyState(VK_SHIFT) < 0;
            let app_count = count_cb(&app_handle);

            if let Some(action) = resolve_shortcut(app_count, vk, ctrl, alt, shift) {
                let _ = args.SetHandled(true);
                let handle = app_handle.clone();
                let cb = callback.clone();
                tauri::async_runtime::spawn(async move {
                    cb(&handle, action);
                });
            }
            Ok(())
        }));
        let mut token = 0i64;
        let _ = controller.add_AcceleratorKeyPressed(&handler, &mut token);
    });
}

#[cfg(not(windows))]
pub fn attach_shortcut_hook<C, F>(
    _app: &AppHandle,
    _wv: &Webview,
    _app_count_fn: C,
    _on_shortcut: F,
) where
    C: Fn(&AppHandle) -> usize + Send + Sync + 'static,
    F: Fn(&AppHandle, ShortcutAction) + Send + Sync + 'static,
{
}

#[cfg(windows)]
pub fn attach_history_hook<F>(app: &AppHandle, app_id: String, wv: &Webview, on_history: F)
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
                    on_history(&app_handle, &app_id, can_back.as_bool(), can_fwd.as_bool());
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_HistoryChanged(&handler, &mut token);
        }
    });
}

#[cfg(not(windows))]
pub fn attach_history_hook<F>(_app: &AppHandle, _app_id: String, _wv: &Webview, _on_history: F)
where
    F: Fn(&AppHandle, &str, bool, bool) + Send + Sync + 'static,
{
}

#[derive(Debug, Clone)]
pub struct ProcessFailedReport {
    pub kind_name: String,
    pub reason: Option<i32>,
    pub exit_code: Option<i32>,
    pub is_browser_process: bool,
    pub is_render_process: bool,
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
            ("RenderProcessUnresponsive", false, true)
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

#[cfg(not(windows))]
pub fn attach_process_failed_hook<F>(
    _app: &AppHandle,
    _target_id: String,
    _wv: &Webview,
    _on_failed: F,
) where
    F: Fn(&AppHandle, &str, ProcessFailedReport) + Send + Sync + 'static,
{
}
