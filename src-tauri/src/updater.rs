use crate::AppBranding;
use ed25519_dalek::{Signature, VerifyingKey};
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
const MAX_SIGNATURE_BYTES: usize = 4 * 1024;
#[cfg(windows)]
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
const SIGNATURE_ASSET_NAME: &str = "SHA256SUMS.txt.sig";
const RELEASE_SIGNING_PUBLIC_KEY_HEX: &str =
    "f8b0f800ade2daece35220d03733f28fabf5e4771fb68c3ce44cda5bfb8888dd";
const UPDATE_PUBLIC_KEY_HEX: &str = match option_env!("LOA_DOCK_UPDATE_PUBKEY") {
    Some(key) => key,
    None => RELEASE_SIGNING_PUBLIC_KEY_HEX,
};
const MISSING_SIGNATURE: &str =
    "Release is missing a trusted SHA256SUMS.txt.sig; use a release with signed checksums.";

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
    pub signature_url: Option<String>,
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

fn decode_hex<const N: usize>(hex: &str) -> Option<[u8; N]> {
    if hex.len() != 2 * N || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; N];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
}

fn release_signing_key(hex: &str) -> Result<VerifyingKey, String> {
    if hex.is_empty() {
        return Err("This build has no release signing public key. Use an official LOA Dock build or rebuild with LOA_DOCK_UPDATE_PUBKEY.".to_string());
    }
    decode_hex(hex)
        .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
        .filter(|key| !key.is_weak())
        .ok_or_else(|| "This build has an invalid release signing public key. Use an official LOA Dock build or rebuild with a valid LOA_DOCK_UPDATE_PUBKEY.".to_string())
}

fn verify_checksum_signature(
    key: &VerifyingKey,
    checksums: &[u8],
    signature_file: &[u8],
) -> Result<(), String> {
    let signature = std::str::from_utf8(signature_file)
        .ok()
        .and_then(|hex| decode_hex(hex.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])))
        .map(|bytes| Signature::from_bytes(&bytes))
        .ok_or_else(|| {
            "SHA256SUMS.txt.sig must contain a 128-digit hex Ed25519 signature.".to_string()
        })?;
    key.verify_strict(checksums, &signature)
        .map_err(|_| "SHA256SUMS.txt.sig does not verify with the pinned release key. Use a correctly signed LOA Dock release.".to_string())
}

