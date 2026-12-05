use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
use tauri::Url;

pub const APP_VERSION: &str = env!("APP_BUILD_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/Heaugs/loa-dock/releases/latest";
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/Heaugs/loa-dock/releases/latest";

const MAX_API_BYTES: usize = 512 * 1024;
const MAX_CHECKSUM_BYTES: usize = 64 * 1024;
const MAX_BINARY_BYTES: usize = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

const EXPECTED_ASSET_NAMES: &[&str] = &["LOA Dock.exe", "LOA.Dock.exe", "loa-dock.exe"];
const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS.txt";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256_url: Option<String>,
    pub can_self_update: bool,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallUpdateResult {
    pub restarting: bool,
    pub opened_browser: bool,
    pub message: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_allowed_github_url(url: &Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    if let Some(port) = url.port() {
        if port != 443 {
            return false;
        }
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    ALLOWED_GITHUB_HOSTS.contains(&lower.as_str())
}

pub fn parse_sha256sums(contents: &str, candidate_names: &[&str]) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let (Some(hash), Some(rest)) = (parts.next(), parts.next()) else {
            continue;
        };
        let rest = rest.trim().trim_start_matches('*');
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if candidate_names
            .iter()
            .any(|name| rest.eq_ignore_ascii_case(name))
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn parse_latest_release_json(
    current_version: &str,
    body: &[u8],
    dir_writable: bool,
) -> Result<UpdateCheckResult, String> {
    let release: GitHubRelease = serde_json::from_slice(body)
        .map_err(|_| "GitHub returned an unexpected release response.".to_string())?;

    if release.draft || release.prerelease {
        return Ok(UpdateCheckResult {
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            update_available: false,
            release_url: RELEASES_PAGE_URL.to_string(),
            asset_name: None,
            download_url: None,
            sha256_url: None,
            can_self_update: false,
            fallback_reason: None,
        });
    }

    let latest_clean = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let update_available = is_newer_version(current_version, &latest_clean);

    let release_url = Url::parse(&release.html_url)
        .ok()
        .filter(is_allowed_github_url)
        .map(|u| u.to_string())
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());

    let exe_asset = release.assets.iter().find(|a| {
        EXPECTED_ASSET_NAMES
            .iter()
            .any(|expected| a.name.eq_ignore_ascii_case(expected))
    });
    let sha_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAME));

    let download_url = exe_asset.and_then(|a| {
        Url::parse(&a.browser_download_url)
            .ok()
            .filter(is_allowed_github_url)
            .map(|u| u.to_string())
    });
    let sha256_url = sha_asset.and_then(|a| {
        Url::parse(&a.browser_download_url)
            .ok()
            .filter(is_allowed_github_url)
            .map(|u| u.to_string())
    });
    let asset_name = exe_asset.map(|a| a.name.clone());

    let (can_self_update, fallback_reason) = if !update_available {
        (false, None)
    } else if download_url.is_none() {
        (
            false,
            Some("Release does not contain a Windows LOA Dock binary.".to_string()),
        )
    } else if sha256_url.is_none() {
        (
            false,
            Some("Release is missing SHA256SUMS.txt; opening GitHub release page instead.".to_string()),
        )
    } else if !dir_writable {
        (
            false,
            Some("App folder is read-only; opening GitHub release page instead.".to_string()),
        )
    } else {
        (true, None)
    };

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: latest_clean,
        update_available,
        release_url,
        asset_name,
        download_url,
        sha256_url,
        can_self_update,
        fallback_reason,
    })
}

pub fn is_current_exe_dir_writable() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let probe = dir.join(format!(".loa-dock-write-test-{}.tmp", std::process::id()));
    if fs::write(&probe, b"ok").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

