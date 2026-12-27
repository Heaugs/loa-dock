use crate::logging::log_warn;
use serde::{Deserialize, Deserializer, Serialize};
#[cfg(windows)]
use std::ffi::OsStr;
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::Url;

pub const CONFIG_FILE_NAME: &str = "config.json";
pub const STATE_FILE_NAME: &str = "state.json";

pub const DEFAULT_HIBERNATE_AFTER_SECS: u64 = 60;
pub const DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS: u64 = 60;
pub const MAX_HIBERNATE_SECS: u64 = 86_400;

pub const DEFAULT_ACCENT_COLOR: &str = "#6366f1";

pub const INITIAL_WIDTH: f64 = 1400.0;
pub const INITIAL_HEIGHT: f64 = 900.0;
pub const MIN_WINDOW_WIDTH: u32 = 480;
pub const MIN_WINDOW_HEIGHT: u32 = 360;
const MAX_WINDOW_DIM: u32 = 16_384;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfigEntry {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub keep_alive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_factor: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub persistent_read_files: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_css: String,
}

pub const MAX_CUSTOM_CSS_BYTES: usize = 64 * 1024;

pub fn validate_custom_css(css: &str) -> Result<String, String> {
    if css.len() > MAX_CUSTOM_CSS_BYTES {
        return Err("Custom CSS must be 64 KB or smaller.".to_owned());
    }
    Ok(if css.trim().is_empty() {
        String::new()
    } else {
        css.to_owned()
    })
}

/// Script that installs, replaces, or (when empty) removes the site's CSS. It only acts on the
/// configured host, ignoring a leading `www.` because sites commonly redirect between the two.
pub fn custom_css_script(entry: &AppConfigEntry) -> Option<String> {
    let url = Url::parse(&entry.url).ok()?;
    let host = url.host_str()?;
    let mut host = host.strip_prefix("www.").unwrap_or(host).to_owned();
    if let Some(port) = url.port() {
        host.push_str(&format!(":{port}"));
    }
    Some(format!(
        "{}({}, {});",
        include_str!("custom-css.js").trim_end(),
        serde_json::json!(host),
        serde_json::json!(entry.custom_css),
    ))
}

pub const MAX_PERSISTENT_READ_FILES: usize = 8;

pub fn sanitize_read_file(path: &str) -> Option<String> {
    let path = if let Some(rest) = path.strip_prefix(r"\\?\") {
        if rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"UNC\"))
        {
            format!(r"\\{}", &rest[4..])
        } else if rest.starts_with('\\') {
            return None;
        } else {
            rest.to_owned()
        }
    } else {
        path.to_owned()
    };
    let (tail, min_components) = if let Some(tail) = path.strip_prefix(r"\\") {
        (tail, 3)
    } else if path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(1..3) == Some(b":\\")
    {
        (&path[3..], 1)
    } else {
        return None;
    };
    let mut count = 0;
    for part in tail.split('\\') {
        count += 1;
        if part.is_empty()
            || part.starts_with(' ')
            || part.ends_with([' ', '.'])
            || part
                .chars()
                .any(|c| c.is_control() || r#"<>:"/|?*~"#.contains(c))
        {
            return None;
        }
        let stem = part.split('.').next()?.trim_end().to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) || (min_components == 3
            && count == 2
            && ["PIPE", "MAILSLOT", "IPC$"]
                .iter()
                .any(|s| part.eq_ignore_ascii_case(s)))
        {
            return None;
        }
    }
    (count >= min_components).then_some(path)
}

pub fn sanitize_read_files(paths: Vec<String>) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for file in paths.iter().filter_map(|path| sanitize_read_file(path)) {
        if !files.iter().any(|existing| same_read_path(existing, &file)) {
            files.push(file);
            if files.len() == MAX_PERSISTENT_READ_FILES {
                break;
            }
        }
    }
    files
}

#[cfg(windows)]
pub fn same_read_path(a: &str, b: &str) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn CompareStringOrdinal(
            a: *const u16,
            alen: i32,
            b: *const u16,
            blen: i32,
            ignore_case: i32,
        ) -> i32;
    }
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    // CSTR_EQUAL
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2 }
}

#[cfg(not(windows))]
pub fn same_read_path(a: &str, b: &str) -> bool {
    a.to_uppercase() == b.to_uppercase()
}

#[cfg(windows)]
pub fn https_origin(url: &Url) -> Option<String> {
    (url.scheme() == "https" && url.host_str().is_some())
        .then(|| url.origin().ascii_serialization())
}

pub fn same_https_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == "https" && b.scheme() == "https" && a.origin() == b.origin()
}

pub fn is_persistent_read_files_eligible_url(url: &Url) -> bool {
    url.scheme() == "https" && url.origin().ascii_serialization() == "https://neria.lol"
}

pub fn read_files_authorized_for_save(
    files: &[String],
    saved: &[String],
    picked: &[String],
) -> bool {
    files.iter().all(|file| {
        saved
            .iter()
            .chain(picked)
            .any(|old| same_read_path(old, file))
    })
}

pub fn files_for_app_save(
    previous_url: Option<&str>,
    url: &Url,
    files: Vec<String>,
) -> Vec<String> {
    if !is_persistent_read_files_eligible_url(url)
        || previous_url
            .is_some_and(|old| !Url::parse(old).is_ok_and(|old| same_https_origin(&old, url)))
    {
        return Vec::new();
    }
    sanitize_read_files(files)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LoaLogsSyncInfo {
    pub detected_path: Option<String>,
    pub legacy_link_path: Option<String>,
    pub exists: bool,
}

#[cfg(windows)]
pub fn loa_logs_db_candidates(
    local_app_data: Option<&OsStr>,
    user_profile: Option<&OsStr>,
) -> (Option<String>, Option<String>) {
    let default_path = local_app_data
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("LOA Logs").join("encounters.db"))
        .and_then(|path| path.to_str().and_then(sanitize_read_file));
    let legacy_path = user_profile
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .map(|base| base.join("NeriaData").join("encounters.db"))
        .and_then(|path| path.to_str().and_then(sanitize_read_file));
    (default_path, legacy_path)
}

#[cfg(windows)]
pub fn detect_loa_logs_sync(
    local_app_data: Option<&OsStr>,
    user_profile: Option<&OsStr>,
    is_regular: impl Fn(&str) -> bool,
) -> LoaLogsSyncInfo {
    let (default_path, legacy_path) = loa_logs_db_candidates(local_app_data, user_profile);
    let default_exists = default_path.as_deref().is_some_and(&is_regular);
    let legacy_exists = legacy_path.as_deref().is_some_and(&is_regular);
    let exists = default_exists || legacy_exists;
    let detected_path = if default_exists {
        default_path.clone()
    } else if legacy_exists {
        legacy_path.clone()
    } else {
        default_path
    };
    LoaLogsSyncInfo {
        detected_path,
        legacy_link_path: legacy_path,
        exists,
    }
}

#[cfg(windows)]
mod win_hardlink {
    use std::{
        ffi::c_void,
        fs::{self, OpenOptions},
        io,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Path, PathBuf},
    };

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const ERROR_NOT_SAME_DEVICE: i32 = 17;
    pub(super) const CROSS_VOLUME_ERROR: &str = "Cannot auto-link LOA Logs encounters.db because %LOCALAPPDATA% and %USERPROFILE%\\NeriaData are on different drives. Use + Link File... to pick a file on the same drive.";
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low_date_time: u32,
        high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        file_attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(
            file: *mut c_void,
            file_information: *mut ByHandleFileInformation,
        ) -> i32;
    }

    pub(super) fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
        meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }

    pub(super) fn file_identity(path: &Path) -> io::Result<(u32, u32, u32)> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let mut info = ByHandleFileInformation::default();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if (info.file_attributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is a reparse point",
            ));
        }
        Ok((
            info.volume_serial_number,
            info.file_index_high,
            info.file_index_low,
        ))
    }

    pub(super) fn create_hardlink(src: &Path, dst: &Path) -> Result<(), String> {
        fs::hard_link(src, dst).map_err(|err| {
            if err.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) {
                CROSS_VOLUME_ERROR.to_owned()
            } else {
                format!("Could not create NeriaData\\encounters.db link: {err}")
            }
        })
    }

    /// Keeps the data of a database that is about to be replaced. The backup is a second link to the same
    /// file, so it takes no copy and stays valid when `dst` is renamed over.
    fn back_up(neria_dir: &Path, dst: &Path) -> Result<PathBuf, String> {
        let failed =
            |err: io::Error| format!("Could not back up NeriaData\\encounters.db: {err}");
        let id = file_identity(dst).map_err(failed)?;
        let stamp = super::unix_timestamp();
        let mut attempt = 0;
        loop {
            let backup = neria_dir.join(if attempt == 0 {
                format!("encounters.db.bak-{stamp}")
            } else {
                format!("encounters.db.bak-{stamp}-{attempt}")
            });
            match fs::hard_link(dst, &backup) {
                Ok(()) => {
                    // Also rejects a link that was swapped in after the caller checked `dst`.
                    return match file_identity(&backup) {
                        Ok(linked) if linked == id => Ok(backup),
                        result => {
                            let _ = fs::remove_file(&backup);
                            Err(failed(result.err().unwrap_or_else(|| {
                                io::Error::other("the file changed during the backup")
                            })))
                        }
                    };
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists && attempt < 100 => {
                    attempt += 1;
                }
                Err(err) => return Err(failed(err)),
            }
        }
    }

    /// Points `dst` at `src`, keeping the replaced file as `encounters.db.bak-<unix_ts>`.
    pub(super) fn replace_hardlink(src: &Path, neria_dir: &Path, dst: &Path) -> Result<(), String> {
        replace_hardlink_with(src, neria_dir, dst, |a, b| fs::rename(a, b))
    }

    pub(super) fn replace_hardlink_with<F>(
        src: &Path,
        neria_dir: &Path,
        dst: &Path,
        rename_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&Path, &Path) -> io::Result<()>,
    {
        let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = neria_dir.join(format!("encounters.db.tmp-{}-{seq}", std::process::id()));
        create_hardlink(src, &tmp)?;
        let backup = match back_up(neria_dir, dst) {
            Ok(backup) => backup,
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
        };
        if let Err(err) = rename_fn(&tmp, dst) {
            let _ = fs::remove_file(&tmp);
            // The backup is redundant only while `dst` still holds the same file.
            if matches!((file_identity(dst), file_identity(&backup)), (Ok(a), Ok(b)) if a == b) {
                let _ = fs::remove_file(&backup);
            }
            return Err(format!(
                "Could not replace stale NeriaData\\encounters.db: {err}"
            ));
        }
        Ok(())
    }
}

