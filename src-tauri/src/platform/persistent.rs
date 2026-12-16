use crate::{
    config::{
        ensure_loa_logs_hardlink, https_origin, is_persistent_read_files_eligible_url,
        same_https_origin, same_read_path, sanitize_read_file, AppConfigEntry,
        MAX_PERSISTENT_READ_FILES,
    },
    logging::log_warn,
    security::evaluate_file_permission,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    path::Path,
    rc::{Rc, Weak},
    sync::Arc,
};
use tauri::{webview::PermissionResponse, Url, Webview};
use webview2_com::{
    CoTaskMemPWSTR, ContentLoadingEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, PermissionRequestedEventHandler,
    SetPermissionStateCompletedHandler, WebMessageReceivedEventHandler,
};
use windows_core::{IUnknown, IUnknown_Vtbl, Interface, BOOL, GUID, HRESULT, HSTRING, PWSTR};

const SHIM: &str = include_str!("../persistent-read-files.js");

thread_local! {
    // WebView2 callbacks and revoke run on the UI thread. Native listeners own the grants.
    static LIVE_GRANTS: RefCell<HashMap<String, Weak<Grant>>> = RefCell::default();
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const GUID,
        outer: *mut c_void,
        class_context: u32,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, length: u32, flags: u32) -> i32;
}

// COM vtable prefixes from the Windows SDK. The pinned direct dependency exposes windows-core.
windows_core::imp::define_interface!(
    IFileOpenDialog,
    FileOpenDialogVtbl,
    0xd57c7288_d4ad_4768_be02_9d969532d960
);
windows_core::imp::define_interface!(
    IShellItem,
    ShellItemVtbl,
    0x43826d1e_e718_42ee_bc55_a1e261c37bfe
);

#[repr(C)]
pub struct FileOpenDialogVtbl {
    unknown: IUnknown_Vtbl,
    show: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    before_options: [usize; 5],
    set_options: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    get_options: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    before_result: [usize; 9],
    get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
pub struct ShellItemVtbl {
    unknown: IUnknown_Vtbl,
    before_name: [usize; 2],
    get_display_name: unsafe extern "system" fn(*mut c_void, i32, *mut PWSTR) -> HRESULT,
}

pub fn pick_persistent_read_file() -> Result<Option<String>, String> {
    // A fresh helper thread owns both the STA and dialog; no UI-thread wait or disabled parent.
    unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2 | 0x4) }
        .ok()
        .map_err(|_| "Could not initialize the file picker apartment.")?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _apartment = Apartment;
    const FILE_OPEN_DIALOG: GUID = GUID::from_u128(0xdc1c5a9c_e88a_4dde_a5a1_60f82a20aef7);
    const CLSCTX_INPROC_SERVER: u32 = 1;
    const FOS_NOCHANGEDIR: u32 = 0x8;
    const FOS_FORCEFILESYSTEM: u32 = 0x40;
    const FOS_PATHMUSTEXIST: u32 = 0x800;
    const FOS_FILEMUSTEXIST: u32 = 0x1000;
    const SIGDN_FILESYSPATH: i32 = 0x8005_8000_u32 as i32;
    const CANCELED: HRESULT = HRESULT(0x8007_04c7_u32 as i32);

    let pick = || -> windows_core::Result<Option<String>> {
        unsafe {
            let mut raw = std::ptr::null_mut();
            CoCreateInstance(
                &FILE_OPEN_DIALOG,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IFileOpenDialog::IID,
                &mut raw,
            )
            .ok()?;
            let dialog = IFileOpenDialog::from_raw(raw);
            let vtbl = dialog.vtable();
            let mut options = 0;
            (vtbl.get_options)(raw, &mut options).ok()?;
            (vtbl.set_options)(
                raw,
                options
                    | FOS_FORCEFILESYSTEM
                    | FOS_FILEMUSTEXIST
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR,
            )
            .ok()?;
            let result = (vtbl.show)(raw, std::ptr::null_mut());
            if result == CANCELED {
                return Ok(None);
            }
            result.ok()?;
            let mut item = std::ptr::null_mut();
            (vtbl.get_result)(raw, &mut item).ok()?;
            let shell_item = IShellItem::from_raw(item);
            let vtbl = shell_item.vtable();
            let mut path = PWSTR::null();
            let result = (vtbl.get_display_name)(item, SIGDN_FILESYSPATH, &mut path);
            let _owned = CoTaskMemPWSTR::from(path);
            result.ok()?;
            if path.is_null() {
                return Err(windows_core::Error::from_hresult(HRESULT(
                    0x8000_4003_u32 as i32,
                )));
            }
            path.to_string()
                .map(Some)
                .map_err(|_| windows_core::Error::from_hresult(HRESULT(0x8007_0057_u32 as i32)))
        }
    };
    let Some(raw) = pick().map_err(|_| "Could not open or read the Windows file picker.")? else {
        return Ok(None);
    };
    sanitize_read_file(&raw)
        .filter(|path| is_regular_read_file(path))
        .map(Some)
        .ok_or_else(|| "Select a regular file using its full Windows path.".to_owned())
}