pub fn parse_latest_release_json(
    current_version: &str,
    body: &[u8],
    dir_writable: bool,
    public_key_hex: &str,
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
            signature_url: None,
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
    let trusted_url = |a: &GitHubAsset| {
        Url::parse(&a.browser_download_url)
            .ok()
            .filter(is_allowed_github_url)
            .map(|u| u.to_string())
    };
    let asset_url = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .and_then(trusted_url)
    };
    let download_url = exe_asset.and_then(trusted_url);
    let sha256_url = asset_url(CHECKSUM_ASSET_NAME);
    let signature_url = asset_url(SIGNATURE_ASSET_NAME);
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
            Some(
                "Release is missing SHA256SUMS.txt; opening GitHub release page instead."
                    .to_string(),
            ),
        )
    } else if signature_url.is_none() {
        (false, Some(MISSING_SIGNATURE.to_string()))
    } else if let Err(reason) = release_signing_key(public_key_hex) {
        (false, Some(reason))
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
        signature_url,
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

pub fn check_latest_release(branding: AppBranding) -> Result<UpdateCheckResult, String> {
    ensure_updates_enabled(branding)?;
    let api_url =
        Url::parse(LATEST_RELEASE_API_URL).map_err(|_| "Invalid GitHub API URL.".to_string())?;
    let body = fetch_github_bytes(&api_url, MAX_API_BYTES, true)?;
    let writable = is_current_exe_dir_writable();
    parse_latest_release_json(APP_VERSION, &body, writable, UPDATE_PUBLIC_KEY_HEX)
}

pub fn download_and_verify_update(
    branding: AppBranding,
    info: &UpdateCheckResult,
) -> Result<PathBuf, String> {
    ensure_updates_enabled(branding)?;
    let dl_str = info
        .download_url
        .as_deref()
        .ok_or_else(|| "No download URL available for this release.".to_string())?;
    let sha_str = info
        .sha256_url
        .as_deref()
        .ok_or_else(|| "No SHA256SUMS.txt available for this release.".to_string())?;
    let sig_str = info
        .signature_url
        .as_deref()
        .ok_or_else(|| MISSING_SIGNATURE.to_string())?;

    let dl_url = Url::parse(dl_str).map_err(|_| "Invalid download URL.".to_string())?;
    let sha_url = Url::parse(sha_str).map_err(|_| "Invalid checksum URL.".to_string())?;
    let sig_url = Url::parse(sig_str).map_err(|_| "Invalid signature URL.".to_string())?;
    if ![&dl_url, &sha_url, &sig_url]
        .into_iter()
        .all(is_allowed_github_url)
    {
        return Err("Refused update from untrusted host.".to_string());
    }
    let key = release_signing_key(UPDATE_PUBLIC_KEY_HEX)?;

    let signature = fetch_github_bytes(&sig_url, MAX_SIGNATURE_BYTES, false)
        .map_err(|e| format!("Could not download SHA256SUMS.txt.sig: {e}"))?;
    let sha_bytes = fetch_github_bytes(&sha_url, MAX_CHECKSUM_BYTES, false)?;
    verify_checksum_signature(&key, &sha_bytes, &signature)?;
    let sha_text = std::str::from_utf8(&sha_bytes)
        .map_err(|_| "Invalid UTF-8 in SHA256SUMS.txt.".to_string())?;

    let mut names_to_match: Vec<&str> = EXPECTED_ASSET_NAMES.to_vec();
    if let Some(ref name) = info.asset_name {
        names_to_match.push(name.as_str());
    }
    let expected_hash = parse_sha256sums(sha_text, &names_to_match)
        .ok_or_else(|| "Could not find LOA Dock.exe checksum in SHA256SUMS.txt.".to_string())?;

    let (exe_bytes, actual_hash) = fetch_and_hash_executable(&dl_url)?;
    if exe_bytes.len() < 1024 || !exe_bytes.starts_with(b"MZ") {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }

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

pub fn spawn_staged_updater(branding: AppBranding, staged_path: &Path) -> Result<(), String> {
    ensure_updates_enabled(branding)?;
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

fn ensure_updates_enabled(branding: AppBranding) -> Result<(), String> {
    if branding.updates_enabled {
        Ok(())
    } else {
        Err(format!("Self-update is disabled for {}.", branding.name))
    }
}

/// Runs early at process startup (before single-instance lock or Tauri init).
/// Returns `true` if this invocation was `--apply-update` and should exit immediately.
pub fn handle_update_cli_args(branding: AppBranding, args: impl Iterator<Item = OsString>) -> bool {
    if ensure_updates_enabled(branding).is_err() {
        return false;
    }
    let args: Vec<OsString> = args.collect();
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
type ByteSink<'a> = dyn FnMut(&[u8]) -> Result<(), String> + 'a;

#[cfg(windows)]
fn sha256_with(
    read: impl FnOnce(&mut ByteSink<'_>) -> Result<(), String>,
) -> Result<String, String> {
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

        let result = read(&mut |chunk| {
            if BCryptHashData(hash, chunk.as_ptr(), chunk.len() as u32, 0) < 0 {
                return Err("Failed to compute SHA-256 digest.".to_string());
            }
            Ok(())
        });
        let finish_ok = result.is_ok()
            && BCryptFinishHash(hash, digest.as_mut_ptr(), digest.len() as u32, 0) >= 0;

        let _ = BCryptDestroyHash(hash);
        let _ = BCryptCloseAlgorithmProvider(alg, 0);

        result?;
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

#[cfg(windows)]
fn fetch_and_hash_executable(url: &Url) -> Result<(Vec<u8>, String), String> {
    let mut bytes = Vec::new();
    let hash = sha256_with(|hash_chunk| {
        fetch_github_chunks(url, MAX_BINARY_BYTES, false, |chunk| {
            hash_chunk(chunk)?;
            bytes.extend_from_slice(chunk);
            Ok(())
        })
    })?;
    Ok((bytes, hash))
}

#[cfg(not(windows))]
fn fetch_and_hash_executable(_url: &Url) -> Result<(Vec<u8>, String), String> {
    Err("In-app updates are only supported on Windows.".to_string())
}

fn fetch_github_bytes(url: &Url, max_bytes: usize, is_json_api: bool) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    fetch_github_chunks(url, max_bytes, is_json_api, |chunk| {
        bytes.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(bytes)
}

#[cfg(windows)]
fn fetch_github_chunks(
    start_url: &Url,
    max_bytes: usize,
    is_json_api: bool,
    mut consume: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    use crate::platform::{to_wide_null, winhttp::*};

    let mut current_url = start_url.clone();
    let session = Handle::open(
        &format!("LOA-Dock/{APP_VERSION}"),
        [5_000, 10_000, 10_000, 30_000],
    )?;

    for _hop in 0..=MAX_REDIRECTS {
        if !is_allowed_github_url(&current_url) {
            return Err("Blocked redirect to untrusted host.".to_string());
        }

        let (_connect, request) = session.get(&current_url)?;
        let raw = request.raw();
        let is_api_host = current_url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("api.github.com"));

        unsafe {
            let headers = if is_json_api && is_api_host {
                to_wide_null(
                    "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
                )
            } else {
                to_wide_null("Accept: application/octet-stream\r\n")
            };
            let _ =
                WinHttpAddRequestHeaders(raw, headers.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD);

            if WinHttpSendRequest(raw, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) == 0 {
                return Err("Could not reach GitHub (check your internet connection).".to_string());
            }
            if WinHttpReceiveResponse(raw, std::ptr::null_mut()) == 0 {
                return Err("No response received from GitHub.".to_string());
            }

            let mut status: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                raw,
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
                    raw,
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

            let mut total = 0;
            let mut chunk = vec![0; max_bytes.min(65_536)];
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(raw, &mut avail) == 0 {
                    return Err("Connection dropped while downloading from GitHub.".to_string());
                }
                if avail == 0 {
                    break;
                }
                if avail as usize > max_bytes - total {
                    return Err("Download exceeded maximum allowed size.".to_string());
                }
                let to_read = (avail as usize).min(chunk.len());
                let mut read: u32 = 0;
                if WinHttpReadData(raw, chunk.as_mut_ptr().cast(), to_read as u32, &mut read) == 0 {
                    return Err("Failed while reading response from GitHub.".to_string());
                }
                if read == 0 {
                    return Err("GitHub response ended unexpectedly.".to_string());
                }
                total += read as usize;
                consume(&chunk[..read as usize])?;
            }
            return Ok(());
        }
    }

    Err("Too many redirects while contacting GitHub.".to_string())
}

#[cfg(not(windows))]
fn fetch_github_chunks(
    _start_url: &Url,
    _max_bytes: usize,
    _is_json_api: bool,
    _consume: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    Err("In-app updates are only supported on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arkesia_rejects_update_checks_and_downloads_before_io() {
        use crate::{ARKESIA_BRANDING, LOA_DOCK_BRANDING};

        let disabled = "Self-update is disabled for Arkesia.";
        assert_eq!(
            check_latest_release(ARKESIA_BRANDING).unwrap_err(),
            disabled
        );
        let info =
            parse_latest_release_json("1.0.0", br#"{"tag_name":"v1.0.0"}"#, true, "").unwrap();
        assert_eq!(
            download_and_verify_update(ARKESIA_BRANDING, &info).unwrap_err(),
            disabled
        );
        assert_eq!(
            spawn_staged_updater(ARKESIA_BRANDING, Path::new("unused")).unwrap_err(),
            disabled
        );
        let args = std::iter::from_fn(|| panic!("Disabled updater must ignore CLI arguments"));
        assert!(!handle_update_cli_args(ARKESIA_BRANDING, args));
        assert!(ensure_updates_enabled(LOA_DOCK_BRANDING).is_ok());
    }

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
            &Url::parse(
                "https://objects.githubusercontent.com/github-production-release-asset-123/asset"
            )
            .unwrap()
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
        assert_eq!(
            parse_sha256sums("notahash  LOA Dock.exe\n", &["LOA Dock.exe"]),
            None
        );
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
        assert_eq!(
            parse_sha256sums("onlyoneword\nanother", &["LOA Dock.exe"]),
            None
        );
    }

    #[test]
    fn multi_entry_sha256sums_selects_only_the_portable_exe() {
        let exe = "a".repeat(64);
        let msi = "b".repeat(64);
        let exe_line = format!("{exe}  loa-dock.exe\n");
        let msi_line = format!("{msi}  loa-dock.msi\n");
        for body in [
            format!("{exe_line}{msi_line}"),
            format!("{msi_line}{exe_line}"),
        ] {
            assert_eq!(
                parse_sha256sums(&body, EXPECTED_ASSET_NAMES),
                Some(exe.clone())
            );
        }
        // Without a valid loa-dock.exe entry the update must stop, not use the MSI hash.
        for body in [
            msi_line.clone(),
            format!("{msi_line}{}  loa-dock.exe\n", &exe[..63]),
            format!("{msi_line}{exe}  loa-dock.exe.msi\n"),
        ] {
            assert_eq!(parse_sha256sums(&body, EXPECTED_ASSET_NAMES), None);
        }
    }

    #[test]
    fn release_with_msi_listed_first_updates_from_the_portable_exe() {
        let asset = |name: &str| {
            serde_json::json!({
                "name": name,
                "browser_download_url":
                    format!("https://github.com/Heaugs/loa-dock/releases/download/v1.2.0/{name}")
            })
        };
        let mut release = serde_json::json!({
            "tag_name": "v1.2.0",
            "assets": [
                asset("loa-dock.msi"),
                asset("loa-dock.exe"),
                asset(CHECKSUM_ASSET_NAME),
                asset(SIGNATURE_ASSET_NAME)
            ]
        });
        let parse = |release: &serde_json::Value| {
            parse_latest_release_json(
                "1.1.0",
                &serde_json::to_vec(release).unwrap(),
                true,
                RELEASE_SIGNING_PUBLIC_KEY_HEX,
            )
            .unwrap()
        };

        let info = parse(&release);
        assert!(info.can_self_update);
        assert_eq!(info.asset_name.as_deref(), Some("loa-dock.exe"));
        assert!(info.download_url.unwrap().ends_with("/loa-dock.exe"));

        release["assets"].as_array_mut().unwrap().remove(1);
        let msi_only = parse(&release);
        assert!(!msi_only.can_self_update);
        assert_eq!(msi_only.download_url, None);
    }

    fn ephemeral_node_keys() -> (String, String, String) {
        let output = Command::new("node")
            .args([
                "-e",
                r#"
                const { generateKeyPairSync } = require("node:crypto");
                const { publicKey, privateKey } = generateKeyPairSync("ed25519");
                const other = generateKeyPairSync("ed25519").publicKey;
                for (const key of [publicKey, other]) {
                    console.log(key.export({ format: "der", type: "spki" }).subarray(-32).toString("hex"));
                }
                process.stdout.write(privateKey.export({ format: "pem", type: "pkcs8" }));
                "#,
            ])
            .output()
            .expect("Node.js is required for release signing tests");
        assert!(output.status.success(), "Node could not generate test keys");
        let keys = String::from_utf8(output.stdout).unwrap();
        let mut parts = keys.splitn(3, '\n');
        let hex = parts.next().unwrap().trim_end().to_string();
        let other = parts.next().unwrap().trim_end().to_string();
        let pem = parts.next().unwrap().to_string();
        (hex, other, pem)
    }

    #[test]
    fn node_cli_signature_verifies_in_rust_over_exact_checksum_bytes() {
        let (hex, wrong_hex, pem) = ephemeral_node_keys();
        let key = release_signing_key(&hex).unwrap();
        let wrong_key = release_signing_key(&wrong_hex).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "loa-dock-sign-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let checksums = dir.join(CHECKSUM_ASSET_NAME);
        let signature = dir.join(SIGNATURE_ASSET_NAME);
        let raw = b"# caf\xc3\xa9\r\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  loa-dock.exe\r\n";
        fs::write(&checksums, raw).unwrap();
        let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/ed25519-release.mjs");
        let signed = Command::new("node")
            .arg(&cli)
            .args(["sign", "--in"])
            .arg(&checksums)
            .arg("--out")
            .arg(&signature)
            .env("LOA_DOCK_SIGNING_KEY", pem)
            .output()
            .unwrap();
        assert!(
            signed.status.success(),
            "Node sign failed: {:?}",
            signed.stderr
        );
        let node_verify = |public_key: &str| {
            Command::new("node")
                .arg(&cli)
                .args(["verify", "--in"])
                .arg(&checksums)
                .arg("--sig")
                .arg(&signature)
                .args(["--pubkey", public_key])
                .env_remove("LOA_DOCK_SIGNING_KEY")
                .output()
                .unwrap()
        };
        assert!(node_verify(&hex).status.success());
        assert!(!node_verify(&wrong_hex).status.success());
        let sig_hex = fs::read_to_string(&signature).unwrap();
        fs::remove_file(checksums).unwrap();
        fs::remove_file(signature).unwrap();
        fs::remove_dir(dir).unwrap();

        assert_eq!(sig_hex.len(), 128);
        assert!(sig_hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert!(verify_checksum_signature(&key, raw, sig_hex.as_bytes()).is_ok());
        let padded = format!(" \t{}\r\n", sig_hex.to_ascii_uppercase());
        assert!(verify_checksum_signature(&key, raw, padded.as_bytes()).is_ok());

        let mut tampered = *raw;
        tampered[9] = b'1';
        assert!(
            verify_checksum_signature(&key, &tampered, sig_hex.as_bytes())
                .unwrap_err()
                .contains("does not verify")
        );
        let lf_only = std::str::from_utf8(raw).unwrap().replace("\r\n", "\n");
        assert!(verify_checksum_signature(&key, lf_only.as_bytes(), sig_hex.as_bytes()).is_err());
        assert!(verify_checksum_signature(&wrong_key, raw, sig_hex.as_bytes()).is_err());
        for bad in [&sig_hex.as_bytes()[..127], &[b'g'; 128], &[0xff]] {
            assert!(verify_checksum_signature(&key, raw, bad)
                .unwrap_err()
                .contains("128-digit hex"));
        }
        println!("Node sign and verify and Rust verify_strict accepted {} exact UTF-8 bytes with CRLF; Rust rejected tampering and LF conversion, and both rejected the wrong key.", raw.len());
    }

    #[test]
    fn pinned_release_signing_key_is_valid() {
        assert!(release_signing_key(RELEASE_SIGNING_PUBLIC_KEY_HEX).is_ok());
    }

    #[test]
    fn unset_malformed_and_weak_release_keys_are_rejected() {
        assert!(release_signing_key("")
            .unwrap_err()
            .contains("no release signing public key"));
        for malformed in ["ab".repeat(31), "zz".repeat(32), "00".repeat(32)] {
            assert!(release_signing_key(&malformed)
                .unwrap_err()
                .contains("invalid release signing public key"));
        }
    }

    #[test]
    fn parse_latest_release_json_detects_update_and_fallback_conditions() {
        let (public_key, _, _) = ephemeral_node_keys();
        let mut release: serde_json::Value = serde_json::from_str(r#"{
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
                },
                {
                    "name": "SHA256SUMS.txt.sig",
                    "browser_download_url": "https://github.com/Heaugs/loa-dock/releases/download/v1.0.1/SHA256SUMS.txt.sig"
                }
            ]
        }"#).unwrap();
        let parse = |release: &serde_json::Value, version, writable, key| {
            parse_latest_release_json(
                version,
                &serde_json::to_vec(release).unwrap(),
                writable,
                key,
            )
            .unwrap()
        };

        let ok = parse(&release, "1.0.0", true, &public_key);
        assert!(ok.update_available);
        assert!(ok.can_self_update);
        assert_eq!(ok.latest_version, "1.0.1");

        let readonly = parse(&release, "1.0.0", false, &public_key);
        assert!(readonly.update_available);
        assert!(!readonly.can_self_update);
        assert!(readonly.fallback_reason.is_some());

        let up_to_date = parse(&release, "1.0.1", true, &public_key);
        assert!(!up_to_date.update_available);
        assert!(!up_to_date.can_self_update);

        let no_key = parse(&release, "1.0.0", true, "");
        assert!(!no_key.can_self_update);
        assert!(no_key
            .fallback_reason
            .unwrap()
            .contains("no release signing public key"));

        for url in ["http://github.com/sig", "https://example.com/sig"] {
            release["assets"][2]["browser_download_url"] = url.into();
            let untrusted = parse(&release, "1.0.0", true, &public_key);
            assert!(!untrusted.can_self_update);
            assert_eq!(
                untrusted.fallback_reason.as_deref(),
                Some(MISSING_SIGNATURE)
            );
        }
        release["assets"].as_array_mut().unwrap().pop();
        let unsigned = parse(&release, "1.0.0", true, &public_key);
        assert!(!unsigned.can_self_update);
        assert_eq!(unsigned.fallback_reason.as_deref(), Some(MISSING_SIGNATURE));
        assert_eq!(
            download_and_verify_update(crate::LOA_DOCK_BRANDING, &unsigned).unwrap_err(),
            MISSING_SIGNATURE
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_bcrypt_sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_with(|_| Ok(())).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_with(|consume| {
                consume(b"a")?;
                consume(b"bc")
            })
            .unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