/// Ensures `%USERPROFILE%\NeriaData\encounters.db` is an NTFS hardlink to
/// `%LOCALAPPDATA%\LOA Logs\encounters.db` (or reuses an existing valid
/// `%USERPROFILE%\NeriaData\encounters.db` if LOA Logs is not at `%LOCALAPPDATA%`),
/// returning the `%USERPROFILE%\NeriaData\encounters.db` path so WebView2/Chromium
/// never sees a `%LOCALAPPDATA%` handle.
#[cfg(windows)]
pub fn ensure_loa_logs_hardlink(
    local_app_data: Option<&OsStr>,
    user_profile: Option<&OsStr>,
) -> Result<String, String> {
    let (default_path, legacy_path) = loa_logs_db_candidates(local_app_data, user_profile);
    let Some(dst) = legacy_path else {
        return Err("Could not determine %USERPROFILE%\\NeriaData\\encounters.db.".to_owned());
    };
    let dst_path = Path::new(&dst);

    let Some(src) = default_path else {
        return fallback_existing_neria_db(dst_path, &dst);
    };
    let src_path = Path::new(&src);

    let src_meta = match fs::symlink_metadata(src_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return fallback_existing_neria_db(dst_path, &dst);
        }
        Err(err) => {
            return Err(format!("Could not access LOA Logs encounters.db: {err}"));
        }
    };
    if win_hardlink::is_reparse_or_symlink(&src_meta) {
        return Err("LOA Logs encounters.db cannot be a symlink or reparse point.".to_owned());
    }
    if !src_meta.is_file() {
        return Err("LOA Logs encounters.db is not a regular file.".to_owned());
    }
    if let Some(src_dir) = src_path.parent() {
        let src_dir_meta = fs::symlink_metadata(src_dir)
            .map_err(|err| format!("Could not access LOA Logs folder: {err}"))?;
        if win_hardlink::is_reparse_or_symlink(&src_dir_meta) {
            return Err("LOA Logs folder cannot be a symlink or reparse point.".to_owned());
        }
    }

    let neria_dir = dst_path
        .parent()
        .ok_or_else(|| "Could not determine %USERPROFILE%\\NeriaData folder.".to_owned())?;
    match fs::symlink_metadata(neria_dir) {
        Ok(dir_meta) => {
            if win_hardlink::is_reparse_or_symlink(&dir_meta) {
                return Err("NeriaData folder cannot be a symlink or reparse point.".to_owned());
            }
            if !dir_meta.is_dir() {
                return Err("NeriaData exists and is not a folder.".to_owned());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(neria_dir)
                .map_err(|err| format!("Could not create NeriaData folder: {err}"))?;
        }
        Err(err) => {
            return Err(format!("Could not access NeriaData folder: {err}"));
        }
    }

    match fs::symlink_metadata(dst_path) {
        Ok(dst_meta) => {
            if win_hardlink::is_reparse_or_symlink(&dst_meta) {
                return Err(
                    "NeriaData\\encounters.db cannot be a symlink or reparse point.".to_owned(),
                );
            }
            if !dst_meta.is_file() {
                return Err("NeriaData\\encounters.db exists and is not a regular file.".to_owned());
            }
            let src_id = win_hardlink::file_identity(src_path)
                .map_err(|err| format!("Could not inspect LOA Logs encounters.db: {err}"))?;
            let dst_id = win_hardlink::file_identity(dst_path)
                .map_err(|err| format!("Could not inspect NeriaData\\encounters.db: {err}"))?;
            if src_id == dst_id {
                return Ok(dst);
            }
            if src_id.0 != dst_id.0 {
                return Err(win_hardlink::CROSS_VOLUME_ERROR.to_owned());
            }
            win_hardlink::replace_hardlink(src_path, neria_dir, dst_path)?;
            Ok(dst)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            win_hardlink::create_hardlink(src_path, dst_path)?;
            Ok(dst)
        }
        Err(err) => Err(format!("Could not access NeriaData\\encounters.db: {err}")),
    }
}

#[cfg(windows)]
fn fallback_existing_neria_db(dst_path: &Path, dst: &str) -> Result<String, String> {
    if let Some(neria_dir) = dst_path.parent() {
        match fs::symlink_metadata(neria_dir) {
            Ok(dir_meta) => {
                if win_hardlink::is_reparse_or_symlink(&dir_meta) {
                    return Err("NeriaData folder cannot be a symlink or reparse point.".to_owned());
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("Could not access NeriaData folder: {err}")),
        }
    }
    match fs::symlink_metadata(dst_path) {
        Ok(meta) => {
            if win_hardlink::is_reparse_or_symlink(&meta) {
                return Err(
                    "NeriaData\\encounters.db cannot be a symlink or reparse point.".to_owned(),
                );
            }
            if meta.is_file() {
                Ok(dst.to_owned())
            } else {
                Err("NeriaData\\encounters.db exists and is not a regular file.".to_owned())
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(
            "LOA Logs encounters.db was not found at %LOCALAPPDATA%\\LOA Logs\\encounters.db."
                .to_owned(),
        ),
        Err(err) => Err(format!("Could not access NeriaData\\encounters.db: {err}")),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub version: u32,
    #[serde(default = "default_hibernate_after_secs")]
    pub hibernate_after_secs: u64,
    #[serde(default = "default_minimized_hibernate_after_secs")]
    pub minimized_hibernate_after_secs: u64,
    #[serde(default = "default_minimize_to_tray")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_close_to_tray")]
    pub close_to_tray: bool,
    #[serde(default = "default_global_hotkey")]
    pub global_hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    #[serde(
        default,
        deserialize_with = "language_or_default",
        skip_serializing_if = "Language::is_default"
    )]
    pub language: Language,
    #[serde(default)]
    pub apps: Vec<AppConfigEntry>,
}

impl AppConfig {
    pub fn accent_color(&self) -> &str {
        self.accent_color.as_deref().unwrap_or(DEFAULT_ACCENT_COLOR)
    }
}

/// Interface language. The serialized names are the only accepted values.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub enum Language {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
}

impl Language {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "en" => Some(Self::En),
            "pt-BR" => Some(Self::PtBr),
            _ => None,
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A bad `language`, even of the wrong JSON type, must not discard the rest of the config.
fn language_or_default<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Language, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_str().and_then(Language::parse).unwrap_or_default())
}

/// Accepts exactly `#RRGGBB` because the value reaches CSS in every chrome webview.
pub fn validate_accent_color(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| raw.to_ascii_lowercase())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub hibernate_after_secs: i64,
    pub minimized_hibernate_after_secs: i64,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub global_hotkey: Option<String>,
}

impl AppSettings {
    pub const PRESETS: [i64; 3] = [15, 60, 300];

    pub fn from_config(config: &AppConfig) -> Self {
        Self {
            hibernate_after_secs: config.hibernate_after_secs as i64,
            minimized_hibernate_after_secs: config.minimized_hibernate_after_secs as i64,
            minimize_to_tray: config.minimize_to_tray,
            close_to_tray: config.close_to_tray,
            global_hotkey: crate::platform::validate_global_hotkey(config.global_hotkey.as_deref())
                .unwrap_or_else(|_| config.global_hotkey.clone()),
        }
    }

    pub fn preset(&self) -> Option<i64> {
        Self::PRESETS.into_iter().find(|&secs| {
            self.hibernate_after_secs == secs && self.minimized_hibernate_after_secs == secs
        })
    }

    pub fn validated(mut self) -> Result<Self, String> {
        self.global_hotkey = crate::platform::validate_global_hotkey(self.global_hotkey.as_deref())
            .map_err(|error| format!("Invalid global hotkey: {error}."))?;
        self.hibernate_after_secs = self
            .hibernate_after_secs
            .clamp(0, MAX_HIBERNATE_SECS as i64);
        self.minimized_hibernate_after_secs = self
            .minimized_hibernate_after_secs
            .clamp(0, MAX_HIBERNATE_SECS as i64);
        Ok(self)
    }

