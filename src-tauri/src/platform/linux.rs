//! Linux implementation: GTK window layout and input, single instance, autostart and HTTP.
//!
//! GTK, WebKitGTK and libsoup are already linked through Tauri, which does not re-export their
//! bindings, so the few functions used here are declared by hand.

use super::{
    links::{record_press, Button},
    xdg, ClipRect, NavAction, ProcessFailedReport,
};
use crate::{
    config::{sanitize_zoom, ZoomStep, DEFAULT_ZOOM},
    hibernation::{resolve_shortcut, ShortcutAction},
    logging::log_warn,
    site_tabs::NewWindowIntent,
};
use std::{
    cell::Cell,
    ffi::{c_char, c_int, c_uint, c_void, CStr, CString, OsString},
    fs,
    io::{self, Read, Write},
    os::{
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            net::{SocketAddr, UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
    rc::Rc,
    sync::{
        atomic::{AtomicPtr, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Url, Webview, Window};

type Ptr = *mut c_void;
type Callback = unsafe extern "C" fn();

#[link(name = "gobject-2.0")]
extern "C" {
    fn g_object_ref(object: Ptr) -> Ptr;
    fn g_object_unref(object: Ptr);
    fn g_signal_connect_data(
        instance: Ptr,
        signal: *const c_char,
        handler: Option<Callback>,
        data: Ptr,
        destroy_data: Option<unsafe extern "C" fn(Ptr, Ptr)>,
        flags: c_uint,
    ) -> std::ffi::c_ulong;
    fn g_signal_add_emission_hook(
        signal: c_uint,
        detail: u32,
        hook: unsafe extern "C" fn(Ptr, c_uint, *const GValue, Ptr) -> c_int,
        data: Ptr,
        destroy_data: Option<unsafe extern "C" fn(Ptr)>,
    ) -> std::ffi::c_ulong;
    fn g_signal_lookup(name: *const c_char, class: usize) -> c_uint;
    fn g_value_get_enum(value: *const GValue) -> c_int;
    fn g_value_get_object(value: *const GValue) -> Ptr;
}

#[repr(C)]
struct GValue {
    class: usize,
    data: [u64; 2],
}

#[link(name = "gtk-3")]
extern "C" {
    fn gtk_box_pack_start(container: Ptr, child: Ptr, expand: c_int, fill: c_int, padding: c_uint);
    fn gtk_clipboard_get(selection: Ptr) -> Ptr;
    fn gtk_clipboard_set_text(clipboard: Ptr, text: *const c_char, len: c_int);
    fn gtk_container_remove(container: Ptr, widget: Ptr);
    fn gtk_layout_move(layout: Ptr, widget: Ptr, x: c_int, y: c_int);
    fn gtk_layout_new(hadjustment: Ptr, vadjustment: Ptr) -> Ptr;
    fn gtk_layout_put(layout: Ptr, widget: Ptr, x: c_int, y: c_int);
    fn gtk_widget_get_parent(widget: Ptr) -> Ptr;
    fn gtk_widget_get_toplevel(widget: Ptr) -> Ptr;
    fn gtk_widget_get_window(widget: Ptr) -> Ptr;
    fn gtk_widget_hide(widget: Ptr);
    fn gtk_widget_set_no_show_all(widget: Ptr, no_show_all: c_int);
    fn gtk_widget_set_size_request(widget: Ptr, width: c_int, height: c_int);
    fn gtk_widget_show(widget: Ptr);
    fn gtk_widget_translate_coordinates(
        source: Ptr,
        target: Ptr,
        x: c_int,
        y: c_int,
        target_x: *mut c_int,
        target_y: *mut c_int,
    ) -> c_int;
    fn gtk_window_begin_resize_drag(
        window: Ptr,
        edge: c_int,
        button: c_int,
        root_x: c_int,
        root_y: c_int,
        timestamp: u32,
    );
    fn gtk_window_deiconify(window: Ptr);
    fn gtk_window_get_size(window: Ptr, width: *mut c_int, height: *mut c_int);
    fn gtk_window_is_maximized(window: Ptr) -> c_int;
    fn gtk_window_present(window: Ptr);
}

#[link(name = "gdk-3")]
extern "C" {
    fn gdk_atom_intern(name: *const c_char, only_if_exists: c_int) -> Ptr;
    fn gdk_cursor_new_from_name(display: Ptr, name: *const c_char) -> Ptr;
    fn gdk_event_get_button(event: Ptr, button: *mut c_uint) -> c_int;
    fn gdk_event_get_coords(event: Ptr, x: *mut f64, y: *mut f64) -> c_int;
    fn gdk_event_get_keycode(event: Ptr, keycode: *mut u16) -> c_int;
    fn gdk_event_get_keyval(event: Ptr, keyval: *mut c_uint) -> c_int;
    fn gdk_event_get_root_coords(event: Ptr, x: *mut f64, y: *mut f64) -> c_int;
    fn gdk_event_get_scroll_deltas(event: Ptr, dx: *mut f64, dy: *mut f64) -> c_int;
    fn gdk_event_get_scroll_direction(event: Ptr, direction: *mut c_uint) -> c_int;
    fn gdk_event_get_state(event: Ptr, state: *mut c_uint) -> c_int;
    fn gdk_event_get_time(event: Ptr) -> u32;
    fn gdk_window_get_display(window: Ptr) -> Ptr;
    fn gdk_window_raise(window: Ptr);
    fn gdk_window_set_cursor(window: Ptr, cursor: Ptr);
}

#[link(name = "webkit2gtk-4.1")]
extern "C" {
    fn webkit_navigation_action_get_modifiers(action: Ptr) -> c_uint;
    fn webkit_navigation_action_get_mouse_button(action: Ptr) -> c_uint;
    fn webkit_navigation_action_get_navigation_type(action: Ptr) -> c_int;
    fn webkit_navigation_action_is_redirect(action: Ptr) -> c_int;
    fn webkit_navigation_policy_decision_get_navigation_action(decision: Ptr) -> Ptr;
    fn webkit_web_view_get_type() -> usize;
    fn webkit_web_view_can_go_back(view: Ptr) -> c_int;
    fn webkit_web_view_can_go_forward(view: Ptr) -> c_int;
    fn webkit_web_view_get_back_forward_list(view: Ptr) -> Ptr;
    fn webkit_web_view_go_back(view: Ptr);
    fn webkit_web_view_go_forward(view: Ptr);
    fn webkit_web_view_reload(view: Ptr);
    fn webkit_web_view_set_is_muted(view: Ptr, muted: c_int);
}

// The C library, which the standard library links.
extern "C" {
    fn access(path: *const c_char, mode: c_int) -> c_int;
    fn getuid() -> c_uint;
}

/// The C object behind a gtk-rs wrapper. Wrappers are `repr(transparent)` over that pointer, and
/// the trait with `as_ptr` would need a direct dependency on `glib`.
fn object_ptr<T>(object: &T) -> Ptr {
    const { assert!(size_of::<T>() == size_of::<Ptr>()) };
    unsafe { std::mem::transmute_copy(object) }
}

/// Runs `action` on the UI thread with the webview's `WebKitWebView`.
fn with_view(wv: &Webview, action: impl FnOnce(Ptr) + Send + 'static) -> tauri::Result<()> {
    wv.with_webview(move |view| {
        let view = view.inner();
        action(object_ptr(&view));
    })
}

/// Runs `action` on the UI thread with the window's `GtkWindow`.
fn with_gtk_window(window: &Window, action: impl FnOnce(Ptr) + Send + 'static) {
    let target = window.clone();
    let _ = window.app_handle().run_on_main_thread(move || {
        if let Ok(gtk_window) = target.gtk_window() {
            action(object_ptr(&gtk_window));
        }
    });
}

// ---- Signals ----

type EventHandler = Box<dyn Fn(Ptr, Ptr) -> bool>;

unsafe extern "C" fn run_event_handler(widget: Ptr, event: Ptr, data: Ptr) -> c_int {
    let handler = &*data.cast::<EventHandler>();
    c_int::from(handler(widget, event))
}

unsafe extern "C" fn drop_boxed<T>(data: Ptr, _closure: Ptr) {
    drop(Box::from_raw(data.cast::<T>()));
}

/// Connects `callback`, whose C signature must match `signal`, and frees `data` with the object.
unsafe fn connect<T>(instance: Ptr, signal: &CStr, callback: Callback, data: T) {
    let data = Box::into_raw(Box::new(data)).cast();
    g_signal_connect_data(
        instance,
        signal.as_ptr(),
        Some(callback),
        data,
        Some(drop_boxed::<T>),
        0,
    );
}

/// `handler` gets the widget and the `GdkEvent`; returning true keeps the event from the page.
unsafe fn connect_event(widget: Ptr, signal: &CStr, handler: impl Fn(Ptr, Ptr) -> bool + 'static) {
    let callback = std::mem::transmute::<unsafe extern "C" fn(Ptr, Ptr, Ptr) -> c_int, Callback>(
        run_event_handler,
    );
    connect::<EventHandler>(widget, signal, callback, Box::new(handler));
}

// ---- Layout ----

/// `GtkLayout` that holds every webview. Tauri stacks child webviews in a vertical box, where
/// wry ignores positions and sizes.
static LAYOUT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

/// Must run on the UI thread, before the first webview is placed.
pub fn init_layout(window: &Window) -> tauri::Result<()> {
    let container = window.default_vbox()?;
    unsafe {
        let layout = gtk_layout_new(null_mut(), null_mut());
        gtk_box_pack_start(object_ptr(&container), layout, 1, 1, 0);
        // `gtk_widget_show_all` on the window would otherwise show the hidden tabs.
        gtk_widget_set_no_show_all(layout, 1);
        gtk_widget_show(layout);
        LAYOUT.store(layout, Ordering::Release);
    }
    Ok(())
}

/// Moves a webview inside the window, in logical pixels.
pub fn place_webview(wv: &Webview, x: f64, y: f64, width: f64, height: f64) -> tauri::Result<()> {
    with_view(wv, move |view| unsafe {
        let layout = LAYOUT.load(Ordering::Acquire);
        if layout.is_null() {
            return;
        }
        let (x, y) = (x.round() as c_int, y.round() as c_int);
        gtk_widget_set_size_request(
            view,
            (width.round() as c_int).max(1),
            (height.round() as c_int).max(1),
        );
        let parent = gtk_widget_get_parent(view);
        if parent == layout {
            gtk_layout_move(layout, view, x, y);
            return;
        }
        g_object_ref(view);
        if !parent.is_null() {
            gtk_container_remove(parent, view);
        }
        gtk_layout_put(layout, view, x, y);
        g_object_unref(view);
        attach_window_resize(view);
    })
}

/// There is no window clipping here: the widened sidebar only has to be above the page and the titlebar.
pub fn clip_webview(wv: &Webview, rects: Option<Vec<ClipRect>>) {
    if rects.is_none() {
        return;
    }
    let _ = with_view(wv, |view| unsafe {
        let window = gtk_widget_get_window(view);
        if !window.is_null() {
            gdk_window_raise(window);
        }
    });
}

/// The window has no system border and the webviews cover it, so they start the edge drags.
unsafe fn attach_window_resize(view: Ptr) {
    let edge_at = |view: Ptr, event: Ptr| unsafe {
        let window = gtk_widget_get_toplevel(view);
        let (mut event_x, mut event_y) = (0.0, 0.0);
        let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
        if window.is_null()
            || gtk_window_is_maximized(window) != 0
            || gdk_event_get_coords(event, &mut event_x, &mut event_y) == 0
            || gtk_widget_translate_coordinates(
                view,
                window,
                event_x as c_int,
                event_y as c_int,
                &mut x,
                &mut y,
            ) == 0
        {
            return None;
        }
        gtk_window_get_size(window, &mut width, &mut height);
        xdg::resize_edge(x, y, width, height)
    };

    connect_event(view, c"button-press-event", move |view, event| {
        let mut button = 0;
        if gdk_event_get_button(event, &mut button) == 0 || button != 1 {
            return false;
        }
        let Some((edge, _)) = edge_at(view, event) else {
            return false;
        };
        let (mut root_x, mut root_y) = (0.0, 0.0);
        gdk_event_get_root_coords(event, &mut root_x, &mut root_y);
        gtk_window_begin_resize_drag(
            gtk_widget_get_toplevel(view),
            edge,
            1,
            root_x as c_int,
            root_y as c_int,
            gdk_event_get_time(event),
        );
        true
    });

    let shown_edge = Cell::new(None);
    connect_event(view, c"motion-notify-event", move |view, event| {
        const ANY_BUTTON: c_uint = 0x1f00;
        let mut state = 0;
        gdk_event_get_state(event, &mut state);
        // Never interrupts a text selection or a drag inside the page.
        let edge = edge_at(view, event).filter(|_| state & ANY_BUTTON == 0);
        if shown_edge.replace(edge.map(|(edge, _)| edge)) == edge.map(|(edge, _)| edge) {
            return edge.is_some();
        }
        let window = gtk_widget_get_window(view);
        let cursor = edge.and_then(|(_, name)| CString::new(name).ok());
        let cursor = cursor.map_or(null_mut(), |name| {
            gdk_cursor_new_from_name(gdk_window_get_display(window), name.as_ptr())
        });
        gdk_window_set_cursor(window, cursor);
        if !cursor.is_null() {
            g_object_unref(cursor);
        }
        edge.is_some()
    });
}

// ---- Window ----

pub fn is_window_really_visible(window: &Window) -> bool {
    window.is_visible().unwrap_or(false)
}

pub fn hide_window_reliable(window: &Window) {
    with_gtk_window(window, |window| unsafe { gtk_widget_hide(window) });
}

pub fn show_window_reliable(window: &Window) {
    with_gtk_window(window, |window| unsafe {
        gtk_widget_show(window);
        gtk_window_deiconify(window);
        gtk_window_present(window);
    });
}

/// Returns whether the copy was handed to the UI thread.
pub fn copy_text_to_clipboard(window: &Window, text: &str) -> bool {
    let Ok(len) = c_int::try_from(text.len()) else {
        return false;
    };
    let text = text.to_owned();
    window
        .app_handle()
        .run_on_main_thread(move || unsafe {
            let clipboard = gtk_clipboard_get(gdk_atom_intern(c"CLIPBOARD".as_ptr(), 0));
            if !clipboard.is_null() {
                gtk_clipboard_set_text(clipboard, text.as_ptr().cast(), len);
            }
        })
        .is_ok()
}

// ---- Webviews ----

pub fn suspend_webview(wv: &Webview) {
    let _ = wv.hide();
    let _ = with_view(wv, |view| unsafe { webkit_web_view_set_is_muted(view, 1) });
}

pub fn resume_webview(wv: &Webview) {
    let _ = with_view(wv, |view| unsafe { webkit_web_view_set_is_muted(view, 0) });
}

pub fn set_keep_alive_low_memory(_wv: &Webview, _low: bool) {}

pub fn trim_process_working_set() {}

pub fn capture_webview_preview(
    _wv: &Webview,
    _is_current: impl FnOnce() -> bool + Send + 'static,
    on_complete: impl FnOnce(Option<Vec<u8>>) + Send + 'static,
) {
    on_complete(None);
}

/// Only reports preview changes, and there are no previews here.
pub fn post_webview_message(_wv: &Webview, _message: String) {}

pub fn focus_visible_webview(
    wv: &Webview,
    on_focus: impl FnOnce(bool) + Send + 'static,
) -> tauri::Result<()> {
    on_focus(wv.set_focus().is_ok());
    Ok(())
}

pub fn perform_webview_navigation(wv: &Webview, action: NavAction) {
    let _ = with_view(wv, move |view| unsafe {
        match action {
            NavAction::Back => webkit_web_view_go_back(view),
            NavAction::Forward => webkit_web_view_go_forward(view),
            NavAction::Reload => webkit_web_view_reload(view),
        }
    });
}

/// `GDK_CONTROL_MASK`.
const CONTROL: c_uint = 1 << 2;

unsafe fn modifiers(event: Ptr) -> (bool, bool, bool, bool) {
    const SHIFT: c_uint = 1;
    const ALT: c_uint = 1 << 3;
    const SUPER: c_uint = (1 << 6) | (1 << 26);
    let mut state = 0;
    gdk_event_get_state(event, &mut state);
    (
        state & CONTROL != 0,
        state & ALT != 0,
        state & SHIFT != 0,
        state & SUPER != 0,
    )
}

unsafe fn event_key(event: Ptr) -> Option<u32> {
    let (mut keyval, mut keycode) = (0, 0);
    gdk_event_get_keyval(event, &mut keyval);
    gdk_event_get_keycode(event, &mut keycode);
    xdg::virtual_key(keyval, keycode)
}

thread_local! {
    /// Last tab key pressed in any webview and when. Opening or closing a tab moves the focus to another
    /// webview, which then receives the repeats of the same key press.
    static HELD_TAB_KEY: Cell<Option<(u32, Instant)>> = const { Cell::new(None) };
}

/// GDK does not mark key repeats. The time limit covers a release that went to another window.
fn is_repeated_tab_key(vk: u32) -> bool {
    let now = Instant::now();
    HELD_TAB_KEY
        .replace(Some((vk, now)))
        .is_some_and(|(key, at)| key == vk && now.duration_since(at) < Duration::from_secs(1))
}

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
    const PIN_KEY: u32 = b'P' as u32;

    let app = app.clone();
    let label = wv.label().to_owned();
    let is_editor = label == "app-editor";
    let on_shortcut = Arc::new(on_shortcut);
    let _ = with_view(wv, move |view| unsafe {
        let run = Rc::new({
            let app = app.clone();
            move |action| {
                let (app, label, on_shortcut) = (app.clone(), label.clone(), on_shortcut.clone());
                tauri::async_runtime::spawn(async move { on_shortcut(&app, &label, action) });
            }
        });
        // GDK does not mark key repeats, so remember whether the pin key is still down.
        let pin_held = Rc::new(Cell::new(false));
        let release_pin = pin_held.clone();
        connect_event(view, c"key-release-event", move |_, event| {
            HELD_TAB_KEY.set(None);
            if event_key(event) == Some(PIN_KEY) {
                release_pin.set(false);
            }
            false
        });
        let release_pin = pin_held.clone();
        connect_event(view, c"focus-out-event", move |_, _| {
            release_pin.set(false);
            false
        });

        let run_key = run.clone();
        connect_event(view, c"key-press-event", move |_, event| {
            let Some(vk) = event_key(event) else {
                return false;
            };
            let (ctrl, alt, shift, win) = modifiers(event);
            let action = if ctrl && shift && !alt && !win && vk == PIN_KEY {
                if pin_held.replace(true) {
                    return true;
                }
                Some(ShortcutAction::ToggleAlwaysOnTop)
            } else if is_editor {
                None
            } else {
                let zoom = match (vk, shift) {
                    _ if !is_content || !ctrl || alt || win => None,
                    (0xBB, _) | (0x6B, false) => Some(ZoomStep::In),
                    (0xBD | 0x6D, false) => Some(ZoomStep::Out),
                    (0x30 | 0x60, false) => Some(ZoomStep::Reset),
                    _ => None,
                };
                zoom.map(ShortcutAction::Zoom)
                    .or_else(|| resolve_shortcut(app_count_fn(&app), vk, ctrl, alt, shift))
            };
            let handled = action.is_some();
            if let Some(action) = action {
                if action.ignores_key_repeat() && is_repeated_tab_key(vk) {
                    return true;
                }
                run_key(action);
            }
            handled
        });

        if !is_content {
            return;
        }
        let scrolled = Cell::new(0.0);
        connect_event(view, c"scroll-event", move |_, event| {
            let (ctrl, alt, _, win) = modifiers(event);
            if !ctrl || alt || win {
                scrolled.set(0.0);
                return false;
            }
            let (mut direction, mut dx, mut dy) = (0, 0.0, 0.0);
            if gdk_event_get_scroll_direction(event, &mut direction) != 0 {
                dy = match direction {
                    0 => -1.0,
                    1 => 1.0,
                    _ => 0.0,
                };
            } else {
                gdk_event_get_scroll_deltas(event, &mut dx, &mut dy);
            }
            // Touchpads send many small steps.
            let total = scrolled.get() + dy;
            if total.abs() < 1.0 {
                scrolled.set(total);
                return true;
            }
            scrolled.set(0.0);
            run(ShortcutAction::Zoom(if total < 0.0 {
                ZoomStep::In
            } else {
                ZoomStep::Out
            }));
            true
        });
    });
}

thread_local! {
    /// The link whose navigation WebKitGTK is asking about right now.
    static CLICKED_LINK: Cell<Option<NewWindowIntent>> = const { Cell::new(None) };
}

/// Runs before wry's `decide-policy` handler, which only passes on the address and keeps the signal from any
/// handler connected later.
unsafe extern "C" fn read_link_click(
    _hint: Ptr,
    count: c_uint,
    values: *const GValue,
    _data: Ptr,
) -> c_int {
    const NAVIGATION_ACTION: c_int = 0;
    const LINK_CLICKED: c_int = 0;
    CLICKED_LINK.set(None);
    // The web view, the decision and its type.
    if count == 3 && g_value_get_enum(values.add(2)) == NAVIGATION_ACTION {
        let action = webkit_navigation_policy_decision_get_navigation_action(g_value_get_object(
            values.add(1),
        ));
        if !action.is_null()
            && webkit_navigation_action_get_navigation_type(action) == LINK_CLICKED
            && webkit_navigation_action_is_redirect(action) == 0
        {
            let explicit = webkit_navigation_action_get_mouse_button(action) == 2
                || webkit_navigation_action_get_modifiers(action) & CONTROL != 0;
            CLICKED_LINK.set(Some(if explicit {
                NewWindowIntent::OpenNewTab
            } else {
                NewWindowIntent::ReuseActiveTab
            }));
        }
    }
    1
}

/// How the user clicked the link that is navigating, for `on_navigation`. `None` for anything else, such as
/// scripts, forms, redirects and frames that load by themselves.
pub fn take_clicked_link() -> Option<NewWindowIntent> {
    CLICKED_LINK.take()
}

/// Watches how links are clicked in a website: presses for links that ask for a new window, and the click
/// itself for the others.
pub fn attach_link_hook(wv: &Webview) {
    static HOOK: std::sync::Once = std::sync::Once::new();
    let _ = with_view(wv, |view| unsafe {
        // One hook serves every web view.
        HOOK.call_once(|| {
            let signal = g_signal_lookup(c"decide-policy".as_ptr(), webkit_web_view_get_type());
            g_signal_add_emission_hook(signal, 0, read_link_click, null_mut(), None);
        });
        connect_event(view, c"button-press-event", |_, event| {
            let mut button = 0;
            gdk_event_get_button(event, &mut button);
            let button = match button {
                1 => Button::Primary,
                2 => Button::Middle,
                3 => Button::Secondary,
                _ => return false,
            };
            record_press(button, modifiers(event).0);
            false
        });
        connect_event(view, c"key-press-event", |_, event| {
            const ENTER: [c_uint; 2] = [0xff0d, 0xff8d];
            let mut key = 0;
            gdk_event_get_keyval(event, &mut key);
            if ENTER.contains(&key) {
                record_press(Button::Primary, modifiers(event).0);
            }
            false
        });
    });
}

/// Zoom changes only through our own shortcuts here, which store the new value themselves.
pub fn attach_zoom_hook<F>(_app: &AppHandle, wv: &Webview, stored_factor: Option<f64>, _on_zoom: F)
where
    F: Fn(&AppHandle, &str, f64) + Send + 'static,
{
    let factor = stored_factor
        .and_then(sanitize_zoom)
        .unwrap_or(DEFAULT_ZOOM);
    if let Err(error) = wv.set_zoom(factor) {
        log_warn(format!(
            "Could not apply WebKitGTK zoom for '{}': {error}",
            wv.label()
        ));
    }
}

struct HistoryHook {
    view: Ptr,
    on_change: Box<dyn Fn(bool, bool)>,
}

unsafe extern "C" fn history_changed(_list: Ptr, _added: Ptr, _removed: Ptr, data: Ptr) {
    let hook = &*data.cast::<HistoryHook>();
    (hook.on_change)(
        webkit_web_view_can_go_back(hook.view) != 0,
        webkit_web_view_can_go_forward(hook.view) != 0,
    );
}

pub fn attach_history_hook<F>(app: &AppHandle, tab_id: String, wv: &Webview, on_history: F)
where
    F: Fn(&AppHandle, &str, bool, bool) + Send + Sync + 'static,
{
    let app = app.clone();
    let _ = with_view(wv, move |view| unsafe {
        let callback = std::mem::transmute::<unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr), Callback>(
            history_changed,
        );
        // The web view owns this list, so `view` is valid whenever the signal runs.
        connect(
            webkit_web_view_get_back_forward_list(view),
            c"changed",
            callback,
            HistoryHook {
                view,
                on_change: Box::new(move |back, forward| on_history(&app, &tab_id, back, forward)),
            },
        );
    });
}

type ProcessHandler = Box<dyn Fn(c_int)>;

unsafe extern "C" fn web_process_terminated(_view: Ptr, reason: c_int, data: Ptr) {
    let handler = &*data.cast::<ProcessHandler>();
    handler(reason);
}

pub fn attach_process_failed_hook<F>(app: &AppHandle, target_id: String, wv: &Webview, on_failed: F)
where
    F: Fn(&AppHandle, &str, ProcessFailedReport) + Send + Sync + 'static,
{
    let app = app.clone();
    let on_failed = Arc::new(on_failed);
    let _ = with_view(wv, move |view| unsafe {
        let callback = std::mem::transmute::<unsafe extern "C" fn(Ptr, c_int, Ptr), Callback>(
            web_process_terminated,
        );
        connect::<ProcessHandler>(
            view,
            c"web-process-terminated",
            callback,
            Box::new(move |reason| {
                let report = ProcessFailedReport {
                    kind_name: match reason {
                        0 => "WebProcessCrashed",
                        1 => "WebProcessExceededMemoryLimit",
                        _ => "WebProcessTerminated",
                    }
                    .to_owned(),
                    reason: Some(reason),
                    exit_code: None,
                    is_browser_process: false,
                    is_render_process: true,
                    is_unresponsive: false,
                };
                let (app, target_id, on_failed) =
                    (app.clone(), target_id.clone(), on_failed.clone());
                // The handler closes this webview, so leave its signal first.
                tauri::async_runtime::spawn(async move { on_failed(&app, &target_id, report) });
            }),
        );
    });
}

// ---- Single instance ----

/// Passed to the copy that starts after an update, while the old one is still closing.
const AFTER_UPDATE_ARG: &str = "--after-update";
const AFTER_UPDATE_WAIT: Duration = Duration::from_secs(10);

pub struct SingleInstanceGuard(Option<UnixListener>);

pub struct SingleInstanceWake(UnixListener);

impl SingleInstanceWake {
    pub fn start<F>(self, app: AppHandle, on_wake: F)
    where
        F: Fn(&AppHandle) + Send + Sync + 'static,
    {
        thread::spawn(move || {
            for connection in self.0.incoming() {
                match connection {
                    Ok(_) => on_wake(&app),
                    // For example too many open files; do not spin on it.
                    Err(_) => thread::sleep(Duration::from_secs(1)),
                }
            }
        });
    }
}

impl SingleInstanceGuard {
    pub fn take_wake_listener(&self) -> Option<SingleInstanceWake> {
        self.0.as_ref()?.try_clone().ok().map(SingleInstanceWake)
    }
}

/// Holds an abstract socket, which the kernel frees as soon as the process ends.
fn listen_or_wake(address: &SocketAddr, wait: Duration) -> Option<SingleInstanceGuard> {
    let deadline = Instant::now() + wait;
    loop {
        match UnixListener::bind_addr(address) {
            Ok(listener) => return Some(SingleInstanceGuard(Some(listener))),
            Err(error) if error.kind() != io::ErrorKind::AddrInUse => {
                return Some(SingleInstanceGuard(None));
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            Err(_) => {
                let _ = UnixStream::connect_addr(address);
                return None;
            }
        }
    }
}

pub fn acquire_single_instance(
    mutex_name: &str,
    _window_title: &str,
) -> Option<SingleInstanceGuard> {
    // Abstract names are shared by every user on the machine.
    let name = format!("{}-{}", mutex_name.replace('\\', "-"), unsafe { getuid() });
    let Ok(address) = SocketAddr::from_abstract_name(name) else {
        return Some(SingleInstanceGuard(None));
    };
    let updated = std::env::args_os().any(|arg| arg == AFTER_UPDATE_ARG);
    listen_or_wake(
        &address,
        if updated {
            AFTER_UPDATE_WAIT
        } else {
            Duration::ZERO
        },
    )
}

// ---- AppImage and other programs ----

/// The mounted AppImage this process runs from. Another AppImage's variables are ignored.
fn running_app_dir() -> Option<OsString> {
    let app_dir = std::env::var_os("APPDIR").filter(|dir| !dir.is_empty())?;
    let root = fs::canonicalize(&app_dir).ok()?;
    let exe = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    (root != Path::new("/") && exe.starts_with(root)).then_some(app_dir)
}

/// True for an absolute path to a regular file without links or `..` in it.
fn is_plain_file(path: &Path) -> bool {
    path.is_absolute()
        && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
        && fs::canonicalize(path).is_ok_and(|real| real.as_os_str() == path.as_os_str())
}

fn is_writable(path: &Path) -> bool {
    const W_OK: c_int = 2;
    CString::new(path.as_os_str().as_bytes())
        .is_ok_and(|path| unsafe { access(path.as_ptr(), W_OK) } == 0)
}

fn appimage_path() -> Option<PathBuf> {
    running_app_dir()?;
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| is_plain_file(path))
}

/// The running AppImage, if an update can replace it.
pub fn writable_appimage() -> Option<PathBuf> {
    appimage_path().filter(|path| can_replace(path))
}

pub fn can_replace(path: &Path) -> bool {
    is_plain_file(path) && is_writable(path) && path.parent().is_some_and(is_writable)
}

/// `program` without the AppImage's own library and theme settings.
fn host_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    if let Some(app_dir) = running_app_dir().as_ref().and_then(|dir| dir.to_str()) {
        for (name, value) in xdg::host_environment(std::env::vars_os(), app_dir) {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }
    command
}

pub fn restart_after_update(appimage: &Path) -> io::Result<()> {
    host_command(appimage).arg(AFTER_UPDATE_ARG).spawn()?;
    Ok(())
}

/// Runs `xdg-open` directly, never through a shell.
fn xdg_open(target: &std::ffi::OsStr) -> Result<(), String> {
    let mut child = host_command("xdg-open")
        .arg(target)
        .spawn()
        .map_err(|error| format!("Could not run xdg-open: {error}"))?;
    // It can keep running as long as the opened app, so a late failure only reaches the log.
    thread::spawn(move || {
        if let Ok(status) = child.wait() {
            if !status.success() {
                log_warn(format!("xdg-open failed: {status}"));
            }
        }
    });
    Ok(())
}

pub fn open_in_system_browser(url: &Url) -> Result<(), String> {
    if !xdg::is_https_url(url) {
        return Err("Only https:// links can open in the browser.".to_owned());
    }
    xdg_open(url.as_str().as_ref())
}

pub fn open_folder_in_file_manager(dir: &Path) {
    if dir.is_absolute() && dir.is_dir() {
        if let Err(error) = xdg_open(dir.as_os_str()) {
            log_warn(error);
        }
    }
}

// ---- Launch at startup ----

/// XDG autostart: a `.desktop` file that the desktop runs at login.
pub mod autostart {
    use super::*;

    fn entry_path(brand: &str) -> io::Result<PathBuf> {
        xdg::autostart_dir(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
        .map(|dir| dir.join(xdg::autostart_file_name(brand)))
        .ok_or_else(|| io::Error::other("Could not find the autostart folder."))
    }

    fn entry(brand: &str) -> io::Result<String> {
        // The mounted executable disappears when the app closes, so start the AppImage itself.
        let executable = if running_app_dir().is_some() {
            appimage_path()
        } else {
            std::env::current_exe().ok()
        };
        let executable = executable
            .ok_or_else(|| io::Error::other("Could not find the LOA Dock executable."))?;
        let executable = executable
            .to_str()
            .ok_or_else(|| io::Error::other("The executable path is not valid Unicode."))?;
        xdg::autostart_entry(brand, executable).map_err(io::Error::other)
    }

    pub fn is_enabled(brand: &str) -> io::Result<bool> {
        matches(&entry_path(brand)?, &entry(brand)?)
    }

    pub fn set_enabled(brand: &str, enabled: bool) -> io::Result<()> {
        let path = entry_path(brand)?;
        if enabled {
            write(&path, &entry(brand)?)
        } else {
            remove(&path)
        }
    }

    pub(super) fn matches(path: &Path, entry: &str) -> io::Result<bool> {
        match fs::read(path) {
            Ok(saved) => Ok(saved == entry.as_bytes()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Replaces the file in one step, so a crash never leaves half an entry.
    pub(super) fn write(path: &Path, entry: &str) -> io::Result<()> {
        let dir = path.parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(dir)?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .and_then(|mut file| {
                file.write_all(entry.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&temp, path));
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }

    pub(super) fn remove(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

// ---- HTTP ----

/// HTTPS downloads through libsoup, the network library WebKitGTK uses.
pub mod http {
    use super::*;

    #[repr(C)]
    struct GError {
        domain: u32,
        code: c_int,
        message: *mut c_char,
    }

    #[link(name = "glib-2.0")]
    extern "C" {
        fn g_error_free(error: *mut GError);
        fn g_main_context_new() -> Ptr;
        fn g_main_context_pop_thread_default(context: Ptr);
        fn g_main_context_push_thread_default(context: Ptr);
        fn g_main_context_unref(context: Ptr);
    }

    #[link(name = "gio-2.0")]
    extern "C" {
        fn g_input_stream_read(
            stream: Ptr,
            buffer: Ptr,
            count: usize,
            cancellable: Ptr,
            error: *mut *mut GError,
        ) -> isize;
    }

    #[link(name = "soup-3.0")]
    extern "C" {
        fn soup_message_add_flags(message: Ptr, flags: c_uint);
        fn soup_message_get_request_headers(message: Ptr) -> Ptr;
        fn soup_message_get_response_headers(message: Ptr) -> Ptr;
        fn soup_message_get_status(message: Ptr) -> c_uint;
        fn soup_message_headers_append(headers: Ptr, name: *const c_char, value: *const c_char);
        fn soup_message_headers_get_one(headers: Ptr, name: *const c_char) -> *const c_char;
        fn soup_message_new(method: *const c_char, uri: *const c_char) -> Ptr;
        fn soup_session_abort(session: Ptr);
        fn soup_session_new() -> Ptr;
        fn soup_session_send(
            session: Ptr,
            message: Ptr,
            cancellable: Ptr,
            error: *mut *mut GError,
        ) -> Ptr;
        fn soup_session_set_timeout(session: Ptr, seconds: c_uint);
        fn soup_session_set_user_agent(session: Ptr, user_agent: *const c_char);
    }

    unsafe fn take_error(error: *mut GError) -> io::Error {
        if error.is_null() {
            return io::Error::other("unknown error");
        }
        let message = if (*error).message.is_null() {
            "unknown error".to_owned()
        } else {
            CStr::from_ptr((*error).message)
                .to_string_lossy()
                .into_owned()
        };
        g_error_free(error);
        io::Error::other(message)
    }

    /// One response, read as a stream. Everything stays on the thread that sent the request.
    pub struct Response {
        context: Ptr,
        session: Ptr,
        message: Ptr,
        stream: Ptr,
    }

    impl Response {
        /// Sends a GET request without following redirects. `seconds` limits each network wait.
        pub fn get(
            url: &Url,
            user_agent: &str,
            headers: &[(&CStr, &CStr)],
            seconds: u32,
        ) -> io::Result<Self> {
            const NO_REDIRECT: c_uint = 1 << 1;
            let uri = CString::new(url.as_str())?;
            let user_agent = CString::new(user_agent)?;
            unsafe {
                // Keeps the session's timers off the UI thread's main loop.
                let context = g_main_context_new();
                g_main_context_push_thread_default(context);
                let mut response = Self {
                    context,
                    session: soup_session_new(),
                    message: soup_message_new(c"GET".as_ptr(), uri.as_ptr()),
                    stream: null_mut(),
                };
                if response.message.is_null() {
                    return Err(io::Error::other("invalid URL"));
                }
                soup_session_set_timeout(response.session, seconds);
                soup_session_set_user_agent(response.session, user_agent.as_ptr());
                soup_message_add_flags(response.message, NO_REDIRECT);
                let request_headers = soup_message_get_request_headers(response.message);
                for (name, value) in headers {
                    soup_message_headers_append(request_headers, name.as_ptr(), value.as_ptr());
                }
                let mut error = null_mut();
                response.stream =
                    soup_session_send(response.session, response.message, null_mut(), &mut error);
                if response.stream.is_null() {
                    return Err(take_error(error));
                }
                Ok(response)
            }
        }

        pub fn status(&self) -> u32 {
            unsafe { soup_message_get_status(self.message) }
        }

        pub fn location(&self) -> Option<String> {
            unsafe {
                let headers = soup_message_get_response_headers(self.message);
                let value = soup_message_headers_get_one(headers, c"Location".as_ptr());
                (!value.is_null())
                    .then(|| CStr::from_ptr(value).to_str().ok().map(str::to_owned))
                    .flatten()
            }
        }
    }

    impl Read for Response {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let mut error = null_mut();
            let read = unsafe {
                g_input_stream_read(
                    self.stream,
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    null_mut(),
                    &mut error,
                )
            };
            usize::try_from(read).map_err(|_| unsafe { take_error(error) })
        }
    }

    impl Drop for Response {
        fn drop(&mut self) {
            unsafe {
                if !self.stream.is_null() {
                    g_object_unref(self.stream);
                }
                if !self.message.is_null() {
                    g_object_unref(self.message);
                }
                soup_session_abort(self.session);
                g_object_unref(self.session);
                g_main_context_pop_thread_default(self.context);
                g_main_context_unref(self.context);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = fs::canonicalize(std::env::temp_dir())
                .unwrap()
                .join(format!("loa-dock-linux-{name}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn autostart_entry_is_written_checked_and_removed() {
        let dir = TestDir::new("autostart");
        let path = dir.0.join("config/autostart/loa-dock.desktop");
        let entry = xdg::autostart_entry("LOA Dock", "/opt/loa-dock").unwrap();
        assert!(!autostart::matches(&path, &entry).unwrap());
        autostart::write(&path, &entry).unwrap();
        assert!(autostart::matches(&path, &entry).unwrap());

        // An entry for an older location counts as off, and turning it on replaces it.
        let moved = xdg::autostart_entry("LOA Dock", "/opt/new/loa-dock").unwrap();
        assert!(!autostart::matches(&path, &moved).unwrap());
        autostart::write(&path, &moved).unwrap();
        assert!(autostart::matches(&path, &moved).unwrap());
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        autostart::remove(&path).unwrap();
        autostart::remove(&path).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn only_a_plain_file_can_be_replaced() {
        let dir = TestDir::new("replace");
        let file = dir.0.join("LOA-Dock.AppImage");
        fs::write(&file, "x").unwrap();
        assert!(can_replace(&file));
        assert!(!can_replace(&dir.0));
        assert!(!can_replace(&dir.0.join("missing")));
        assert!(!can_replace(Path::new("LOA-Dock.AppImage")));
        assert!(!can_replace(
            &dir.0
                .join("../")
                .join(dir.0.file_name().unwrap())
                .join("LOA-Dock.AppImage")
        ));

        let link = dir.0.join("link.AppImage");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(!can_replace(&link));
        let folder_link = dir.0.join("folder");
        std::os::unix::fs::symlink(&dir.0, &folder_link).unwrap();
        assert!(!can_replace(&folder_link.join("LOA-Dock.AppImage")));
    }

    #[test]
    fn tests_do_not_count_as_running_from_an_appimage() {
        assert!(writable_appimage().is_none());
    }

    #[test]
    fn a_second_instance_wakes_the_first_and_exits() {
        let name = format!("loa-dock-test-{}", std::process::id());
        let address = SocketAddr::from_abstract_name(name).unwrap();
        let first = listen_or_wake(&address, Duration::ZERO).unwrap();
        let wake = first.take_wake_listener().unwrap();
        assert!(listen_or_wake(&address, Duration::ZERO).is_none());
        wake.0.accept().unwrap();

        // After an update, the new copy waits for the old one to close.
        let closing = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop((first, wake));
        });
        assert!(listen_or_wake(&address, Duration::from_secs(10)).is_some());
        closing.join().unwrap();
    }
}