pub fn check_latest_release() -> Result<UpdateCheckResult, String> {
    let api_url =
        Url::parse(LATEST_RELEASE_API_URL).map_err(|_| "Invalid GitHub API URL.".to_string())?;
    let body = fetch_github_bytes(&api_url, MAX_API_BYTES, true)?;
    let writable = is_current_exe_dir_writable();
    parse_latest_release_json(APP_VERSION, &body, writable)
}

pub fn download_and_verify_update(info: &UpdateCheckResult) -> Result<PathBuf, String> {
    let dl_str = info
        .download_url
        .as_deref()
        .ok_or_else(|| "No download URL available for this release.".to_string())?;
    let sha_str = info
        .sha256_url
        .as_deref()
        .ok_or_else(|| "No SHA256SUMS.txt available for this release.".to_string())?;

    let dl_url = Url::parse(dl_str).map_err(|_| "Invalid download URL.".to_string())?;
    let sha_url = Url::parse(sha_str).map_err(|_| "Invalid checksum URL.".to_string())?;
    if !is_allowed_github_url(&dl_url) || !is_allowed_github_url(&sha_url) {
        return Err("Refused update from untrusted host.".to_string());
    }

    let sha_bytes = fetch_github_bytes(&sha_url, MAX_CHECKSUM_BYTES, false)?;
    let sha_text = std::str::from_utf8(&sha_bytes)
        .map_err(|_| "Invalid UTF-8 in SHA256SUMS.txt.".to_string())?;

    let mut names_to_match: Vec<&str> = EXPECTED_ASSET_NAMES.to_vec();
    if let Some(ref name) = info.asset_name {
        names_to_match.push(name.as_str());
    }
    let expected_hash = parse_sha256sums(sha_text, &names_to_match)
        .ok_or_else(|| "Could not find LOA Dock.exe checksum in SHA256SUMS.txt.".to_string())?;

    let exe_bytes = fetch_github_bytes(&dl_url, MAX_BINARY_BYTES, false)?;
    if exe_bytes.len() < 1024 || !exe_bytes.starts_with(b"MZ") {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }

    let actual_hash = sha256_bytes(&exe_bytes)?;
    if actual_hash != expected_hash {
        return Err(format!(
            "SHA-256 verification failed (expected {expected_hash}, got {actual_hash})."
        ));
    }

    let current_exe = std::env::current_exe()
        .map_err(|_| "Could not locate the running executable.".to_string())?;
    let staged_path = staged_update_path(&current_exe);
    fs::write(&staged_path, &exe_bytes)
        .map_err(|e| format!("Could not write staged update file: {e}"))?;

    Ok(staged_path)
}

pub fn spawn_staged_updater(staged_path: &Path) -> Result<(), String> {
    let current_exe = std::env::current_exe()
        .map_err(|_| "Could not locate the running executable.".to_string())?;
    let pid = std::process::id().to_string();

    Command::new(staged_path)
        .arg("--apply-update")
        .arg(pid)
        .arg(&current_exe)
        .spawn()
        .map_err(|e| format!("Failed to launch updater process: {e}"))?;
    Ok(())
}

fn staged_update_path(current_exe: &Path) -> PathBuf {
    let mut os = OsString::from(current_exe.as_os_str());
    os.push(".new");
    PathBuf::from(os)
}

fn backup_update_path(target_exe: &Path) -> PathBuf {
    let mut os = OsString::from(target_exe.as_os_str());
    os.push(".old");
    PathBuf::from(os)
}

fn is_valid_same_dir_path(self_exe: &Path, candidate: &Path, expected_suffix: &str) -> bool {
    let (Some(self_dir), Some(cand_dir)) = (self_exe.parent(), candidate.parent()) else {
        return false;
    };
    let same_dir = match (fs::canonicalize(self_dir), fs::canonicalize(cand_dir)) {
        (Ok(a), Ok(b)) => a == b,
        _ => self_dir == cand_dir,
    };
    if !same_dir {
        return false;
    }
    candidate
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase().ends_with(expected_suffix))
        .unwrap_or(false)
}