    pub fn apply_to(&self, config: &mut AppConfig) {
        config.hibernate_after_secs = self.hibernate_after_secs as u64;
        config.minimized_hibernate_after_secs = self.minimized_hibernate_after_secs as u64;
        config.minimize_to_tray = self.minimize_to_tray;
        config.close_to_tray = self.close_to_tray;
        config.global_hotkey.clone_from(&self.global_hotkey);
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowBounds {
    pub fn captured(previous: Option<Self>, normal: Option<Self>, maximized: bool) -> Option<Self> {
        if maximized {
            return previous.map(|bounds| Self {
                maximized: true,
                ..bounds
            });
        }
        normal.or(previous)
    }

    pub fn intersects_monitor(
        self,
        position: tauri::PhysicalPosition<i32>,
        size: tauri::PhysicalSize<u32>,
        scale: f64,
    ) -> bool {
        let origin = position.to_logical::<f64>(scale);
        let size = size.to_logical::<f64>(scale);
        let x = f64::from(self.x);
        let y = f64::from(self.y);
        x < origin.x + size.width
            && x + f64::from(self.width) > origin.x
            && y < origin.y + size.height
            && y + f64::from(self.height) > origin.y
    }

    pub fn sanitized(self) -> Option<Self> {
        // Reject Windows minimized sentinel coordinates (-32000) or absurd values.
        if self.x <= -10_000 || self.y <= -10_000 || self.x >= 32_000 || self.y >= 32_000 {
            return None;
        }
        if self.width == 0 || self.height == 0 {
            return None;
        }
        Some(Self {
            x: self.x,
            y: self.y,
            width: self.width.clamp(MIN_WINDOW_WIDTH, MAX_WINDOW_DIM),
            height: self.height.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_DIM),
            maximized: self.maximized,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    #[serde(default = "default_schema_version")]
    pub version: u32,
    #[serde(default)]
    pub last_active_app_id: Option<String>,
    #[serde(default)]
    pub window: Option<WindowBounds>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            version: default_schema_version(),
            last_active_app_id: None,
            window: None,
        }
    }
}

fn default_schema_version() -> u32 {
    1
}

fn default_hibernate_after_secs() -> u64 {
    DEFAULT_HIBERNATE_AFTER_SECS
}

fn default_minimized_hibernate_after_secs() -> u64 {
    DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS
}

fn default_minimize_to_tray() -> bool {
    true
}

fn default_close_to_tray() -> bool {
    true
}

fn default_global_hotkey() -> Option<String> {
    Some("Ctrl+Shift+L".to_owned())
}

pub const DEFAULT_ZOOM: f64 = 1.0;

pub fn sanitize_zoom(factor: f64) -> Option<f64> {
    factor
        .is_finite()
        .then(|| (factor.clamp(0.50, 2.00) * 100.0).round() / 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomStep {
    In,
    Out,
    Reset,
}

impl ZoomStep {
    pub fn apply(self, current: f64) -> f64 {
        let current = sanitize_zoom(current).unwrap_or(DEFAULT_ZOOM);
        let next = match self {
            Self::In => current + 0.10,
            Self::Out => current - 0.10,
            Self::Reset => DEFAULT_ZOOM,
        };
        sanitize_zoom(next).unwrap_or(DEFAULT_ZOOM)
    }
}

pub fn default_config() -> AppConfig {
    AppConfig {
        version: 1,
        hibernate_after_secs: DEFAULT_HIBERNATE_AFTER_SECS,
        minimized_hibernate_after_secs: DEFAULT_MINIMIZED_HIBERNATE_AFTER_SECS,
        minimize_to_tray: true,
        close_to_tray: true,
        global_hotkey: default_global_hotkey(),
        accent_color: None,
        language: Language::default(),
        apps: vec![
            AppConfigEntry {
                id: "neria".to_string(),
                name: "Neria".to_string(),
                url: "https://neria.lol/".to_string(),
                icon: "icons/app2.png".to_string(),
                keep_alive: true,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "lostark-bible".to_string(),
                name: "Lost Ark Bible".to_string(),
                url: "https://lostark.bible/".to_string(),
                icon: "icons/app1.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "loa-sim".to_string(),
                name: "LOA Sim".to_string(),
                url: "https://loa-sim.pages.dev/".to_string(),
                icon: "icons/app3.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "loseii".to_string(),
                name: "Loseii".to_string(),
                url: "https://www.loseii.com/".to_string(),
                icon: "icons/app4.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "maxroll".to_string(),
                name: "Maxroll Upgrade Calculator".to_string(),
                url: "https://maxroll.gg/lost-ark/upgrade-calculator".to_string(),
                icon: "icons/app5.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "honing-forecast".to_string(),
                name: "Honing Forecast".to_string(),
                url: "https://honing-forecast.com/".to_string(),
                icon: "icons/app6.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
            AppConfigEntry {
                id: "bid-calc".to_string(),
                name: "Bid Calculator".to_string(),
                url: "https://lostarkstuff.vercel.app/bid-calculator".to_string(),
                icon: "icons/app7.png".to_string(),
                keep_alive: false,
                zoom_factor: None,
                persistent_read_files: Vec::new(),
                custom_css: String::new(),
            },
        ],
    }
}

fn is_valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn is_valid_icon_ref(icon: &str) -> bool {
    let filename = icon
        .strip_prefix("icons/")
        .or_else(|| icon.strip_prefix("custom-icons/"));
    let Some(filename) = filename else {
        return false;
    };
    !filename.is_empty()
        && filename.len() <= 96
        && !filename.contains("..")
        && filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Host of a bare `host[:port][/path]` address. Requiring a dot or `localhost` keeps `javascript:1` and
/// other schemes out: those are parsed as they are and then rejected.
fn bare_host(address: &str) -> Option<&str> {
    let authority = address.split(['/', '?', '#']).next()?;
    let (host, port) = authority.split_once(':').unwrap_or((authority, "0"));
    let valid_host = (host.contains('.') || host.eq_ignore_ascii_case("localhost"))
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    (valid_host && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())).then_some(host)
}

pub fn normalize_user_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Website URL is required.".to_string());
    }
    let with_scheme = if let Some(host) = bare_host(trimmed) {
        // Local development servers rarely have a certificate.
        let local = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
        format!("{}://{trimmed}", if local { "http" } else { "https" })
    } else if trimmed.contains("://") || (trimmed.contains(':') && !trimmed.contains('/')) {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };

    let url = Url::parse(&with_scheme).map_err(|_| "Enter a valid website URL.".to_string())?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("Only http:// and https:// websites are allowed.".to_string());
    }
    let Some(host) = url.host_str() else {
        return Err("URL must include a valid domain.".to_string());
    };
    if host.is_empty() || !host.contains('.') && host != "localhost" {
        return Err("Enter a valid domain name.".to_string());
    }
    Ok(url)
}

pub fn slugify_unique_id(name: &str, url: &Url, existing: &[AppConfigEntry]) -> String {
    let source = if !name.trim().is_empty() {
        name.trim()
    } else {
        url.host_str().unwrap_or("site")
    };

    let mut base = String::new();
    let mut prev_dash = false;
    for ch in source.chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !base.is_empty() {
            base.push('-');
            prev_dash = true;
        }
        if base.len() >= 36 {
            break;
        }
    }
    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() {
        "site".to_string()
    } else {
        base
    };

    let existing_ids: HashSet<&str> = existing.iter().map(|a| a.id.as_str()).collect();
    if !existing_ids.contains(base.as_str()) {
        return base;
    }
    for n in 2..=9999 {
        let candidate = format!("{base}-{n}");
        if !existing_ids.contains(candidate.as_str()) {
            return candidate;
        }
    }
    format!("{base}-custom")
}

pub const MAX_APP_NAME_CHARS: usize = 80;

pub fn is_app_name_too_long(name: &str) -> bool {
    name.chars().count() > MAX_APP_NAME_CHARS
}

pub fn reorder_apps_in_place(apps: &mut Vec<AppConfigEntry>, ordered_ids: &[String]) -> bool {
    if apps.len() != ordered_ids.len() {
        return false;
    }
    let mut seen = HashSet::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        if !seen.insert(id.as_str()) {
            return false;
        }
    }
    let mut by_id: std::collections::HashMap<String, AppConfigEntry> =
        apps.iter().cloned().map(|a| (a.id.clone(), a)).collect();
    let mut reordered = Vec::with_capacity(apps.len());
    for id in ordered_ids {
        let Some(entry) = by_id.remove(id) else {
            return false;
        };
        reordered.push(entry);
    }
    *apps = reordered;
    true
}

pub fn move_app_by_offset(apps: &mut [AppConfigEntry], id: &str, delta: isize) -> Option<usize> {
    let idx = apps.iter().position(|a| a.id == id)?;
    let target = idx as isize + delta;
    if target < 0 || target >= apps.len() as isize || target as usize == idx {
        return None;
    }
    let target = target as usize;
    apps.swap(idx, target);
    Some(target)
}