pub fn is_regular_read_file(path: &str) -> bool {
    if sanitize_read_file(path).as_deref() != Some(path) {
        return false;
    }
    let Ok(canonical) = Path::new(path).canonicalize() else {
        return false;
    };
    canonical
        .to_str()
        .and_then(sanitize_read_file)
        .is_some_and(|resolved| same_read_path(path, &resolved))
        && canonical.metadata().is_ok_and(|m| m.is_file())
}

fn new_nonce() -> Option<String> {
    let mut bytes = [0u8; 16];
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG
    (unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), 16, 2) } == 0)
        .then(|| bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn grant_credentials() -> Option<(String, String)> {
    let nonce = new_nonce()?;
    let host_token = new_nonce()?;
    (nonce != host_token).then_some((nonce, host_token))
}

fn script(
    origin: &str,
    nonce: &str,
    host_token: &str,
    names: &[&str],
    auto_link_available: bool,
) -> String {
    let args = [
        serde_json::json!(origin),
        serde_json::json!(nonce),
        serde_json::json!(host_token),
        serde_json::json!(names),
        serde_json::json!(auto_link_available),
    ];
    let args = args.map(|value| {
        value
            .to_string()
            .replace('<', "\\u003c")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029")
    });
    format!(
        "{}({}, {}, {}, {}, {});",
        SHIM.trim_end(),
        args[0],
        args[1],
        args[2],
        args[3],
        args[4],
    )
}

pub fn has_encounters_db(files: &[String]) -> bool {
    files.iter().any(|path| {
        let name = &path[path.rfind('\\').map_or(0, |index| index + 1)..];
        name.eq_ignore_ascii_case("encounters.db")
    })
}

fn host_message(kind: &str, host_token: &str, navigation: Option<&str>) -> HSTRING {
    let mut json = serde_json::json!({"type": kind, "hostToken": host_token});
    if let Some(navigation) = navigation {
        json["navigation"] = serde_json::json!(navigation);
    }
    HSTRING::from(json.to_string())
}

fn uniquely_named_files(files: &[String]) -> Vec<(&str, &str)> {
    let name = |path: &str| path.rfind('\\').map_or(0, |index| index + 1);
    files
        .iter()
        .filter_map(|path| {
            let filename = &path[name(path)..];
            let key = filename.to_lowercase();
            let unique = files
                .iter()
                .filter(|other| {
                    let other_name = &other[name(other)..];
                    other_name.to_lowercase() == key || same_read_path(filename, other_name)
                })
                .count()
                == 1;
            unique.then_some((path.as_str(), filename))
        })
        .collect()
}

fn read_string(read: impl FnOnce(&mut PWSTR) -> windows_core::Result<()>) -> Option<String> {
    let mut value = PWSTR::null();
    let result = read(&mut value);
    let _owned = CoTaskMemPWSTR::from(value);
    (result.is_ok() && !value.is_null())
        .then(|| unsafe { value.to_string().ok() })
        .flatten()
}

fn source(core: &ICoreWebView2) -> Option<Url> {
    read_string(|value| unsafe { core.Source(value) }).and_then(|s| Url::parse(&s).ok())
}

fn preferred_origin(core: &ICoreWebView2, configured: &Url) -> bool {
    source(core).is_some_and(|url| same_https_origin(&url, configured))
}

fn attach_permission(
    core: &ICoreWebView2,
    current: impl Fn() -> Option<AppConfigEntry> + 'static,
) -> windows_core::Result<()> {
    unsafe {
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else {
                    return Ok(());
                };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                if kind != COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE {
                    return Ok(());
                }
                let save_disabled = args
                    .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
                    .and_then(|args| args.SetSavesInProfile(false))
                    .is_ok();
                let request =
                    read_string(|value| args.Uri(value)).and_then(|s| Url::parse(&s).ok());
                let mut initiated = BOOL(0);
                let user_initiated =
                    args.IsUserInitiated(&mut initiated).is_ok() && initiated.as_bool();
                let decision = evaluate_file_permission(
                    current().as_ref(),
                    request.as_ref(),
                    source(&core).as_ref(),
                    user_initiated,
                );
                let state = if save_disabled && decision == PermissionResponse::Default {
                    COREWEBVIEW2_PERMISSION_STATE_DEFAULT
                } else {
                    COREWEBVIEW2_PERMISSION_STATE_DENY
                };
                args.SetState(state)?;
                if let Ok(args) = args.cast::<ICoreWebView2PermissionRequestedEventArgs2>() {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut 0,
        )
    }
}

#[derive(serde::Deserialize)]
struct ReadyMessage {
    #[serde(rename = "type")]
    kind: String,
    nonce: String,
    navigation: Option<String>,
}

impl ReadyMessage {
    fn parse(web_message: &str) -> Option<Self> {
        (web_message.len() <= 256)
            .then(|| serde_json::from_str(web_message).ok())
            .flatten()
    }

    fn is_ready(&self, nonce: &str, navigation: &str) -> bool {
        self.kind == "loa-read-files-ready"
            && self.nonce == nonce
            && self.navigation.as_deref() == Some(navigation)
    }
}

struct Grant {
    webview: Webview,
    label: String,
    configured: Url,
    files: RefCell<Vec<String>>,
    nonce: String,
    host_token: String,
    pending_navigation: Cell<Option<u64>>,
    committed_navigation: Cell<Option<u64>>,
    challenged_navigation: Cell<Option<u64>>,
    ready_navigation: Cell<Option<u64>>,
    auto_link_in_flight: Cell<bool>,
    current: Box<dyn Fn() -> Option<AppConfigEntry>>,
    persist_auto_link: Arc<dyn Fn(String) -> Result<Vec<String>, String> + Send + Sync>,
}

impl Grant {
    fn is_live(&self) -> bool {
        (self.current)().is_some_and(|entry| {
            entry.persistent_read_files == *self.files.borrow()
                && Url::parse(&entry.url).is_ok_and(|url| same_https_origin(&self.configured, &url))
        })
    }

    fn deliver_handles(&self, core: &ICoreWebView2, navigation: u64) -> windows_core::Result<bool> {
        if self.committed_navigation.get() != Some(navigation)
            || !self.is_live()
            || !preferred_origin(core, &self.configured)
        {
            return Ok(false);
        }
        unsafe {
            let sender = core.cast::<ICoreWebView2_23>()?;
            let env = core
                .cast::<ICoreWebView2_2>()?
                .Environment()?
                .cast::<ICoreWebView2Environment14>()?;
            let mut handles: Vec<Option<IUnknown>> = self
                .files
                .borrow()
                .iter()
                .filter(|path| is_regular_read_file(path))
                .filter_map(|path| {
                    env.CreateWebFileSystemFileHandle(
                        &HSTRING::from(path.as_str()),
                        COREWEBVIEW2_FILE_SYSTEM_HANDLE_PERMISSION_READ_ONLY,
                    )
                    .and_then(|handle| handle.cast())
                    .inspect_err(|_| {
                        log_warn("WebView2 could not create a persistent read-only file handle.")
                    })
                    .ok()
                    .map(Some)
                })
                .collect();
            if handles.is_empty() {
                return Ok(false);
            }
            let mut collection = None;
            env.CreateObjectCollection(
                handles.len() as u32,
                handles.as_mut_ptr(),
                &mut collection,
            )?;
            let view = collection
                .ok_or_else(|| windows_core::Error::from_hresult(HRESULT(0x8000_4005_u32 as i32)))?
                .cast::<ICoreWebView2ObjectCollectionView>()?;
            let message = host_message("loa-read-files", &self.host_token, None);
            if self.committed_navigation.get() != Some(navigation)
                || !self.is_live()
                || !preferred_origin(core, &self.configured)
            {
                return Ok(false);
            }
            sender
                .PostWebMessageAsJsonWithAdditionalObjects(&message, &view)
                .map(|()| true)
        }
    }

    fn listen(self: &Rc<Self>, core: &ICoreWebView2) -> windows_core::Result<()> {
        let starting = self.clone();
        let loading = self.clone();
        let ready = self.clone();
        unsafe {
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut navigation = 0;
                    args.NavigationId(&mut navigation)?;
                    starting.pending_navigation.set(Some(navigation));
                    starting.committed_navigation.set(None);
                    starting.challenged_navigation.set(None);
                    starting.ready_navigation.set(None);
                    Ok(())
                })),
                &mut 0,
            )?;
            core.add_ContentLoading(
                &ContentLoadingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut navigation = 0;
                    let mut error = BOOL(0);
                    args.NavigationId(&mut navigation)?;
                    args.IsErrorPage(&mut error)?;
                    if !error.as_bool() && loading.pending_navigation.get() == Some(navigation) {
                        loading.committed_navigation.set(Some(navigation));
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            core.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |core, args| {
                    let (Some(core), Some(args)) = (core, args) else {
                        return Ok(());
                    };
                    let Some(navigation) = ready.committed_navigation.get() else {
                        return Ok(());
                    };
                    let sender =
                        read_string(|value| args.Source(value)).and_then(|s| Url::parse(&s).ok());
                    if !sender.is_some_and(|url| same_https_origin(&url, &ready.configured))
                        || !ready.is_live()
                        || !preferred_origin(&core, &ready.configured)
                    {
                        return Ok(());
                    }
                    let Some(message) = read_string(|value| args.TryGetWebMessageAsString(value))
                        .and_then(|json| ReadyMessage::parse(&json))
                        .filter(|message| message.nonce == ready.nonce)
                    else {
                        return Ok(());
                    };
                    let challenge = navigation.to_string();
                    if message.kind == "loa-read-files-hello" {
                        let payload = host_message(
                            "loa-read-files-challenge",
                            &ready.host_token,
                            Some(&challenge),
                        );
                        if ready.committed_navigation.get() == Some(navigation)
                            && ready.is_live()
                            && preferred_origin(&core, &ready.configured)
                        {
                            if core.PostWebMessageAsJson(&payload).is_ok() {
                                ready.challenged_navigation.set(Some(navigation));
                            } else {
                                log_warn("WebView2 could not send the persistent file challenge.");
                            }
                        }
                    } else if message.is_ready(&ready.nonce, &challenge)
                        && ready.challenged_navigation.get() == Some(navigation)
                        && ready.ready_navigation.get() != Some(navigation)
                    {
                        ready.ready_navigation.set(Some(navigation));
                        match ready.deliver_handles(&core, navigation) {
                            Ok(true) => {}
                            Ok(false) => {
                                if ready.committed_navigation.get() == Some(navigation)
                                    && ready.is_live()
                                    && preferred_origin(&core, &ready.configured)
                                {
                                    let payload = host_message(
                                        "loa-read-files-empty",
                                        &ready.host_token,
                                        None,
                                    );
                                    if core.PostWebMessageAsJson(&payload).is_err() {
                                        log_warn(
                                            "WebView2 could not deliver empty persistent file status.",
                                        );
                                    }
                                }
                            }
                            Err(_) => {
                                log_warn(
                                    "WebView2 could not deliver persistent read-only file handles.",
                                );
                            }
                        }
                    } else if message.kind == "loa-read-files-auto-link"
                        && is_persistent_read_files_eligible_url(&ready.configured)
                    {
                        if ready.auto_link_in_flight.get() {
                            return Ok(());
                        }
                        if has_encounters_db(&ready.files.borrow()) {
                            if !matches!(ready.deliver_handles(&core, navigation), Ok(true)) {
                                let payload = host_message(
                                    "loa-read-files-auto-link-failed",
                                    &ready.host_token,
                                    None,
                                );
                                let _ = core.PostWebMessageAsJson(&payload);
                            }
                        } else if ready.files.borrow().len() >= MAX_PERSISTENT_READ_FILES {
                            let payload = host_message(
                                "loa-read-files-auto-link-failed",
                                &ready.host_token,
                                None,
                            );
                            let _ = core.PostWebMessageAsJson(&payload);
                        } else {
                            ready.auto_link_in_flight.set(true);
                            let wv = ready.webview.clone();
                            let label = ready.label.clone();
                            let persist = ready.persist_auto_link.clone();
                            tauri::async_runtime::spawn_blocking(move || {
                                let result = ensure_loa_logs_hardlink(
                                    std::env::var_os("LOCALAPPDATA").as_deref(),
                                    std::env::var_os("USERPROFILE").as_deref(),
                                )
                                .and_then(|path| {
                                    if is_regular_read_file(&path) {
                                        Ok(path)
                                    } else {
                                        Err(
                                            "NeriaData\\encounters.db could not be verified as a regular file."
                                                .to_owned(),
                                        )
                                    }
                                })
                                .and_then(|path| (persist)(path));
                                let wv_main = wv.clone();
                                let _ = wv.run_on_main_thread(move || {
                                    let _ = wv_main.with_webview(move |platform| {
                                        LIVE_GRANTS.with(|grants| {
                                            let Some(grant) = grants
                                                .borrow()
                                                .get(&label)
                                                .and_then(|weak| weak.upgrade())
                                            else {
                                                return;
                                            };
                                            grant.auto_link_in_flight.set(false);
                                            let Ok(core) = platform.controller().CoreWebView2()
                                            else {
                                                return;
                                            };
                                            if grant.committed_navigation.get() != Some(navigation)
                                                || !preferred_origin(&core, &grant.configured)
                                            {
                                                return;
                                            }
                                            match result {
                                                Ok(files) => {
                                                    *grant.files.borrow_mut() = files;
                                                    if grant.is_live()
                                                        && matches!(
                                                            grant.deliver_handles(&core, navigation),
                                                            Ok(true)
                                                        )
                                                    {
                                                        return;
                                                    }
                                                }
                                                Err(err) => {
                                                    log_warn(format!(
                                                        "Could not auto-link LOA Logs database: {err}"
                                                    ));
                                                }
                                            }
                                            let payload = host_message(
                                                "loa-read-files-auto-link-failed",
                                                &grant.host_token,
                                                None,
                                            );
                                            let _ = core.PostWebMessageAsJson(&payload);
                                        });
                                    });
                                });
                            });
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )
        }
    }
}

pub fn start_app_webview(
    wv: &Webview,
    url: Url,
    current: impl Fn() -> Option<AppConfigEntry> + Send + 'static,
    persist_auto_link: impl Fn(String) -> Result<Vec<String>, String> + Send + Sync + 'static,
) {
    let label = wv.label().to_owned();
    let webview_for_grant = wv.clone();
    let persist_auto_link: Arc<dyn Fn(String) -> Result<Vec<String>, String> + Send + Sync> =
        Arc::new(persist_auto_link);
    let _ = wv.with_webview(move |platform| unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        let current = Rc::new(current);
        let permission = current.clone();
        if attach_permission(&core, move || permission()).is_err() {
            log_warn("Could not install native webview file permission policy.");
            return;
        }
        let Some(entry) = current() else {
            return;
        };
        let navigate = || {
            let _ = core.Navigate(&HSTRING::from(url.as_str()));
        };
        let configured = Url::parse(&entry.url)
            .ok()
            .filter(|url| https_origin(url).is_some());
        let Some(configured) = configured.filter(|url| {
            !entry.persistent_read_files.is_empty()
                || (is_persistent_read_files_eligible_url(url)
                    && entry.persistent_read_files.len() < MAX_PERSISTENT_READ_FILES)
        }) else {
            navigate();
            return;
        };
        let Some((nonce, host_token)) = grant_credentials() else {
            log_warn("Could not create the webview file grant credentials.");
            navigate();
            return;
        };
        let auto_link_available = is_persistent_read_files_eligible_url(&configured)
            && !has_encounters_db(&entry.persistent_read_files)
            && entry.persistent_read_files.len() < MAX_PERSISTENT_READ_FILES;
        let names = uniquely_named_files(&entry.persistent_read_files);
        let names: Vec<_> = names.iter().map(|(_, name)| *name).collect();
        let js = script(
            &configured.origin().ascii_serialization(),
            &nonce,
            &host_token,
            &names,
            auto_link_available,
        );
        let grant = Rc::new(Grant {
            webview: webview_for_grant,
            label: label.clone(),
            configured,
            files: RefCell::new(entry.persistent_read_files),
            nonce,
            host_token,
            pending_navigation: Cell::new(None),
            committed_navigation: Cell::new(None),
            challenged_navigation: Cell::new(None),
            ready_navigation: Cell::new(None),
            auto_link_in_flight: Cell::new(false),
            current: Box::new(move || current()),
            persist_auto_link,
        });
        if core.cast::<ICoreWebView2_23>().is_err()
            || core
                .cast::<ICoreWebView2_2>()
                .and_then(|core| core.Environment())
                .and_then(|env| env.cast::<ICoreWebView2Environment14>())
                .is_err()
        {
            log_warn("WebView2 does not support persistent file delivery in this view.");
            navigate();
            return;
        }
        let callback_core = core.clone();
        let fallback_url = url.clone();
        let callback = webview2_com::AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(
            Box::new(move |result, _| {
                if grant.is_live() {
                    if result.is_err() || grant.listen(&callback_core).is_err() {
                        log_warn("Could not register the persistent file script or events.");
                    } else {
                        LIVE_GRANTS.with(|grants| {
                            let mut grants = grants.borrow_mut();
                            grants.retain(|_, grant| grant.strong_count() != 0);
                            grants.insert(label, Rc::downgrade(&grant));
                        });
                    }
                    if source(&callback_core).is_none_or(|url| url.as_str() == "about:blank") {
                        callback_core.Navigate(&HSTRING::from(url.as_str()))?;
                    }
                }
                Ok(())
            }),
        );
        if core
            .AddScriptToExecuteOnDocumentCreated(&HSTRING::from(js), &callback)
            .is_err()
        {
            log_warn("Could not schedule the persistent file script.");
            let _ = core.Navigate(&HSTRING::from(fallback_url.as_str()));
        }
    });
}

