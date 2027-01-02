//! Tells an explicit "open in a new tab" gesture from a plain click on a link.
//!
//! - WebView2 and WebKitGTK only say that a page wants a new window, not which button asked for it. So the last
//!   mouse press in a website is kept, and read once when its link arrives.
//! - Everything here is event driven (no timers and no global hooks) and runs on the UI thread.
//! - Pages take no part in this: nothing is injected into them, and they get no command to call.

use crate::site_tabs::NewWindowIntent;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// A middle press older than this was not a click on the link, as when it started an autoscroll.
const CLICK_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    /// Also a link opened with the keyboard.
    Primary,
    Middle,
    Secondary,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    button: Button,
    ctrl: bool,
    at: Instant,
}

thread_local! {
    static LAST_PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

pub(super) fn record_press(button: Button, ctrl: bool) {
    LAST_PRESS.set(Some(Press {
        button,
        ctrl,
        at: Instant::now(),
    }));
}

fn intent_of(press: Option<Press>, ctrl_now: bool, now: Instant) -> NewWindowIntent {
    let explicit = ctrl_now
        || press.is_some_and(|press| {
            let recent = now.duration_since(press.at) < CLICK_LIMIT;
            match press.button {
                Button::Primary => press.ctrl && recent,
                Button::Middle => recent,
                // "Open link in new window" in the context menu, which can stay open for any time.
                Button::Secondary => true,
            }
        });
    if explicit {
        NewWindowIntent::OpenNewTab
    } else {
        NewWindowIntent::ReuseActiveTab
    }
}

/// What the user meant by the link that is opening a window. Forgets the press, so call it once per link.
pub fn take_new_window_intent() -> NewWindowIntent {
    intent_of(LAST_PRESS.take(), ctrl_is_down(), Instant::now())
}

/// The press already has the modifiers on Linux.
#[cfg(not(windows))]
fn ctrl_is_down() -> bool {
    false
}

#[cfg(windows)]
pub use hook::attach_link_hook;
#[cfg(windows)]
use hook::ctrl_is_down;

#[cfg(windows)]
mod hook {
    use super::{record_press, Button};
    use crate::logging::log_warn;
    use std::ffi::c_void;
    use tauri::{Url, Webview};
    use webview2_com::{
        take_pwstr,
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2NavigationStartingEventArgs, ICoreWebView2NavigationStartingEventArgs3,
            COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT,
        },
        NavigationStartingEventHandler,
    };
    use windows_core::{w, Interface, BOOL, PWSTR};

    type Handle = *mut c_void;
    type SubclassProc =
        unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;

    const SUBCLASS_ID: usize = 0x4c4f41;
    const VK_CONTROL: i32 = 0x11;
    const WM_NCDESTROY: u32 = 0x0082;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_RBUTTONDOWN: u32 = 0x0204;
    const WM_MBUTTONDOWN: u32 = 0x0207;
    const WM_PARENTNOTIFY: u32 = 0x0210;

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: Handle, proc: SubclassProc, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: Handle, proc: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }

    pub(super) fn ctrl_is_down() -> bool {
        unsafe { GetAsyncKeyState(VK_CONTROL) < 0 }
    }

    /// Windows sends `WM_PARENTNOTIFY` up the window tree when a button goes down in a child, even though
    /// WebView2's own windows belong to another process.
    unsafe extern "system" fn watch_presses(
        hwnd: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        id: usize,
        _data: usize,
    ) -> isize {
        match message {
            WM_PARENTNOTIFY => {
                let button = match wparam as u32 & 0xffff {
                    WM_LBUTTONDOWN => Some(Button::Primary),
                    WM_MBUTTONDOWN => Some(Button::Middle),
                    WM_RBUTTONDOWN => Some(Button::Secondary),
                    _ => None,
                };
                if let Some(button) = button {
                    record_press(button, ctrl_is_down());
                }
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, watch_presses, id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }

    /// A link or script of the page opening `url` in the whole tab, because the user did something.
    unsafe fn user_link(args: &ICoreWebView2NavigationStartingEventArgs) -> Option<Url> {
        let (mut user, mut redirected) = (BOOL(0), BOOL(0));
        args.IsUserInitiated(&mut user).ok()?;
        args.IsRedirected(&mut redirected).ok()?;
        let mut kind = COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT;
        if let Ok(args) = args.cast::<ICoreWebView2NavigationStartingEventArgs3>() {
            args.NavigationKind(&mut kind).ok()?;
        }
        // A form that posts data cannot move to another tab.
        let mut posts = BOOL(0);
        args.RequestHeaders().ok()?.Contains(w!("Content-Type"), &mut posts).ok()?;
        let mut uri = PWSTR::null();
        args.Uri(&mut uri).ok()?;
        let uri = take_pwstr(uri);
        if !user.as_bool()
            || redirected.as_bool()
            || posts.as_bool()
            || kind != COREWEBVIEW2_NAVIGATION_KIND_NEW_DOCUMENT
        {
            return None;
        }
        Url::parse(&uri).ok()
    }

    /// Watches the mouse presses of a website, and the links that navigate its whole tab. `take_over` returns
    /// true when it opens the link elsewhere, which leaves the page as it is. Frames never reach it.
    pub fn attach_link_hook(wv: &Webview, take_over: impl Fn(&Url) -> bool + Send + 'static) {
        let _ = wv.with_webview(move |pw| unsafe {
            let controller = pw.controller();
            let mut parent = Default::default();
            if controller.ParentWindow(&mut parent).is_err()
                || SetWindowSubclass(parent.0, watch_presses, SUBCLASS_ID, 0) == 0
            {
                log_warn("Could not watch the mouse presses of a website.");
            }
            let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    if user_link(&args).is_some_and(|url| take_over(&url)) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            }));
            let added = controller
                .CoreWebView2()
                .and_then(|core| core.add_NavigationStarting(&handler, &mut 0));
            if let Err(error) = added {
                log_warn(format!("Could not watch the links of a website: {error}"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NewWindowIntent::{OpenNewTab, ReuseActiveTab};

    #[test]
    fn only_explicit_gestures_ask_for_a_new_tab() {
        let now = Instant::now();
        let press = |button, ctrl, age| {
            Some(Press {
                button,
                ctrl,
                at: now.checked_sub(Duration::from_secs(age)).unwrap(),
            })
        };
        for (press, ctrl_now, expected) in [
            (press(Button::Primary, false, 0), false, ReuseActiveTab),
            // WebView2 reports the link after the button, and maybe Ctrl, was released.
            (press(Button::Middle, false, 0), false, OpenNewTab),
            (press(Button::Primary, true, 0), false, OpenNewTab),
            (press(Button::Primary, false, 0), true, OpenNewTab),
            (press(Button::Secondary, false, 30), false, OpenNewTab),
            // Keyboard: Enter, then Ctrl+Enter.
            (None, false, ReuseActiveTab),
            (None, true, OpenNewTab),
            // Leftovers of an earlier click.
            (press(Button::Middle, false, 5), false, ReuseActiveTab),
            (press(Button::Primary, true, 5), false, ReuseActiveTab),
        ] {
            assert_eq!(intent_of(press, ctrl_now, now), expected, "{press:?} {ctrl_now}");
        }
    }

    #[test]
    fn a_press_counts_for_one_link_and_the_newest_one_wins() {
        record_press(Button::Middle, false);
        record_press(Button::Primary, false);
        assert_eq!(LAST_PRESS.get().unwrap().button, Button::Primary);
        record_press(Button::Middle, false);
        assert_eq!(take_new_window_intent(), OpenNewTab);
        assert!(LAST_PRESS.get().is_none());
    }
}