pub fn parse_config_str(raw: &str) -> Option<AppConfig> {
    let parsed: AppConfig = serde_json::from_str(raw).ok()?;
    let mut seen_ids = HashSet::new();
    let mut valid_apps = Vec::new();

    for entry in parsed.apps {
        let id = entry.id.trim().to_string();
        let name = entry.name.trim().to_string();
        if !is_valid_app_id(&id) || name.is_empty() || is_app_name_too_long(&name) {
            continue;
        }
        let Ok(url) = entry.url.trim().parse::<Url>() else {
            continue;
        };
        if (url.scheme() != "http" && url.scheme() != "https") || url.host_str().is_none() {
            continue;
        }
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        let icon = if is_valid_icon_ref(entry.icon.trim()) {
            entry.icon.trim().to_string()
        } else {
            String::new()
        };
        let persistent_read_files = files_for_app_save(None, &url, entry.persistent_read_files);
        valid_apps.push(AppConfigEntry {
            id,
            name,
            url: url.into(),
            icon,
            keep_alive: entry.keep_alive,
            zoom_factor: entry.zoom_factor.and_then(sanitize_zoom),
            persistent_read_files,
            custom_css: validate_custom_css(&entry.custom_css).unwrap_or_default(),
        });
    }

    if valid_apps.is_empty() {
        return None;
    }

    Some(AppConfig {
        version: 1,
        hibernate_after_secs: parsed.hibernate_after_secs.min(MAX_HIBERNATE_SECS),
        minimized_hibernate_after_secs: parsed
            .minimized_hibernate_after_secs
            .min(MAX_HIBERNATE_SECS),
        minimize_to_tray: parsed.minimize_to_tray,
        close_to_tray: parsed.close_to_tray,
        global_hotkey: parsed.global_hotkey,
        accent_color: parsed
            .accent_color
            .as_deref()
            .and_then(validate_accent_color),
        language: parsed.language,
        apps: valid_apps,
    })
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Replaces `path` in one step. `durable` also waits for the disk, so a power cut cannot leave the
/// renamed file empty.
fn atomic_write(path: &Path, bytes: &[u8], durable: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_path = path.as_os_str().to_owned();
    tmp_path.push(".tmp");
    let tmp_path = PathBuf::from(tmp_path);
    let write = || {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        if durable {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(&tmp_path, path)
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T, durable: bool) -> io::Result<()> {
    atomic_write(path, serde_json::to_string_pretty(value)?.as_bytes(), durable)
}

#[derive(Debug)]
enum ConfigError {
    /// The file could not be read; its contents may be fine.
    Read(io::Error),
    /// The file was read, but it is not a usable config.
    Invalid(String),
}

impl ConfigError {
    fn is_missing(&self) -> bool {
        matches!(self, Self::Read(error) if error.kind() == io::ErrorKind::NotFound)
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(f, "Could not read {CONFIG_FILE_NAME}: {error}"),
            Self::Invalid(reason) => write!(f, "{CONFIG_FILE_NAME} is not valid: {reason}"),
        }
    }
}

fn read_config(path: &Path) -> Result<AppConfig, ConfigError> {
    let bytes = fs::read(path).map_err(ConfigError::Read)?;
    let raw = std::str::from_utf8(&bytes).map_err(|error| ConfigError::Invalid(error.to_string()))?;
    parse_config_str(raw).ok_or_else(|| {
        ConfigError::Invalid(match serde_json::from_str::<AppConfig>(raw) {
            Err(error) => error.to_string(),
            Ok(_) => "it has no valid websites".to_owned(),
        })
    })
}

/// Config file that was not loaded and has no backup yet. It may become readable again later, so
/// `save_config` cannot tell from the file alone that overwriting it would lose the user's data.
static UNPRESERVED_CONFIG: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Copies an unusable config to `config.json.bad`, or to `config.json.bad-<unix_ts>` when that name
/// already holds a different file.
fn preserve_config(path: &Path) -> io::Result<PathBuf> {
    let bytes = fs::read(path)?;
    let mut backup = path.with_extension("json.bad");
    match fs::read(&backup) {
        Ok(existing) if existing == bytes => return Ok(backup),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => backup = path.with_extension(format!("json.bad-{}", unix_timestamp())),
    }
    atomic_write(&backup, &bytes, true)?;
    Ok(backup)
}

pub fn load_saved_config(dir: &Path) -> Option<AppConfig> {
    read_config(&dir.join(CONFIG_FILE_NAME)).ok()
}

/// Falls back to the defaults, leaving an unusable file in place and backed up.
pub fn load_or_init_config(dir: &Path) -> AppConfig {
    let path = dir.join(CONFIG_FILE_NAME);
    let error = match read_config(&path) {
        Ok(config) => return config,
        Err(error) => error,
    };
    let defaults = default_config();
    if error.is_missing() {
        let _ = atomic_write_json(&path, &defaults, true);
        return defaults;
    }
    log_warn(format!("{error}. Using the default settings."));
    match preserve_config(&path) {
        Ok(backup) => log_warn(format!("Kept the previous config as {}", backup.display())),
        Err(error) => {
            log_warn(format!("Could not back up {CONFIG_FILE_NAME}: {error}"));
            *UNPRESERVED_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
        }
    }
    defaults
}

/// Fails instead of overwriting a config that could be neither loaded nor backed up.
pub fn save_config(dir: &Path, cfg: &AppConfig) -> io::Result<()> {
    let path = dir.join(CONFIG_FILE_NAME);
    let mut unpreserved = UNPRESERVED_CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let pending = unpreserved.as_deref() == Some(path.as_path());
    match read_config(&path) {
        Ok(_) if !pending => {}
        Err(error) if error.is_missing() => {}
        _ => {
            preserve_config(&path)?;
        }
    }
    if pending {
        *unpreserved = None;
    }
    atomic_write_json(&path, cfg, true)
}

pub fn load_session_state(dir: &Path) -> SessionState {
    let path = dir.join(STATE_FILE_NAME);
    let Ok(raw) = fs::read_to_string(path) else {
        return SessionState::default();
    };
    let Ok(mut state) = serde_json::from_str::<SessionState>(&raw) else {
        return SessionState::default();
    };
    state.window = state.window.and_then(WindowBounds::sanitized);
    state
}

pub fn save_session_state(dir: &Path, state: &SessionState) {
    let _ = atomic_write_json(&dir.join(STATE_FILE_NAME), state, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_accepts_only_the_supported_codes() {
        assert_eq!(Language::parse("en"), Some(Language::En));
        assert_eq!(Language::parse("pt-BR"), Some(Language::PtBr));
        for invalid in ["", "EN", "pt", "pt-br", "pt_BR", " en", "en ", "es", "pt-BR\0"] {
            assert_eq!(Language::parse(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn language_defaults_round_trips_and_falls_back_to_english() {
        let mut cfg = default_config();
        assert_eq!(cfg.language, Language::En);
        let json = serde_json::to_value(&cfg).unwrap();
        assert!(json.get("language").is_none());
        assert_eq!(parse_config_str(&json.to_string()).unwrap(), cfg);

        cfg.language = Language::PtBr;
        let mut json = serde_json::to_value(&cfg).unwrap();
        assert_eq!(json["language"], "pt-BR");
        let parsed = parse_config_str(&json.to_string()).unwrap();
        assert_eq!(parsed, cfg);
        // Saving other settings must keep the language.
        let mut saved = parsed.clone();
        AppSettings::from_config(&parsed).apply_to(&mut saved);
        assert_eq!(saved, parsed);

        cfg.language = Language::En;
        cfg.apps.truncate(1);
        for invalid in [
            serde_json::json!("pt-br"),
            serde_json::json!("<script>"),
            serde_json::json!(5),
            serde_json::json!(null),
            serde_json::json!({ "code": "pt-BR" }),
        ] {
            json["language"] = invalid.clone();
            json["apps"] = serde_json::to_value(&cfg.apps).unwrap();
            assert_eq!(
                parse_config_str(&json.to_string()).as_ref(),
                Some(&cfg),
                "{invalid}"
            );
        }
    }

    #[test]
    fn accent_color_accepts_only_six_digit_hex() {
        assert_eq!(validate_accent_color("#AbCdEf").as_deref(), Some("#abcdef"));
        for invalid in [
            "",
            "#",
            "#fff",
            "6366f1",
            "#6366f1ff",
            "#6366g1",
            " #6366f1",
            "#6366f1 ",
            "##6366f",
            "#6366f1;",
            "#+12345",
            "#ééé",
            "red",
            "var(--x)",
        ] {
            assert_eq!(validate_accent_color(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn accent_color_defaults_round_trips_and_drops_invalid_values() {
        let mut cfg = default_config();
        assert_eq!(cfg.accent_color(), DEFAULT_ACCENT_COLOR);
        assert!(!serde_json::to_string(&cfg).unwrap().contains("accentColor"));

        cfg.accent_color = Some("#22C55E".to_owned());
        let parsed = parse_config_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(parsed.accent_color(), "#22c55e");
        // Saving other settings must keep the accent.
        let mut saved = parsed.clone();
        AppSettings::from_config(&parsed).apply_to(&mut saved);
        assert_eq!(saved, parsed);

        cfg.accent_color = Some("url(https://evil.test)".to_owned());
        let parsed = parse_config_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(parsed.accent_color, None);
        assert_eq!(parsed.apps, cfg.apps);
    }

    #[test]
    fn custom_css_round_trips_and_is_omitted_when_blank() {
        let mut cfg = default_config();
        assert!(!serde_json::to_string(&cfg).unwrap().contains("customCss"));
        cfg.apps[0].custom_css = "body { color: \"red\"; }\n".to_owned();
        let saved = serde_json::to_string(&cfg).unwrap();
        assert_eq!(parse_config_str(&saved), Some(cfg));
    }

    #[test]
    fn custom_css_validation_normalizes_blank_and_rejects_oversized_text() {
        assert_eq!(validate_custom_css(" \n\t"), Ok(String::new()));
        let max = "a".repeat(MAX_CUSTOM_CSS_BYTES);
        assert_eq!(validate_custom_css(&max), Ok(max.clone()));
        assert!(validate_custom_css(&(max + "a")).is_err());
    }

    #[test]
    fn custom_css_script_escapes_text_and_targets_the_configured_host() {
        let mut entry = default_config().apps.remove(0);
        entry.url = "https://www.example.com:8443/path".to_owned();
        entry.custom_css = "\"); alert(1); //\n".to_owned();
        assert!(custom_css_script(&entry)
            .unwrap()
            .ends_with(r#"("example.com:8443", "\"); alert(1); //\n");"#));
        entry.url = "not a url".to_owned();
        assert_eq!(custom_css_script(&entry), None);
    }

    #[test]
    fn read_paths_accept_full_drive_and_unc_paths_and_normalize_verbatim() {
        for (input, expected) in [
            (r"C:\fixtures\db file.db", r"C:\fixtures\db file.db"),
            (r"\\?\c:\fixtures\meter.db", r"c:\fixtures\meter.db"),
            (r"\\server\share\file", r"\\server\share\file"),
            (r"\\?\uNc\server\share\file", r"\\server\share\file"),
        ] {
            assert_eq!(sanitize_read_file(input).as_deref(), Some(expected));
        }
    }

    #[test]
    fn read_paths_reject_windows_device_names_namespaces_and_aliases() {
        for input in [
            "",
            r"db.sqlite",
            r"C:db.sqlite",
            r"\db.sqlite",
            r"C:\",
            r"C:\fixtures\",
            r"\\server\share",
            r"\\\server\share\file",
            r"\\.\C:\fixtures\file",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\file",
            r"\\?\Volume{GUID}\file",
            r"\\?\\\server\share\file",
            r"\??\C:\file",
            r"\\server\pipe\file",
            r"\\server\mailslot\file",
            r"\\server\IPC$\file",
            r"C:/fixtures/file",
            r"C:\fixtures\..\file",
            r"C:\fixtures\.\file",
            r"C:\fixtures\\file",
            r"C:\PROGRA~1\file",
            r"C:\fixtures.\file",
            r"C:\fixtures \file",
            r"C:\file:stream",
            r"C:\fixtures\NUL.db",
            r"C:\CON .txt",
            r"C:\COM¹\file",
            r"C:\LPT9.bin",
            r"C:\CONOUT$",
            r"C:\file?",
            r"C:\file*",
            "C:\\bad\0.db",
            "C:\\bad\u{007f}.db",
            "C:\\bad\n.db",
        ] {
            assert_eq!(sanitize_read_file(input), None, "{input:?}");
        }
    }

    #[test]
    fn read_paths_deduplicate_normalized_paths_and_cap_valid_entries() {
        let mut input = vec![
            r"\\?\C:\data\one.db".into(),
            r"c:\DATA\ONE.db".into(),
            "bad".into(),
        ];
        input.extend((2..12).map(|n| format!(r"C:\data\{n}.db")));
        let files = sanitize_read_files(input);
        assert_eq!(files.len(), MAX_PERSISTENT_READ_FILES);
        assert_eq!(files[0], r"C:\data\one.db");
        assert_eq!(files[7], r"C:\data\8.db");
    }

    #[test]
    fn persistent_files_are_neria_exact_https_origin_only() {
        for (raw, eligible) in [
            ("https://neria.lol", true),
            ("https://NERIA.LOL:443/path?q=1", true),
            ("https://maxroll.gg", false),
            ("https://evil.neria.lol", false),
            ("http://neria.lol", false),
            ("https://neria.lol:444", false),
            ("https://neria.lol.evil.test", false),
            ("https://neria.lol./", false),
            ("file:///neria.lol", false),
            ("blob:https://neria.lol/id", false),
        ] {
            let url = Url::parse(raw).unwrap();
            assert_eq!(
                is_persistent_read_files_eligible_url(&url),
                eligible,
                "{raw}"
            );
            let files = vec![r"C:\data\encounters.db".into()];
            assert_eq!(
                !files_for_app_save(None, &url, files.clone()).is_empty(),
                eligible,
                "{raw}"
            );
            let json = serde_json::json!({"apps":[{"id":"test", "name":"Test", "url":raw, "persistentReadFiles":files}]});
            assert_eq!(
                parse_config_str(&json.to_string())
                    .is_some_and(|cfg| !cfg.apps[0].persistent_read_files.is_empty()),
                eligible,
                "{raw}"
            );
        }
        assert!(files_for_app_save(
            Some("https://maxroll.gg"),
            &Url::parse("https://neria.lol").unwrap(),
            vec![r"C:\data\file.db".into()]
        )
        .is_empty());
    }

    #[test]
    fn saving_requires_native_selection_or_an_existing_saved_path() {
        let file = r"C:\data\encounters.db".to_owned();
        assert!(!read_files_authorized_for_save(
            std::slice::from_ref(&file),
            &[],
            &[]
        ));
        assert!(read_files_authorized_for_save(
            std::slice::from_ref(&file),
            &[],
            &[file.to_uppercase()]
        ));
        assert!(read_files_authorized_for_save(
            std::slice::from_ref(&file),
            &[file.to_uppercase()],
            &[]
        ));
        assert!(!read_files_authorized_for_save(
            &[file.clone(), r"C:\secrets\forged.db".into()],
            &[],
            &[file]
        ));
    }

    // Windows paths only join correctly on Windows.
    #[cfg(windows)]
    #[test]
    fn loa_logs_detection_handles_default_legacy_and_missing_paths() {
        let local_app_data = OsStr::new(r"C:\Users\Test\AppData\Local");
        let user_profile = OsStr::new(r"C:\Users\Test");
        let default_db = r"C:\Users\Test\AppData\Local\LOA Logs\encounters.db";
        let legacy_db = r"C:\Users\Test\NeriaData\encounters.db";

        assert_eq!(sanitize_read_file(default_db).as_deref(), Some(default_db));

        let detected_default = detect_loa_logs_sync(
            Some(local_app_data),
            Some(user_profile),
            |path| same_read_path(path, default_db),
        );
        assert_eq!(
            detected_default,
            LoaLogsSyncInfo {
                detected_path: Some(default_db.to_owned()),
                legacy_link_path: Some(legacy_db.to_owned()),
                exists: true,
            }
        );

        let both_exist = detect_loa_logs_sync(
            Some(local_app_data),
            Some(user_profile),
            |path| same_read_path(path, default_db) || same_read_path(path, legacy_db),
        );
        assert_eq!(both_exist.detected_path.as_deref(), Some(default_db));
        assert!(both_exist.exists);

        let only_legacy = detect_loa_logs_sync(
            Some(local_app_data),
            Some(user_profile),
            |path| same_read_path(path, legacy_db),
        );
        assert_eq!(only_legacy.detected_path.as_deref(), Some(legacy_db));
        assert!(only_legacy.exists);

        let missing = detect_loa_logs_sync(
            Some(local_app_data),
            Some(user_profile),
            |_| false,
        );
        assert_eq!(missing.detected_path.as_deref(), Some(default_db));
        assert!(!missing.exists);
    }

    #[cfg(windows)]
    #[test]
    fn ensure_loa_logs_hardlink_creates_reuses_refreshes_and_rejects_symlinks() {
        let temp_root = std::env::temp_dir();
        let temp_root = fs::canonicalize(&temp_root)
            .ok()
            .and_then(|path| path.to_str().and_then(sanitize_read_file))
            .map(PathBuf::from)
            .unwrap_or(temp_root);
        let root = temp_root.join(format!(
            "arkesia-hardlink-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let local_app_data = root.join("LocalAppData");
        let user_profile = root.join("UserProfile");
        let loa_logs_dir = local_app_data.join("LOA Logs");
        let src_db = loa_logs_dir.join("encounters.db");
        let neria_dir = user_profile.join("NeriaData");
        let dst_db = neria_dir.join("encounters.db");
        fs::create_dir_all(&loa_logs_dir).unwrap();
        fs::create_dir_all(&user_profile).unwrap();
        fs::write(&src_db, b"encounter-v1").unwrap();

        // 1. Fresh hardlink creation returns NeriaData\encounters.db (never AppData\Local).
        let linked = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect("fresh hardlink should succeed");
        assert_eq!(
            linked,
            dst_db.to_str().unwrap(),
            "returned path must be NeriaData\\encounters.db"
        );
        let linked_path = std::path::Path::new(&linked);
        assert!(
            linked_path.starts_with(&neria_dir) && !linked_path.starts_with(&local_app_data),
            "returned path must be inside simulated NeriaData and not simulated LocalAppData: {linked}"
        );
        let rel_under_root = linked_path
            .strip_prefix(&root)
            .expect("returned path must be under test root");
        assert!(
            !rel_under_root
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("appdata\\local"),
            "relative path under test root must not contain AppData\\Local: {}",
            rel_under_root.display()
        );
        assert_eq!(
            win_hardlink::file_identity(&src_db).unwrap(),
            win_hardlink::file_identity(&dst_db).unwrap()
        );
        assert_eq!(fs::read(&dst_db).unwrap(), b"encounter-v1");

        // 2. Idempotent reuse when already hardlinked to the same file.
        let src_id_before = win_hardlink::file_identity(&src_db).unwrap();
        let reused = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect("idempotent reuse should succeed");
        assert_eq!(reused, linked);
        assert_eq!(
            win_hardlink::file_identity(&dst_db).unwrap(),
            src_id_before
        );

        // 3. Refreshing a stale regular file replaces only dst_db and never touches src_db.
        fs::remove_file(&dst_db).unwrap();
        fs::write(&dst_db, b"stale-copy").unwrap();
        assert_ne!(
            win_hardlink::file_identity(&src_db).unwrap(),
            win_hardlink::file_identity(&dst_db).unwrap()
        );
        let refreshed = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect("stale file should be replaced with hardlink");
        assert_eq!(refreshed, linked);
        assert_eq!(
            win_hardlink::file_identity(&src_db).unwrap(),
            win_hardlink::file_identity(&dst_db).unwrap()
        );
        assert_eq!(fs::read(&src_db).unwrap(), b"encounter-v1");
        assert_eq!(fs::read(&dst_db).unwrap(), b"encounter-v1");
        let backups = || {
            let mut found: Vec<_> = fs::read_dir(&neria_dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path != &dst_db)
                .collect();
            found.sort();
            found
        };
        // The replaced file survives, and nothing was backed up while the link was fresh or reused.
        let first = backups();
        assert_eq!(first.len(), 1, "{first:?}");
        let name = first[0].file_name().unwrap().to_str().unwrap();
        let stamp = name.strip_prefix("encounters.db.bak-").unwrap();
        assert!(stamp.parse::<u64>().unwrap() > 0, "{name}");
        assert_eq!(fs::read(&first[0]).unwrap(), b"stale-copy");

        // A second replacement, even within the same second, keeps both backups.
        fs::remove_file(&dst_db).unwrap();
        fs::write(&dst_db, b"second-copy").unwrap();
        ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect("second stale file should be replaced");
        let contents: Vec<_> = backups().iter().map(|path| fs::read(path).unwrap()).collect();
        assert_eq!(contents, [b"stale-copy".to_vec(), b"second-copy".to_vec()]);

        // 4. Reject symlink/reparse point target file (if OS allows symlink creation, or junction).
        fs::remove_file(&dst_db).unwrap();
        if std::os::windows::fs::symlink_file(&src_db, &dst_db).is_ok() {
            let err = ensure_loa_logs_hardlink(
                Some(local_app_data.as_os_str()),
                Some(user_profile.as_os_str()),
            )
            .expect_err("symlink target file must be rejected");
            assert!(err.contains("symlink or reparse point"), "{err}");
            fs::remove_file(&dst_db).unwrap();
        }

        // 5. Reject symlink/reparse point NeriaData directory (NTFS junction works unprivileged).
        fs::remove_dir_all(&neria_dir).unwrap();
        let junction_target = root.join("JunctionTarget");
        fs::create_dir_all(&junction_target).unwrap();
        let mklink_status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                neria_dir.to_str().unwrap(),
                junction_target.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(mklink_status.status.success(), "mklink /J failed");
        let err = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect_err("reparse point NeriaData dir must be rejected");
        assert!(err.contains("symlink or reparse point"), "{err}");
        fs::remove_dir(&neria_dir).unwrap();

        // 6. Fallback when LOA Logs\encounters.db is absent but NeriaData\encounters.db exists.
        fs::remove_file(&src_db).unwrap();
        fs::create_dir_all(&neria_dir).unwrap();
        fs::write(&dst_db, b"legacy-db").unwrap();
        let fallback = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect("existing NeriaData\\encounters.db should be accepted as fallback");
        assert_eq!(fallback, dst_db.to_str().unwrap());

        // 7. Fallback rejects reparse point NeriaData directory.
        fs::remove_dir_all(&neria_dir).unwrap();
        let mklink_fallback = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                neria_dir.to_str().unwrap(),
                junction_target.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(mklink_fallback.status.success(), "mklink /J failed");
        let err = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect_err("fallback must reject reparse point NeriaData dir");
        assert!(err.contains("symlink or reparse point"), "{err}");
        fs::remove_dir(&neria_dir).unwrap();

        // 8. Reject reparse point LOA Logs directory.
        fs::remove_dir_all(&loa_logs_dir).unwrap();
        fs::write(junction_target.join("encounters.db"), b"encounter-junc").unwrap();
        let mklink_src = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                loa_logs_dir.to_str().unwrap(),
                junction_target.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(mklink_src.status.success(), "mklink /J failed");
        let err = ensure_loa_logs_hardlink(
            Some(local_app_data.as_os_str()),
            Some(user_profile.as_os_str()),
        )
        .expect_err("reparse point LOA Logs dir must be rejected");
        assert!(err.contains("symlink or reparse point"), "{err}");
        fs::remove_dir(&loa_logs_dir).unwrap();

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn replace_hardlink_preserves_existing_dst_on_failure() {
        let root = std::env::temp_dir().join(format!(
            "loa-dock-hardlink-preserve-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let neria_dir = root.join("NeriaData");
        fs::create_dir_all(&neria_dir).unwrap();
        let src_db = root.join("src_encounters.db");
        let dst_db = neria_dir.join("encounters.db");
        fs::write(&dst_db, b"precious-existing-db").unwrap();

        // 1. Failure during hardlink creation (missing src) preserves dst_db.
        let err = win_hardlink::replace_hardlink(&src_db, &neria_dir, &dst_db)
            .expect_err("missing src should fail");
        assert!(err.contains("Could not create"), "{err}");
        assert_eq!(fs::read(&dst_db).unwrap(), b"precious-existing-db");

        // 2. Failure during rename preserves dst_db and cleans up temp hardlink.
        fs::write(&src_db, b"new-src-db").unwrap();
        let err = win_hardlink::replace_hardlink_with(&src_db, &neria_dir, &dst_db, |_, _| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "simulated rename failure",
            ))
        })
        .expect_err("failed rename should return error");
        assert!(err.contains("Could not replace stale"), "{err}");
        assert_eq!(fs::read(&dst_db).unwrap(), b"precious-existing-db");
        let entries: Vec<_> = fs::read_dir(&neria_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["encounters.db".to_owned()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn config_round_trip_preserves_loa_logs_persistent_read_files() {
        let default_db = r"C:\Users\Test\AppData\Local\LOA Logs\encounters.db";
        let raw = serde_json::json!({
            "apps": [{
                "id": "neria",
                "name": "Neria",
                "url": "https://neria.lol/",
                "persistentReadFiles": [default_db]
            }]
        })
        .to_string();
        let parsed = parse_config_str(&raw).expect("valid config");
        assert_eq!(parsed.apps[0].persistent_read_files, vec![default_db]);
        let round_trip = parse_config_str(&serde_json::to_string(&parsed).unwrap())
            .expect("round-trip config");
        assert_eq!(round_trip.apps[0].persistent_read_files, vec![default_db]);
    }

    #[test]
    fn saved_read_files_stay_with_the_exact_https_origin() {
        let fixtures = vec![r"C:\data\meter.db".into()];
        for (url, keep) in [
            ("https://NERIA.lol:443/other", true),
            ("https://neria.lol:444/other", false),
            ("https://sub.neria.lol/", false),
            ("https://other.example/", false),
            ("http://neria.lol/", false),
            ("blob:https://neria.lol/id", false),
        ] {
            assert_eq!(
                files_for_app_save(
                    Some("https://neria.lol/home"),
                    &Url::parse(url).unwrap(),
                    fixtures.clone()
                ),
                if keep { fixtures.clone() } else { Vec::new() },
                "{url}"
            );
        }
    }

    #[test]
    fn config_roundtrip_omits_empty_links_and_validates_saved_links() {
        let legacy = r#"{"apps":[{"id":"fixture","name":"Fixture","url":"https://neria.lol/"}]}"#;
        let blank = parse_config_str(legacy).unwrap();
        assert!(blank.apps[0].persistent_read_files.is_empty());
        assert!(!serde_json::to_string(&blank)
            .unwrap()
            .contains("persistentReadFiles"));
        let mut config = serde_json::to_value(blank).unwrap();
        config["apps"][0]["persistentReadFiles"] =
            serde_json::json!([r"\\?\C:\dir\File.db", r"c:\DIR\file.db", r"\\.\C:\file"]);
        let normalized = parse_config_str(&config.to_string()).unwrap();
        assert_eq!(
            normalized.apps[0].persistent_read_files,
            [r"C:\dir\File.db"]
        );
        assert_eq!(
            parse_config_str(&serde_json::to_string(&normalized).unwrap()),
            Some(normalized)
        );
        config["apps"][0]["url"] = serde_json::json!("http://neria.lol/");
        assert!(parse_config_str(&config.to_string()).unwrap().apps[0]
            .persistent_read_files
            .is_empty());
    }

    #[test]
    fn qa_read_paths_reject_leading_spaces_device_variants_and_http_to_https_upgrade() {
        for bad in [
            r"C:\ data\file.db",
            r"C:\data\ file.db",
            r"C:\CONIN$",
            r"C:\COM0.db",
            r"C:\LPT³.bin",
            r"\\server\ipc$\file.db",
        ] {
            assert_eq!(sanitize_read_file(bad), None, "{bad:?}");
        }
        let files = vec![r"C:\data\encounters.db".into()];
        assert!(files_for_app_save(
            Some("http://neria.lol/"),
            &Url::parse("https://neria.lol/").unwrap(),
            files,
        )
        .is_empty());
    }

    #[test]
    fn settings_validate_timer_bounds_and_match_only_exact_presets() {
        let defaults = AppSettings::from_config(&default_config());
        assert_eq!(defaults.preset(), Some(60));
        for seconds in [15, 60, 300] {
            let settings = AppSettings {
                hibernate_after_secs: seconds,
                minimized_hibernate_after_secs: seconds,
                ..defaults.clone()
            };
            assert_eq!(settings.preset(), Some(seconds));
            assert_eq!(
                AppSettings {
                    minimized_hibernate_after_secs: seconds + 1,
                    ..settings
                }
                .preset(),
                None
            );
        }
        for (inactive, minimized, expected) in [
            (i64::MIN, i64::MAX, (0, 86_400)),
            (86_401, -1, (86_400, 0)),
            (0, 86_400, (0, 86_400)),
            (12, 2_400, (12, 2_400)),
        ] {
            let settings = AppSettings {
                hibernate_after_secs: inactive,
                minimized_hibernate_after_secs: minimized,
                ..defaults.clone()
            }
            .validated()
            .unwrap();
            assert_eq!(
                (
                    settings.hibernate_after_secs,
                    settings.minimized_hibernate_after_secs
                ),
                expected
            );
            assert_eq!(settings.preset(), None);
        }
    }

    #[test]
    fn settings_validate_hotkey_before_applying_changes() {
        let config = default_config();
        let mut saved = config.clone();
        let settings = AppSettings::from_config(&config);
        for invalid in ["Ctrl++L", "L", "Ctrl+Ctrl+L", "Ctrl+F13"] {
            let pending = AppSettings {
                hibernate_after_secs: 0,
                global_hotkey: Some(invalid.to_owned()),
                ..settings.clone()
            };
            let result = pending.validated().map(|valid| valid.apply_to(&mut saved));
            assert!(result.unwrap_err().starts_with("Invalid global hotkey:"));
            assert_eq!(saved, config);
        }
        for disabled in [None, Some(""), Some(" \t "), Some(" nOnE ")] {
            let valid = AppSettings {
                global_hotkey: disabled.map(str::to_owned),
                ..settings.clone()
            }
            .validated()
            .unwrap();
            valid.apply_to(&mut saved);
            assert_eq!(saved.global_hotkey, None);
            let legacy = AppConfig {
                global_hotkey: disabled.map(str::to_owned),
                ..config.clone()
            };
            assert_eq!(AppSettings::from_config(&legacy).global_hotkey, None);
        }
        let valid = AppSettings {
            global_hotkey: Some(" Alt+Win+F1 ".to_owned()),
            ..settings
        }
        .validated()
        .unwrap();
        valid.apply_to(&mut saved);
        assert_eq!(saved.global_hotkey.as_deref(), Some("Alt+Win+F1"));
    }

    #[test]
    fn zoom_rounds_clamps_and_rejects_non_finite_values() {
        assert_eq!(sanitize_zoom(0.01), Some(0.50));
        assert_eq!(sanitize_zoom(0.50), Some(0.50));
        assert_eq!(sanitize_zoom(1.234), Some(1.23));
        assert_eq!(sanitize_zoom(1.236), Some(1.24));
        assert_eq!(sanitize_zoom(2.00), Some(2.00));
        assert_eq!(sanitize_zoom(3.0), Some(2.00));
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(sanitize_zoom(invalid), None);
        }
    }

    #[test]
    fn zoom_steps_accumulate_without_drift_and_reset_to_default() {
        let mut current = DEFAULT_ZOOM;
        for expected in [
            1.10, 1.20, 1.30, 1.40, 1.50, 1.60, 1.70, 1.80, 1.90, 2.00, 2.00,
        ] {
            current = ZoomStep::In.apply(current);
            assert_eq!(current, expected);
        }
        assert_eq!(ZoomStep::Out.apply(1.25), 1.15);
        assert_eq!(ZoomStep::Out.apply(0.55), 0.50);
        assert_eq!(ZoomStep::Out.apply(0.50), 0.50);
        assert_eq!(ZoomStep::Reset.apply(1.60), DEFAULT_ZOOM);
        assert_eq!(ZoomStep::In.apply(f64::NAN), 1.10);
    }

    #[test]
    fn legacy_config_defaults_hotkey_and_omits_unset_zoom_on_roundtrip() {
        let legacy = r#"{"apps":[{"id":"one","name":"One","url":"https://one.example/"}]}"#;
        let mut cfg = parse_config_str(legacy).unwrap();
        assert_eq!(cfg.global_hotkey.as_deref(), Some("Ctrl+Shift+L"));
        assert_eq!(cfg.apps[0].zoom_factor, None);
        let serialized = serde_json::to_string(&cfg).unwrap();
        assert!(!serialized.contains("zoomFactor"));
        assert_eq!(parse_config_str(&serialized), Some(cfg.clone()));

        for disabled in [None, Some(String::new()), Some("none".to_string())] {
            cfg.global_hotkey = disabled.clone();
            cfg.apps[0].zoom_factor = Some(3.25);
            let parsed = parse_config_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
            assert_eq!(parsed.global_hotkey, disabled);
            assert_eq!(parsed.apps[0].zoom_factor, Some(2.00));
        }
    }

    #[test]
    fn qa_config_handles_json_null_hotkey_negative_zoom_and_non_finite_steps() {
        let raw = r#"{
            "globalHotkey": null,
            "apps": [{"id": "one", "name": "One", "url": "https://one.example/", "zoomFactor": -5.0}]
        }"#;
        let cfg = parse_config_str(raw).unwrap();
        assert_eq!(cfg.global_hotkey, None);
        assert_eq!(cfg.apps[0].zoom_factor, Some(0.50));

        let bad_zoom_type = r#"{
            "apps": [{"id": "one", "name": "One", "url": "https://one.example/", "zoomFactor": "1.5"}]
        }"#;
        assert!(parse_config_str(bad_zoom_type).is_none());

        assert_eq!(ZoomStep::Out.apply(f64::NEG_INFINITY), 0.90);
        assert_eq!(ZoomStep::Reset.apply(f64::NAN), DEFAULT_ZOOM);
        assert_eq!(ZoomStep::Reset.apply(f64::INFINITY), DEFAULT_ZOOM);
    }

    #[test]
    fn qa_settings_clamps_extremes_and_rejects_invalid_hotkey_before_apply() {
        let clamped = AppSettings {
            hibernate_after_secs: i64::MIN,
            minimized_hibernate_after_secs: i64::MAX,
            minimize_to_tray: false,
            close_to_tray: true,
            global_hotkey: Some("  none  ".to_string()),
        }
        .validated()
        .unwrap();
        assert_eq!(clamped.hibernate_after_secs, 0);
        assert_eq!(clamped.minimized_hibernate_after_secs, MAX_HIBERNATE_SECS as i64);
        assert_eq!(clamped.global_hotkey, None);
        assert_eq!(clamped.preset(), None);

        let asymmetric = AppSettings {
            hibernate_after_secs: 15,
            minimized_hibernate_after_secs: 60,
            minimize_to_tray: true,
            close_to_tray: true,
            global_hotkey: Some("Ctrl+Shift+L".to_string()),
        }
        .validated()
        .unwrap();
        assert_eq!(asymmetric.preset(), None);

        let invalid = AppSettings {
            hibernate_after_secs: 60,
            minimized_hibernate_after_secs: 60,
            minimize_to_tray: true,
            close_to_tray: true,
            global_hotkey: Some("Ctrl+Escape".to_string()),
        }
        .validated();
        assert!(invalid.is_err());
    }

    #[test]
    fn maximizing_preserves_the_previous_normal_rectangle() {
        let normal = WindowBounds {
            x: 240,
            y: 120,
            width: 1200,
            height: 800,
            maximized: false,
        };
        let maximized_frame = WindowBounds {
            x: -8,
            y: -8,
            width: 1920,
            height: 1040,
            maximized: true,
        };
        let captured = WindowBounds::captured(Some(normal), Some(maximized_frame), true);
        assert_eq!(
            captured,
            Some(WindowBounds {
                maximized: true,
                ..normal
            })
        );
        assert_eq!(
            WindowBounds::captured(captured, Some(normal), false),
            Some(normal)
        );
    }

    #[test]
    fn startup_bounds_require_overlap_with_a_connected_monitor() {
        let bounds = WindowBounds {
            x: -1250,
            y: 20,
            width: 1200,
            height: 800,
            maximized: true,
        };
        let size = tauri::PhysicalSize::new(1920, 1080);
        let primary = tauri::PhysicalPosition::new(0, 0);
        let secondary = tauri::PhysicalPosition::new(-1920, 0);
        assert_eq!(
            Some(bounds).filter(|b| b.intersects_monitor(primary, size, 1.0)),
            None
        );
        assert!(bounds.intersects_monitor(secondary, size, 1.5));
        assert!(!WindowBounds { x: -1200, ..bounds }.intersects_monitor(primary, size, 1.0));
        assert!(WindowBounds { x: -1199, ..bounds }.intersects_monitor(primary, size, 1.0));
    }

    #[test]
    fn qa_captured_bounds_without_previous_never_persists_maximized_frame() {
        let maximized_frame = WindowBounds {
            x: -8,
            y: -8,
            width: 1920,
            height: 1040,
            maximized: true,
        };
        assert_eq!(WindowBounds::captured(None, Some(maximized_frame), true), None);
        assert_eq!(WindowBounds::captured(None, None, true), None);

        // Negative-Y monitor above primary (e.g. stacked display at 2.0 scale)
        let above = tauri::PhysicalPosition::new(0, -2160);
        let uhd = tauri::PhysicalSize::new(3840, 2160);
        let on_upper = WindowBounds {
            x: 100,
            y: -900,
            width: 1200,
            height: 800,
            maximized: false,
        };
        assert!(on_upper.intersects_monitor(above, uhd, 2.0));
        assert!(!on_upper.intersects_monitor(tauri::PhysicalPosition::new(0, 0), uhd, 2.0));
    }

    #[test]
    fn config_validation_accepts_valid_entries_and_filters_unsafe_ones() {
        let raw = r#"{
            "version": 1,
            "hibernateAfterSecs": 120,
            "minimizedHibernateAfterSecs": 999999,
            "minimizeToTray": false,
            "closeToTray": true,
            "apps": [
                { "id": "custom-1", "name": "Custom Tool", "url": "https://example.com/tool", "icon": "icons/app1.png", "keepAlive": false },
                { "id": "custom-1", "name": "Duplicate ID", "url": "https://dup.example.com/", "icon": "", "keepAlive": false },
                { "id": "bad-scheme", "name": "Evil", "url": "javascript:alert(1)", "icon": "", "keepAlive": false },
                { "id": "bad-file", "name": "Local", "url": "file:///C:/Windows/win.ini", "icon": "", "keepAlive": false },
                { "id": "bad-icon", "name": "Traversal", "url": "https://safe.example.com/", "icon": "../secret.png", "keepAlive": true },
                { "id": "bad id!", "name": "Bad ID", "url": "https://safe2.example.com/", "icon": "", "keepAlive": false }
            ]
        }"#;

        let cfg = parse_config_str(raw).expect("should parse valid subset");
        assert_eq!(cfg.hibernate_after_secs, 120);
        assert_eq!(cfg.minimized_hibernate_after_secs, MAX_HIBERNATE_SECS);
        assert!(!cfg.minimize_to_tray);
        assert!(cfg.close_to_tray);
        assert_eq!(cfg.apps.len(), 2);
        assert_eq!(cfg.apps[0].id, "custom-1");
        assert_eq!(cfg.apps[0].icon, "icons/app1.png");
        // Traversal icon must be stripped to "" rather than preserved
        assert_eq!(cfg.apps[1].id, "bad-icon");
        assert_eq!(cfg.apps[1].icon, "");
        assert!(cfg.apps[1].keep_alive);
    }

    #[test]
    fn config_falls_back_when_json_invalid_or_empty_apps() {
        assert!(parse_config_str("not valid json").is_none());
        assert!(parse_config_str(r#"{"version": 1, "apps": []}"#).is_none());
        let defaults = default_config();
        assert_eq!(defaults.apps.len(), 7);
        assert!(defaults.close_to_tray);
        assert_eq!(defaults.apps[0].id, "neria");
        assert!(defaults.apps[0].keep_alive);
    }

    #[test]
    fn reorder_and_move_helpers_validate_permutations_and_clamp_bounds() {
        let mut apps = default_config().apps;
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();

        // Reverse order is a valid permutation
        let mut reversed = ids.clone();
        reversed.reverse();
        assert!(reorder_apps_in_place(&mut apps, &reversed));
        assert_eq!(apps[0].id, "bid-calc");
        assert_eq!(apps.last().unwrap().id, "neria");

        // Duplicate or unknown IDs must be rejected without mutating
        assert!(!reorder_apps_in_place(&mut apps, &["neria".to_string()]));
        let mut bad = reversed.clone();
        bad[0] = "unknown-id".to_string();
        assert!(!reorder_apps_in_place(&mut apps, &bad));

        // Move up/down clamps cleanly at bounds
        assert_eq!(move_app_by_offset(&mut apps, "bid-calc", -1), None);
        assert_eq!(move_app_by_offset(&mut apps, "bid-calc", 1), Some(1));
        assert_eq!(apps[1].id, "bid-calc");
    }

    #[test]
    fn normalize_url_and_slugify_handle_bare_domains_and_dedupe() {
        assert_eq!(
            normalize_user_url("youtube.com/watch?v=1").unwrap().as_str(),
            "https://youtube.com/watch?v=1"
        );
        for (raw, expected) in [
            ("localhost:3000", "http://localhost:3000/"),
            ("LOCALHOST:3000/app?q=1", "http://localhost:3000/app?q=1"),
            ("127.0.0.1:8080", "http://127.0.0.1:8080/"),
            ("example.com:8080", "https://example.com:8080/"),
            ("example.com:8080/a:b", "https://example.com:8080/a:b"),
            (" http://example.com:8080 ", "http://example.com:8080/"),
            ("https://localhost:3000", "https://localhost:3000/"),
        ] {
            assert_eq!(normalize_user_url(raw).unwrap().as_str(), expected, "{raw}");
        }
        for rejected in [
            "javascript:alert(1)",
            "JavaScript:alert(1)//",
            "javascript:1",
            "javascript://example.com/%0aalert(1)",
            "file:///etc/passwd",
            "file:///C:/Windows/win.ini",
            "data:text/html,<script>alert(1)</script>",
            "data:text/html;base64,PHA+",
            "about:blank",
            "blob:https://example.com/id",
            "vbscript:msgbox(1)",
            "ftp://example.com/",
            "example.com:",
            "example.com:99999",
            "example.com:80a",
            ":3000",
            "intranet:3000",
        ] {
            assert!(normalize_user_url(rejected).is_err(), "{rejected}");
        }

        let existing = default_config().apps;
        let url = normalize_user_url("https://neria.lol/custom").unwrap();
        let slug = slugify_unique_id("Neria", &url, &existing);
        assert_ne!(slug, "neria");
        assert!(slug.starts_with("neria-"));
    }

    #[test]
    fn app_name_limit_counts_characters_and_survives_a_reload() {
        let name = "ã".repeat(MAX_APP_NAME_CHARS);
        assert!(!is_app_name_too_long(&name));
        assert!(is_app_name_too_long(&format!("{name}a")));
        let mut cfg = default_config();
        cfg.apps[0].name = name;
        assert_eq!(parse_config_str(&serde_json::to_string(&cfg).unwrap()), Some(cfg));
    }

    fn config_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "loa-dock-config-{name}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unusable_config_is_backed_up_before_a_save_replaces_it() {
        let dir = config_test_dir("bad");
        let path = dir.join(CONFIG_FILE_NAME);
        let bad = dir.join("config.json.bad");
        fs::write(&path, b"{ \"apps\": [ broken").unwrap();

        assert_eq!(load_or_init_config(&dir), default_config());
        assert_eq!(fs::read(&path).unwrap(), b"{ \"apps\": [ broken", "left for the user to fix");
        assert_eq!(fs::read(&bad).unwrap(), b"{ \"apps\": [ broken");

        // Loading the same file again adds no copies.
        load_or_init_config(&dir);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);

        let cfg = default_config();
        save_config(&dir, &cfg).unwrap();
        assert_eq!(load_saved_config(&dir), Some(cfg.clone()));
        assert_eq!(fs::read(&bad).unwrap(), b"{ \"apps\": [ broken");

        // A file broken while the app runs is kept too, without replacing the first backup.
        fs::write(&path, b"\xff\xfe").unwrap();
        save_config(&dir, &cfg).unwrap();
        assert_eq!(fs::read(&bad).unwrap(), b"{ \"apps\": [ broken");
        let contents: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(contents.len(), 3);
        assert!(contents.contains(&b"\xff\xfe".to_vec()));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_errors_tell_read_failures_from_invalid_contents() {
        let dir = config_test_dir("errors");
        let path = dir.join(CONFIG_FILE_NAME);
        assert!(read_config(&path).unwrap_err().is_missing());
        for invalid in [&b"nope"[..], b"\xff", br#"{"apps":[]}"#] {
            fs::write(&path, invalid).unwrap();
            let error = read_config(&path).unwrap_err();
            assert!(matches!(error, ConfigError::Invalid(_)), "{error}");
            assert!(!error.is_missing());
        }
        fs::remove_file(&path).unwrap();

        // A folder in its place cannot be read or backed up, so saving must fail and leave it alone.
        fs::create_dir(&path).unwrap();
        let error = read_config(&path).unwrap_err();
        assert!(matches!(error, ConfigError::Read(_)) && !error.is_missing(), "{error}");
        assert_eq!(load_or_init_config(&dir), default_config());
        assert!(save_config(&dir, &default_config()).is_err());
        assert!(path.is_dir());

        // Once readable again, the file that was never loaded is still backed up before the save.
        fs::remove_dir(&path).unwrap();
        let mut user = default_config();
        user.apps.truncate(2);
        let user = serde_json::to_vec(&user).unwrap();
        fs::write(&path, &user).unwrap();
        save_config(&dir, &default_config()).unwrap();
        assert_eq!(fs::read(dir.join("config.json.bad")).unwrap(), user);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn session_state_sanitizes_invalid_bounds_and_preserves_multimonitor_coords() {
        let minimized_garbage = WindowBounds {
            x: -32000,
            y: -32000,
            width: 160,
            height: 28,
            maximized: false,
        };
        assert!(minimized_garbage.sanitized().is_none());

        // Negative x on a left-of-primary monitor is valid
        let left_monitor = WindowBounds {
            x: -1600,
            y: 40,
            width: 1280,
            height: 820,
            maximized: false,
        };
        assert_eq!(left_monitor.sanitized(), Some(left_monitor));

        // Too-small dimensions clamp to safe minimums
        let tiny = WindowBounds {
            x: 100,
            y: 100,
            width: 200,
            height: 150,
            maximized: true,
        };
        let sanitized = tiny.sanitized().unwrap();
        assert_eq!(sanitized.width, MIN_WINDOW_WIDTH);
        assert_eq!(sanitized.height, MIN_WINDOW_HEIGHT);
        assert!(sanitized.maximized);
    }

    #[test]
    fn settings_roundtrip_preserves_apps_zoom_keep_alive_and_session_state() {
        let dir = std::env::temp_dir().join(format!(
            "arkesia-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = load_or_init_config(&dir);
        assert_eq!(cfg.apps.len(), 7);
        assert!(dir.join(CONFIG_FILE_NAME).exists());
        cfg.apps[0].zoom_factor = Some(1.25);
        cfg.apps.push(AppConfigEntry {
            id: "custom".to_owned(),
            name: "Custom".to_owned(),
            url: "https://example.org/".to_owned(),
            icon: String::new(),
            keep_alive: true,
            zoom_factor: Some(0.80),
            persistent_read_files: Vec::new(),
            custom_css: String::new(),
        });
        save_config(&dir, &cfg).unwrap();

        let state = SessionState {
            version: 1,
            last_active_app_id: Some("neria".to_string()),
            window: Some(WindowBounds {
                x: 120,
                y: 80,
                width: 1440,
                height: 900,
                maximized: false,
            }),
        };
        save_session_state(&dir, &state);
        let session_before = fs::read(dir.join(STATE_FILE_NAME)).unwrap();

        let mut saved = load_saved_config(&dir).unwrap();
        AppSettings {
            hibernate_after_secs: 0,
            minimized_hibernate_after_secs: 300,
            minimize_to_tray: false,
            close_to_tray: false,
            global_hotkey: None,
        }
        .validated()
        .unwrap()
        .apply_to(&mut saved);
        save_config(&dir, &saved).unwrap();

        let loaded = load_saved_config(&dir).unwrap();
        assert_eq!(loaded, saved);
        assert_eq!(loaded.apps, cfg.apps);
        assert_eq!(loaded.version, cfg.version);
        assert_eq!(loaded.hibernate_after_secs, 0);
        assert_eq!(loaded.minimized_hibernate_after_secs, 300);
        assert!(!loaded.minimize_to_tray);
        assert!(!loaded.close_to_tray);
        assert_eq!(loaded.global_hotkey, None);
        assert_eq!(load_session_state(&dir), state);
        assert_eq!(fs::read(dir.join(STATE_FILE_NAME)).unwrap(), session_before);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