/// Runs early at process startup (before single-instance lock or Tauri init).
/// Returns `true` if this invocation was `--apply-update` and should exit immediately.
pub fn handle_update_cli_args() -> bool {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.len() >= 4 && args[1] == "--apply-update" {
        let parent_pid = args[2].to_string_lossy().parse::<u32>().ok();
        let target = PathBuf::from(&args[3]);
        apply_update_and_relaunch(parent_pid, &target);
        return true;
    }

    if args.len() >= 3 && args[1] == "--cleanup-update" {
        let staged = PathBuf::from(&args[2]);
        if let Ok(self_exe) = std::env::current_exe() {
            if is_valid_same_dir_path(&self_exe, &staged, ".exe.new") {
                let backup = backup_update_path(&self_exe);
                thread::spawn(move || {
                    for _ in 0..15 {
                        thread::sleep(Duration::from_millis(300));
                        let s_gone = !staged.exists() || fs::remove_file(&staged).is_ok();
                        let b_gone = !backup.exists() || fs::remove_file(&backup).is_ok();
                        if s_gone && b_gone {
                            break;
                        }
                    }
                });
            }
        }
    }

    false
}

fn apply_update_and_relaunch(parent_pid: Option<u32>, target_exe: &Path) {
    let Ok(self_exe) = std::env::current_exe() else {
        return;
    };
    if !is_valid_same_dir_path(&self_exe, target_exe, ".exe") {
        return;
    }

    if let Some(pid) = parent_pid {
        wait_for_pid_exit(pid, Duration::from_secs(15));
    }

    let backup = backup_update_path(target_exe);
    let mut swapped = false;

    for _ in 0..30 {
        let _ = fs::remove_file(&backup);
        let moved_old = !target_exe.exists() || fs::rename(target_exe, &backup).is_ok();
        if moved_old {
            match fs::copy(&self_exe, target_exe) {
                Ok(_) => {
                    swapped = true;
                    break;
                }
                Err(_) => {
                    if backup.exists() {
                        let _ = fs::rename(&backup, target_exe);
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(200));
    }

    if swapped {
        let _ = Command::new(target_exe)
            .arg("--cleanup-update")
            .arg(&self_exe)
            .spawn();
    } else if target_exe.exists() {
        let _ = Command::new(target_exe).spawn();
    }
}

#[cfg(windows)]
fn wait_for_pid_exit(pid: u32, timeout: Duration) {
    const SYNCHRONIZE: u32 = 0x0010_0000;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(h_handle: *mut std::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
    }

    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            let _ = WaitForSingleObject(handle, ms);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_pid_exit(_pid: u32, _timeout: Duration) {
    thread::sleep(Duration::from_millis(500));
}

#[cfg(windows)]
pub fn sha256_bytes(data: &[u8]) -> Result<String, String> {
    type NtStatus = i32;
    type Handle = *mut std::ffi::c_void;

    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptOpenAlgorithmProvider(
            ph_algorithm: *mut Handle,
            psz_alg_id: *const u16,
            psz_implementation: *const u16,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptCloseAlgorithmProvider(h_algorithm: Handle, dw_flags: u32) -> NtStatus;
        fn BCryptCreateHash(
            h_algorithm: Handle,
            ph_hash: *mut Handle,
            pb_hash_object: *mut u8,
            cb_hash_object: u32,
            pb_secret: *const u8,
            cb_secret: u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptHashData(
            h_hash: Handle,
            pb_input: *const u8,
            cb_input: u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptFinishHash(
            h_hash: Handle,
            pb_output: *mut u8,
            cb_output: u32,
            dw_flags: u32,
        ) -> NtStatus;
        fn BCryptDestroyHash(h_hash: Handle) -> NtStatus;
    }

    let alg_name: Vec<u16> = "SHA256".encode_utf16().chain(std::iter::once(0)).collect();
    let mut alg: Handle = std::ptr::null_mut();
    let mut hash: Handle = std::ptr::null_mut();
    let mut digest = [0u8; 32];

    unsafe {
        if BCryptOpenAlgorithmProvider(&mut alg, alg_name.as_ptr(), std::ptr::null(), 0) < 0 {
            return Err("Failed to initialize Windows SHA-256 provider.".to_string());
        }
        let status = BCryptCreateHash(
            alg,
            &mut hash,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            0,
            0,
        );
        if status < 0 {
            let _ = BCryptCloseAlgorithmProvider(alg, 0);
            return Err("Failed to create SHA-256 hash handle.".to_string());
        }

        let mut hash_ok = true;
        for chunk in data.chunks(1024 * 1024) {
            if BCryptHashData(hash, chunk.as_ptr(), chunk.len() as u32, 0) < 0 {
                hash_ok = false;
                break;
            }
        }
        let finish_ok =
            hash_ok && BCryptFinishHash(hash, digest.as_mut_ptr(), digest.len() as u32, 0) >= 0;

        let _ = BCryptDestroyHash(hash);
        let _ = BCryptCloseAlgorithmProvider(alg, 0);

        if !finish_ok {
            return Err("Failed to compute SHA-256 digest.".to_string());
        }
    }

    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

#[cfg(not(windows))]
pub fn sha256_bytes(_data: &[u8]) -> Result<String, String> {
    Err("SHA-256 verification is only implemented on Windows.".to_string())
}

#[cfg(windows)]
fn fetch_github_bytes(
    start_url: &Url,
    max_bytes: usize,
    is_json_api: bool,
) -> Result<Vec<u8>, String> {
    type HInternet = *mut std::ffi::c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_QUERY_LOCATION: u32 = 33;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;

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
            lp_buffer: *const std::ffi::c_void,
            dw_buffer_length: u32,
        ) -> i32;
        fn WinHttpAddRequestHeaders(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            dw_modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            h_request: HInternet,
            lpsz_headers: *const u16,
            dw_headers_length: u32,
            lp_optional: *mut std::ffi::c_void,
            dw_optional_length: u32,
            dw_total_length: u32,
            dw_context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(h_request: HInternet, lp_reserved: *mut std::ffi::c_void) -> i32;
        fn WinHttpQueryHeaders(
            h_request: HInternet,
            dw_info_level: u32,
            pwsz_name: *const u16,
            lp_buffer: *mut std::ffi::c_void,
            lpdw_buffer_length: *mut u32,
            lpdw_index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(h_request: HInternet, lpdw_number_of_bytes: *mut u32) -> i32;
        fn WinHttpReadData(
            h_request: HInternet,
            lp_buffer: *mut std::ffi::c_void,
            dw_number_of_bytes_to_read: u32,
            lpdw_number_of_bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(h_internet: HInternet) -> i32;
    }

    struct HandleGuard(HInternet);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let mut current_url = start_url.clone();
    let user_agent = to_wide(&format!("LOA-Dock/{APP_VERSION}"));
    let session = unsafe {
        WinHttpOpen(
            user_agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("Failed to initialize Windows HTTP client.".to_string());
    }
    let _session_guard = HandleGuard(session);
    unsafe {
        let _ = WinHttpSetTimeouts(session, 5_000, 10_000, 10_000, 30_000);
    }

    for _hop in 0..=MAX_REDIRECTS {
        if !is_allowed_github_url(&current_url) {
            return Err("Blocked redirect to untrusted host.".to_string());
        }

        let host = current_url
            .host_str()
            .ok_or_else(|| "Missing host in URL.".to_string())?;
        let port = current_url.port_or_known_default().unwrap_or(443);
        let mut path_and_query = current_url.path().to_string();
        if path_and_query.is_empty() {
            path_and_query.push('/');
        }
        if let Some(q) = current_url.query() {
            path_and_query.push('?');
            path_and_query.push_str(q);
        }

        let host_w = to_wide(host);
        let connect = unsafe { WinHttpConnect(session, host_w.as_ptr(), port, 0) };
        if connect.is_null() {
            return Err("Could not connect to GitHub.".to_string());
        }
        let _connect_guard = HandleGuard(connect);

        let verb_w = to_wide("GET");
        let path_w = to_wide(&path_and_query);
        let request = unsafe {
            WinHttpOpenRequest(
                connect,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if request.is_null() {
            return Err("Failed to open GitHub HTTP request.".to_string());
        }
        let _request_guard = HandleGuard(request);

        unsafe {
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let _ = WinHttpSetOption(
                request,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&never as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let headers = if is_json_api && host.eq_ignore_ascii_case("api.github.com") {
                to_wide("Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
            } else {
                to_wide("Accept: application/octet-stream\r\n")
            };
            let _ = WinHttpAddRequestHeaders(
                request,
                headers.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD,
            );

            if WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) == 0 {
                return Err("Could not reach GitHub (check your internet connection).".to_string());
            }
            if WinHttpReceiveResponse(request, std::ptr::null_mut()) == 0 {
                return Err("No response received from GitHub.".to_string());
            }

            let mut status: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status as *mut u32).cast(),
                &mut status_len,
                std::ptr::null_mut(),
            );

            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let mut loc_buf = vec![0u16; 2048];
                let mut loc_bytes = (loc_buf.len() * 2) as u32;
                if WinHttpQueryHeaders(
                    request,
                    WINHTTP_QUERY_LOCATION,
                    std::ptr::null(),
                    loc_buf.as_mut_ptr().cast(),
                    &mut loc_bytes,
                    std::ptr::null_mut(),
                ) != 0
                {
                    let len_u16 = (loc_bytes as usize / 2).min(loc_buf.len());
                    let loc_str = String::from_utf16_lossy(&loc_buf[..len_u16]);
                    let next = current_url
                        .join(loc_str.trim_end_matches('\0'))
                        .map_err(|_| "Invalid redirect URL from GitHub.".to_string())?;
                    current_url = next;
                    continue;
                }
                return Err("GitHub redirect missing Location header.".to_string());
            }

            if status != 200 {
                return Err(format!("GitHub returned HTTP {status}."));
            }

            let mut out = Vec::new();
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(request, &mut avail) == 0 {
                    return Err("Connection dropped while downloading from GitHub.".to_string());
                }
                if avail == 0 {
                    break;
                }
                let remaining = max_bytes.saturating_sub(out.len());
                if remaining == 0 {
                    return Err("Download exceeded maximum allowed size.".to_string());
                }
                let to_read = (avail as usize).min(remaining).min(65_536);
                let mut chunk = vec![0u8; to_read];
                let mut read: u32 = 0;
                if WinHttpReadData(
                    request,
                    chunk.as_mut_ptr().cast(),
                    to_read as u32,
                    &mut read,
                ) == 0
                {
                    return Err("Failed while reading response from GitHub.".to_string());
                }
                if read == 0 {
                    break;
                }
                out.extend_from_slice(&chunk[..read as usize]);
            }
            return Ok(out);
        }
    }

    Err("Too many redirects while contacting GitHub.".to_string())
}

#[cfg(not(windows))]
fn fetch_github_bytes(
    _start_url: &Url,
    _max_bytes: usize,
    _is_json_api: bool,
) -> Result<Vec<u8>, String> {
    Err("In-app updates are only supported on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_handles_v_prefix_and_ordering() {
        assert_eq!(parse_semver("v1.0.1"), Some((1, 0, 1)));
        assert_eq!(parse_semver("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("v2.0"), Some((2, 0, 0)));
        assert_eq!(parse_semver("not-a-version"), None);

        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.9", "1.1.0"));
        assert!(!is_newer_version("1.0.1", "v1.0.1"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
    }

    #[test]
    fn github_url_allowlist_requires_https_and_official_hosts() {
        assert!(is_allowed_github_url(
            &Url::parse("https://api.github.com/repos/Heaugs/loa-dock/releases/latest").unwrap()
        ));
        assert!(is_allowed_github_url(
            &Url::parse("https://objects.githubusercontent.com/github-production-release-asset-123/asset").unwrap()
        ));
        assert!(!is_allowed_github_url(
            &Url::parse("http://github.com/Heaugs/loa-dock/releases").unwrap()
        ));
        assert!(!is_allowed_github_url(
            &Url::parse("https://evil-github.com/LOA%20Dock.exe").unwrap()
        ));
        assert!(!is_allowed_github_url(
            &Url::parse("https://github.com:8443/Heaugs/loa-dock").unwrap()
        ));
    }

    #[test]
    fn parse_sha256sums_matches_binary_and_rejects_malformed_hashes() {
        let valid_hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let body = format!(
            "# comment\n\
             Checksums\n\
             {valid_hash}\n\
             deadbeef  wrong.exe\n\
             {valid_hash}  LOA Dock.exe\n"
        );
        assert_eq!(
            parse_sha256sums(&body, &["LOA.Dock.exe", "LOA Dock.exe"]),
            Some(valid_hash.to_string())
        );
        assert_eq!(parse_sha256sums("notahash  LOA Dock.exe\n", &["LOA Dock.exe"]), None);
    }

    #[test]
    fn qa_parse_sha256sums_rejects_truncated_overlong_nonhex_and_spoofed_names() {
        let valid_upper = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        let valid_lower = valid_upper.to_ascii_lowercase();
        let short_63 = &valid_lower[..63];
        let long_65 = format!("{valid_lower}a");
        let non_hex = format!("g{}", &valid_lower[1..]);

        let body = format!(
            "\r\n\
             HeaderWithoutSpaces\r\n\
             {short_63}  LOA Dock.exe\r\n\
             {long_65}  LOA Dock.exe\r\n\
             {non_hex}  LOA Dock.exe\r\n\
             {valid_lower}  LOA Dock.exe.sig\r\n\
             {valid_lower}  evil-LOA Dock.exe\r\n\
             {valid_upper} *LOA Dock.exe\r\n"
        );
        assert_eq!(
            parse_sha256sums(&body, &["LOA.Dock.exe", "LOA Dock.exe"]),
            Some(valid_lower)
        );
        assert_eq!(parse_sha256sums("", &["LOA Dock.exe"]), None);
        assert_eq!(parse_sha256sums("onlyoneword\nanother", &["LOA Dock.exe"]), None);
    }

    #[test]
    fn parse_latest_release_json_detects_update_and_fallback_conditions() {
        let json = br#"{
            "tag_name": "v1.0.1",
            "html_url": "https://github.com/Heaugs/loa-dock/releases/tag/v1.0.1",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "LOA.Dock.exe",
                    "browser_download_url": "https://github.com/Heaugs/loa-dock/releases/download/v1.0.1/LOA.Dock.exe"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/Heaugs/loa-dock/releases/download/v1.0.1/SHA256SUMS.txt"
                }
            ]
        }"#;

        let ok = parse_latest_release_json("1.0.0", json, true).unwrap();
        assert!(ok.update_available);
        assert!(ok.can_self_update);
        assert_eq!(ok.latest_version, "1.0.1");

        let readonly = parse_latest_release_json("1.0.0", json, false).unwrap();
        assert!(readonly.update_available);
        assert!(!readonly.can_self_update);
        assert!(readonly.fallback_reason.is_some());

        let up_to_date = parse_latest_release_json("1.0.1", json, true).unwrap();
        assert!(!up_to_date.update_available);
        assert!(!up_to_date.can_self_update);
    }

    #[cfg(windows)]
    #[test]
    fn windows_bcrypt_sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_bytes(b"").unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