pub fn clear_file_permission(wv: &Webview, origin: String, clear_shim: bool) {
    let label = wv.label().to_owned();
    let _ = wv.with_webview(move |platform| unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        if clear_shim {
            let grant = LIVE_GRANTS.with(|grants| {
                grants
                    .borrow_mut()
                    .remove(&label)
                    .and_then(|grant| grant.upgrade())
            });
            if let Some(grant) = grant {
                let payload = host_message("loa-read-files-clear", &grant.host_token, None);
                if https_origin(&grant.configured).as_deref() == Some(origin.as_str())
                    && preferred_origin(&core, &grant.configured)
                    && core.PostWebMessageAsJson(&payload).is_err()
                {
                    log_warn("WebView2 could not clear the persistent file shim.");
                }
            }
        }
        let result = core
            .cast::<ICoreWebView2_13>()
            .and_then(|core| core.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile4>())
            .and_then(|profile| {
                profile.SetPermissionState(
                    COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE,
                    &HSTRING::from(origin),
                    COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
                    &SetPermissionStateCompletedHandler::create(Box::new(|result| {
                        if result.is_err() {
                            log_warn("WebView2 could not reset the saved file permission.");
                        }
                        Ok(())
                    })),
                )
            });
        if result.is_err() {
            log_warn("Could not schedule the WebView2 file permission reset.");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_regular_files_are_eligible_for_delivery() {
        let temp_root = std::env::temp_dir();
        let temp_root = std::fs::canonicalize(&temp_root)
            .ok()
            .and_then(|path| path.to_str().and_then(sanitize_read_file))
            .map(std::path::PathBuf::from)
            .unwrap_or(temp_root);
        let fixture = temp_root.join(format!("loa-fixture-{}", new_nonce().unwrap()));
        std::fs::create_dir(&fixture).unwrap();
        let file = fixture.join("file.db");
        std::fs::write(&file, b"synthetic fixture").unwrap();
        assert!(is_regular_read_file(file.to_str().unwrap()));
        assert!(!is_regular_read_file(fixture.to_str().unwrap()));
        assert_eq!(
            crate::config::validate_editor_read_files(
                &[
                    fixture.clone(),
                    file.clone(),
                    file.clone(),
                    fixture.join("missing.db")
                ],
                is_regular_read_file,
            ),
            [file.to_str().unwrap().to_owned()]
        );
        std::fs::remove_file(&file).unwrap();
        assert!(!is_regular_read_file(file.to_str().unwrap()));
        std::fs::remove_dir(fixture).unwrap();
    }

    #[test]
    fn file_script_uses_json_literals_and_never_contains_raw_paths() {
        let crafted = "\"\n</script>\u{2028}()";
        let nonce = new_nonce().unwrap();
        assert_eq!(nonce.len(), 32);
        assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(nonce, new_nonce().unwrap());

        let script_end = script(crafted, &nonce, crafted, &[crafted], false);
        let args = script_end
            .strip_prefix(SHIM.trim_end())
            .unwrap()
            .strip_prefix('(')
            .unwrap()
            .strip_suffix(");")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&format!("[{args}]")).unwrap(),
            serde_json::json!([crafted, nonce, crafted, [crafted], false])
        );
        assert!(!args.contains("</script>") && !args.contains('\u{2028}'));

        let url = Url::parse("https://example.com/path?test=%22%29%3B").unwrap();
        let origin = https_origin(&url).unwrap();
        let files = [r"C:\fixtures\sample.db".to_owned()];
        let script = script(
            &origin,
            &nonce,
            "host-token",
            &[uniquely_named_files(&files)[0].1],
            true,
        );
        assert!(script.ends_with(&format!(
            r#"("https://example.com", "{nonce}", "host-token", ["sample.db"], true);"#
        )));
        assert!(!script.contains("fixtures"));
    }

    #[test]
    fn web_message_bytes_from_try_get_string_parse_without_double_decoding() {
        let hello = r#"{"type":"loa-read-files-hello","nonce":"page-nonce"}"#;
        let ready = r#"{"type":"loa-read-files-ready","nonce":"page-nonce","navigation":"17"}"#;
        let parsed = ReadyMessage::parse(hello).unwrap();
        assert_eq!(parsed.kind, "loa-read-files-hello");
        assert_eq!(parsed.nonce, "page-nonce");
        assert!(parsed.navigation.is_none());
        assert!(ReadyMessage::parse(ready)
            .unwrap()
            .is_ready("page-nonce", "17"));
        assert!(ReadyMessage::parse(&serde_json::to_string(ready).unwrap()).is_none());
        assert!(
            ReadyMessage::parse(r#"{"type":"loa-read-files-ready","hostToken":"host-token"}"#)
                .is_none()
        );
        assert!(ReadyMessage::parse(&format!("{hello}{}", " ".repeat(256))).is_none());
    }

    #[test]
    fn separate_credentials_are_serialized_only_in_their_intended_direction() {
        let (nonce, host_token) = grant_credentials().unwrap();
        assert_ne!(nonce, host_token);
        assert_eq!(host_token.len(), 32);
        assert!(host_token.bytes().all(|b| b.is_ascii_hexdigit()));
        let script = script("https://fixture.test", &nonce, &host_token, &["test.db"], false);
        assert!(script.ends_with(&format!(
            r#"("https://fixture.test", "{nonce}", "{host_token}", ["test.db"], false);"#
        )));

        for (kind, navigation) in [
            ("loa-read-files-challenge", Some("17")),
            ("loa-read-files", None),
            ("loa-read-files-empty", None),
            ("loa-read-files-auto-link-failed", None),
            ("loa-read-files-clear", None),
        ] {
            let payload = host_message(kind, &host_token, navigation).to_string();
            let parsed: serde_json::Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(parsed["type"], kind);
            assert_eq!(parsed["hostToken"], host_token);
            assert_eq!(parsed["navigation"].as_str(), navigation);
            assert!(parsed.get("nonce").is_none());
            assert!(!payload.contains(&nonce));
        }
    }

    #[test]
    fn ready_messages_require_the_current_navigation_and_nonce() {
        let ready = ReadyMessage {
            kind: "loa-read-files-ready".into(),
            nonce: "fixture-nonce".into(),
            navigation: Some("42".into()),
        };
        assert!(ready.is_ready("fixture-nonce", "42"));
        assert!(!ready.is_ready("other-nonce", "42"));
        assert!(!ready.is_ready("fixture-nonce", "43"));
        assert!(!ReadyMessage {
            kind: "loa-read-files-hello".into(),
            ..ready
        }
        .is_ready("fixture-nonce", "42"));
    }

    #[test]
    fn duplicate_basenames_have_no_idb_replacement_candidate() {
        let paths = [
            r"C:\fixtures\db.bin".into(),
            r"D:\fixtures\DB.BIN".into(),
            r"C:\fixtures\other.bin".into(),
        ];
        assert_eq!(
            uniquely_named_files(&paths),
            [(paths[2].as_str(), "other.bin")]
        );
    }

    #[test]
    fn has_encounters_db_matches_case_insensitively_by_basename() {
        assert!(!has_encounters_db(&[]));
        assert!(!has_encounters_db(&[r"C:\NeriaData\other.db".into()]));
        assert!(has_encounters_db(&[r"C:\Users\Test\NeriaData\encounters.db".into()]));
        assert!(has_encounters_db(&[r"C:\Users\Test\NeriaData\ENCOUNTERS.DB".into()]));
    }
}
