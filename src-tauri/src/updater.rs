use crate::AppBranding;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use tauri::Url;

pub const APP_VERSION: &str = env!("APP_BUILD_VERSION");
pub const RELEASES_PAGE_URL: &str = "https://github.com/Heaugs/loa-dock/releases/latest";
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/Heaugs/loa-dock/releases/latest";

const MAX_API_BYTES: usize = 512 * 1024;
const MAX_SIGNATURE_BYTES: usize = 4 * 1024;
const MAX_INSTALLER_BYTES: usize = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

const ALLOWED_GITHUB_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

/// `release.yml` publishes the first form. The second is how GitHub stores Tauri's own
/// `LOA Dock_...` file name.
const INSTALLER_PREFIXES: &[&str] = &["LOA-Dock", "LOA.Dock"];
/// Silent upgrade that keeps existing shortcuts and starts the new version when it is done.
const INSTALLER_ARGS: &[&str] = &["/S", "/UPDATE", "/R"];
const UPDATE_DIR_PREFIX: &str = "loa-dock-update-";
const RELEASE_SIGNING_PUBLIC_KEY_HEX: &str =
    "f8b0f800ade2daece35220d03733f28fabf5e4771fb68c3ce44cda5bfb8888dd";
const UPDATE_PUBLIC_KEY_HEX: &str = match option_env!("LOA_DOCK_UPDATE_PUBKEY") {
    Some(key) => key,
    None => RELEASE_SIGNING_PUBLIC_KEY_HEX,
};
const MISSING_INSTALLER: &str =
    "Release does not contain exactly one LOA Dock installer; opening GitHub release page instead.";
const MISSING_SIGNATURE: &str =
    "Release does not contain exactly one trusted signature for the installer; opening GitHub release page instead.";
const OVERSIZED: &str = "Download exceeded maximum allowed size.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_url: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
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
    #[serde(default)]
    size: usize,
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

fn verify_installer_signature(
    key: &VerifyingKey,
    installer: &[u8],
    signature_file: &[u8],
) -> Result<(), String> {
    let signature = std::str::from_utf8(signature_file)
        .ok()
        .and_then(|hex| decode_hex(hex.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])))
        .map(|bytes| Signature::from_bytes(&bytes))
        .ok_or_else(|| {
            "The installer signature must be a 128-digit hex Ed25519 signature.".to_string()
        })?;
    key.verify_strict(installer, &signature)
        .map_err(|_| "The installer signature does not verify with the pinned release key. Use a correctly signed LOA Dock release.".to_string())
}

/// The only asset with one of `names` (ignoring case), or `None` if there is not exactly one.
fn single_asset<'a>(assets: &'a [GitHubAsset], names: &[String]) -> Option<&'a GitHubAsset> {
    let mut found = assets
        .iter()
        .filter(|a| names.iter().any(|name| a.name.eq_ignore_ascii_case(name)));
    found.next().filter(|_| found.next().is_none())
}

fn installer_names(version: &str) -> Vec<String> {
    INSTALLER_PREFIXES
        .iter()
        .map(|prefix| format!("{prefix}_{version}_x64-setup.exe"))
        .collect()
}

pub fn parse_latest_release_json(
    current_version: &str,
    body: &[u8],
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

    let installer = single_asset(&release.assets, &installer_names(&latest_clean));
    let signature =
        installer.and_then(|a| single_asset(&release.assets, &[format!("{}.sig", a.name)]));
    let trusted_url = |a: &GitHubAsset| {
        Url::parse(&a.browser_download_url)
            .ok()
            .filter(is_allowed_github_url)
            .map(|u| u.to_string())
    };
    let download_url = installer.and_then(trusted_url);
    let signature_url = signature.and_then(trusted_url);
    let asset_name = installer.map(|a| a.name.clone());
    let oversized = installer.is_some_and(|a| a.size > MAX_INSTALLER_BYTES)
        || signature.is_some_and(|a| a.size > MAX_SIGNATURE_BYTES);

    let (can_self_update, fallback_reason) = if !update_available {
        (false, None)
    } else if download_url.is_none() {
        (false, Some(MISSING_INSTALLER.to_string()))
    } else if signature_url.is_none() {
        (false, Some(MISSING_SIGNATURE.to_string()))
    } else if oversized {
        (false, Some(OVERSIZED.to_string()))
    } else if let Err(reason) = release_signing_key(public_key_hex) {
        (false, Some(reason))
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
        signature_url,
        can_self_update,
        fallback_reason,
    })
}

pub fn check_latest_release(branding: AppBranding) -> Result<UpdateCheckResult, String> {
    ensure_updates_enabled(branding)?;
    let api_url =
        Url::parse(LATEST_RELEASE_API_URL).map_err(|_| "Invalid GitHub API URL.".to_string())?;
    let body = fetch_github_bytes(&api_url, MAX_API_BYTES, true)?;
    parse_latest_release_json(APP_VERSION, &body, UPDATE_PUBLIC_KEY_HEX)
}

/// A verified installer on disk. The open handle blocks writes, renames and deletes, so the
/// file that runs is the file that was verified.
#[derive(Debug)]
pub struct StagedInstaller {
    path: PathBuf,
    _lock: File,
}

pub fn download_and_verify_update(
    branding: AppBranding,
    info: &UpdateCheckResult,
) -> Result<StagedInstaller, String> {
    ensure_updates_enabled(branding)?;
    let dl_str = info
        .download_url
        .as_deref()
        .ok_or_else(|| MISSING_INSTALLER.to_string())?;
    let sig_str = info
        .signature_url
        .as_deref()
        .ok_or_else(|| MISSING_SIGNATURE.to_string())?;

    let dl_url = Url::parse(dl_str).map_err(|_| "Invalid download URL.".to_string())?;
    let sig_url = Url::parse(sig_str).map_err(|_| "Invalid signature URL.".to_string())?;
    if ![&dl_url, &sig_url].into_iter().all(is_allowed_github_url) {
        return Err("Refused update from untrusted host.".to_string());
    }
    let key = release_signing_key(UPDATE_PUBLIC_KEY_HEX)?;

    let signature = fetch_github_bytes(&sig_url, MAX_SIGNATURE_BYTES, false)
        .map_err(|e| format!("Could not download the installer signature: {e}"))?;
    let installer = fetch_github_bytes(&dl_url, MAX_INSTALLER_BYTES, false)?;
    stage_installer(&key, &installer, &signature, &std::env::temp_dir())
}

/// Verifies the installer, then writes it to a new folder inside `temp_dir`.
fn stage_installer(
    key: &VerifyingKey,
    installer: &[u8],
    signature: &[u8],
    temp_dir: &Path,
) -> Result<StagedInstaller, String> {
    verify_installer_signature(key, installer, signature)?;
    if installer.len() < 1024 || !installer.starts_with(b"MZ") {
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = temp_dir.join(format!("{UPDATE_DIR_PREFIX}{}-{nonce}", std::process::id()));
    let path = dir.join("setup.exe");
    // Fails if anything already has this name, so a planted folder or link is never followed.
    fs::create_dir(&dir).map_err(|e| format!("Could not write the update installer: {e}"))?;
    write_and_lock(&path, installer)
        .map(|lock| StagedInstaller {
            path: path.clone(),
            _lock: lock,
        })
        .map_err(|e| {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir(&dir);
            format!("Could not write the update installer: {e}")
        })
}

fn write_and_lock(path: &Path, bytes: &[u8]) -> std::io::Result<File> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);

    // Windows cannot run a file that is open for writing, so reopen it read-only, block
    // changes from now on, and check that nothing changed in between.
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .share_mode(1) // FILE_SHARE_READ only.
            .custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT.
    }
    let mut lock = options.open(path)?;
    let mut written = Vec::with_capacity(bytes.len());
    lock.read_to_end(&mut written)?;
    if written != bytes {
        return Err(std::io::Error::other("the file changed on disk"));
    }
    Ok(lock)
}

/// Starts the silent installer. The caller must exit right after, so that `loa-dock.exe` can be
/// replaced; the installer closes the app itself if it is still running.
pub fn launch_installer(branding: AppBranding, staged: &StagedInstaller) -> Result<(), String> {
    ensure_updates_enabled(branding)?;
    Command::new(&staged.path)
        .args(INSTALLER_ARGS)
        .spawn()
        .map_err(|e| format!("Failed to launch the update installer: {e}"))?;
    Ok(())
}

/// Removes installers left in the temp folder by earlier updates.
pub fn remove_old_installers(branding: AppBranding) {
    if ensure_updates_enabled(branding).is_ok() {
        remove_staged_installers(&std::env::temp_dir());
    }
}

fn remove_staged_installers(temp_dir: &Path) {
    for entry in fs::read_dir(temp_dir).into_iter().flatten().flatten() {
        let is_update_dir = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(UPDATE_DIR_PREFIX));
        // `file_type` does not follow links, and `remove_dir` only removes empty folders.
        if is_update_dir && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_file(entry.path().join("setup.exe"));
            let _ = fs::remove_dir(entry.path());
        }
    }
}

fn ensure_updates_enabled(branding: AppBranding) -> Result<(), String> {
    if branding.updates_enabled {
        Ok(())
    } else {
        Err(format!("Self-update is disabled for {}.", branding.name))
    }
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
                    return Err(OVERSIZED.to_string());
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
        let info = parse_latest_release_json("1.0.0", br#"{"tag_name":"v1.0.0"}"#, "").unwrap();
        assert_eq!(
            download_and_verify_update(ARKESIA_BRANDING, &info).unwrap_err(),
            disabled
        );
        let staged = StagedInstaller {
            path: PathBuf::from("unused"),
            _lock: File::open(std::env::current_exe().unwrap()).unwrap(),
        };
        assert_eq!(
            launch_installer(ARKESIA_BRANDING, &staged).unwrap_err(),
            disabled
        );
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

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "loa-dock-test-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn release_cli() -> Command {
        let mut command = Command::new("node");
        command
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/ed25519-release.mjs"))
            .env_remove("LOA_DOCK_SIGNING_KEY");
        command
    }

    fn node_sign(dir: &TestDir, pem: &str, bytes: &[u8]) -> String {
        let (input, output) = (dir.0.join("in.exe"), dir.0.join("in.exe.sig"));
        fs::write(&input, bytes).unwrap();
        let signed = release_cli()
            .args(["sign", "--in"])
            .arg(&input)
            .arg("--out")
            .arg(&output)
            .env("LOA_DOCK_SIGNING_KEY", pem)
            .output()
            .unwrap();
        assert!(
            signed.status.success(),
            "Node sign failed: {:?}",
            signed.stderr
        );
        fs::read_to_string(output).unwrap()
    }

    #[test]
    fn node_cli_signature_verifies_in_rust_over_exact_installer_bytes() {
        let (hex, wrong_hex, pem) = ephemeral_node_keys();
        let key = release_signing_key(&hex).unwrap();
        let wrong_key = release_signing_key(&wrong_hex).unwrap();
        let dir = TestDir::new("sign");
        // Every byte value, so a text conversion on either side would break the signature.
        let raw: Vec<u8> = b"MZ"
            .iter()
            .copied()
            .chain((0..=255).cycle().take(4096))
            .collect();
        let sig_hex = node_sign(&dir, &pem, &raw);

        let node_verify = |public_key: &str| {
            release_cli()
                .args(["verify", "--in"])
                .arg(dir.0.join("in.exe"))
                .arg("--sig")
                .arg(dir.0.join("in.exe.sig"))
                .args(["--pubkey", public_key])
                .output()
                .unwrap()
        };
        assert!(node_verify(&hex).status.success());
        assert!(!node_verify(&wrong_hex).status.success());

        assert_eq!(sig_hex.len(), 128);
        assert!(sig_hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert!(verify_installer_signature(&key, &raw, sig_hex.as_bytes()).is_ok());
        let padded = format!(" \t{}\r\n", sig_hex.to_ascii_uppercase());
        assert!(verify_installer_signature(&key, &raw, padded.as_bytes()).is_ok());

        assert!(verify_installer_signature(&wrong_key, &raw, sig_hex.as_bytes()).is_err());
        for bad in [&b""[..], &sig_hex.as_bytes()[..127], &[b'g'; 128], &[0xff]] {
            assert!(verify_installer_signature(&key, &raw, bad)
                .unwrap_err()
                .contains("128-digit hex"));
        }
    }

    #[test]
    fn staging_rejects_tampered_installers_before_writing_anything() {
        let (hex, _, pem) = ephemeral_node_keys();
        let key = release_signing_key(&hex).unwrap();
        let dir = TestDir::new("tamper");
        let temp = TestDir::new("tamper-temp");
        let mut raw = vec![7; 4096];
        raw[..2].copy_from_slice(b"MZ");
        let signature = node_sign(&dir, &pem, &raw);

        let mut flipped = raw.clone();
        flipped[4000] ^= 1;
        let mut appended = raw.clone();
        appended.push(0);
        for tampered in [&flipped[..], &appended, &raw[..4095]] {
            assert!(
                stage_installer(&key, tampered, signature.as_bytes(), &temp.0)
                    .unwrap_err()
                    .contains("does not verify")
            );
        }
        // A valid signature is not enough if the file is not an executable.
        let text = vec![b'a'; 4096];
        let text_signature = node_sign(&dir, &pem, &text);
        assert!(
            stage_installer(&key, &text, text_signature.as_bytes(), &temp.0)
                .unwrap_err()
                .contains("not a valid Windows executable")
        );
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);

        let staged = stage_installer(&key, &raw, signature.as_bytes(), &temp.0).unwrap();
        assert_eq!(fs::read(&staged.path).unwrap(), raw);
    }

    #[cfg(windows)]
    #[test]
    fn staged_installer_is_locked_but_runs_and_is_cleaned_up() {
        let (hex, _, pem) = ephemeral_node_keys();
        let key = release_signing_key(&hex).unwrap();
        let dir = TestDir::new("run");
        let temp = TestDir::new("run-temp");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let exe = fs::read(system.join("where.exe")).unwrap();
        let signature = node_sign(&dir, &pem, &exe);
        let staged = stage_installer(&key, &exe, signature.as_bytes(), &temp.0).unwrap();

        assert!(OpenOptions::new().write(true).open(&staged.path).is_err());
        assert!(fs::remove_file(&staged.path).is_err());
        assert!(fs::rename(staged.path.parent().unwrap(), temp.0.join("moved")).is_err());
        assert!(
            write_and_lock(&staged.path, &exe).is_err(),
            "exclusive create"
        );
        assert!(Command::new(&staged.path).arg("/?").output().is_ok());

        // Unrelated folders and unexpected files stay.
        let other = temp.0.join("other");
        let extra = temp.0.join(format!("{UPDATE_DIR_PREFIX}extra"));
        for path in [&other, &extra] {
            fs::create_dir(path).unwrap();
            fs::write(path.join("keep.txt"), "").unwrap();
        }
        let staged_dir = staged.path.parent().unwrap().to_path_buf();
        remove_staged_installers(&temp.0);
        assert!(staged_dir.exists(), "still locked");
        drop(staged);
        remove_staged_installers(&temp.0);
        assert!(!staged_dir.exists());
        assert!(other.join("keep.txt").exists() && extra.join("keep.txt").exists());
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

    fn asset(name: &str) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "size": 128,
            "browser_download_url":
                format!("https://github.com/Heaugs/loa-dock/releases/download/v1.2.0/{name}")
        })
    }

    fn check(assets: Vec<serde_json::Value>, current: &str, key: &str) -> UpdateCheckResult {
        let release = serde_json::json!({
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/Heaugs/loa-dock/releases/tag/v1.2.0",
            "assets": assets
        });
        parse_latest_release_json(current, &serde_json::to_vec(&release).unwrap(), key).unwrap()
    }

    const SETUP: &str = "LOA-Dock_1.2.0_x64-setup.exe";
    const SETUP_SIG: &str = "LOA-Dock_1.2.0_x64-setup.exe.sig";
    const KEY: &str = RELEASE_SIGNING_PUBLIC_KEY_HEX;

    #[test]
    fn release_with_installer_and_signature_can_self_update() {
        let ok = check(vec![asset(SETUP_SIG), asset(SETUP)], "1.1.1", KEY);
        assert!(ok.update_available && ok.can_self_update);
        assert_eq!(ok.latest_version, "1.2.0");
        assert_eq!(ok.asset_name.as_deref(), Some(SETUP));
        assert!(ok.download_url.unwrap().ends_with("_x64-setup.exe"));
        assert!(ok.signature_url.unwrap().ends_with("_x64-setup.exe.sig"));

        let dotted = SETUP.replace("LOA-Dock", "LOA.Dock");
        let ok = check(
            vec![asset(&dotted), asset(&format!("{dotted}.sig"))],
            "1.1.1",
            KEY,
        );
        assert!(ok.can_self_update);

        let current = check(vec![asset(SETUP), asset(SETUP_SIG)], "1.2.0", KEY);
        assert!(!current.update_available && !current.can_self_update);

        let no_key = check(vec![asset(SETUP), asset(SETUP_SIG)], "1.1.1", "");
        assert!(!no_key.can_self_update);
        assert!(no_key
            .fallback_reason
            .unwrap()
            .contains("no release signing public key"));
    }

    #[test]
    fn missing_duplicate_spoofed_or_oversized_assets_block_self_update() {
        let blocked = |assets: Vec<serde_json::Value>, reason: &str| {
            let info = check(assets, "1.1.1", KEY);
            assert!(info.update_available && !info.can_self_update);
            assert_eq!(info.fallback_reason.as_deref(), Some(reason));
            info
        };
        let dotted = SETUP.replace("LOA-Dock", "LOA.Dock");

        // Neither download starts without both files, even if the caller ignores the flag.
        let info = blocked(vec![], MISSING_INSTALLER);
        assert_eq!(
            download_and_verify_update(crate::LOA_DOCK_BRANDING, &info).unwrap_err(),
            MISSING_INSTALLER
        );
        let info = blocked(vec![asset(SETUP)], MISSING_SIGNATURE);
        assert_eq!(
            download_and_verify_update(crate::LOA_DOCK_BRANDING, &info).unwrap_err(),
            MISSING_SIGNATURE
        );
        blocked(vec![asset(SETUP_SIG)], MISSING_INSTALLER);

        for duplicate in [SETUP, &SETUP.to_uppercase(), &dotted] {
            blocked(
                vec![asset(SETUP), asset(SETUP_SIG), asset(duplicate)],
                MISSING_INSTALLER,
            );
        }
        blocked(
            vec![asset(SETUP), asset(SETUP_SIG), asset(SETUP_SIG)],
            MISSING_SIGNATURE,
        );

        for spoofed in [
            "loa-dock.exe",
            "LOA-Dock_1.1.9_x64-setup.exe",
            "LOA-Dock_1.2.0_arm64-setup.exe",
            "evil-LOA-Dock_1.2.0_x64-setup.exe",
            "LOA-Dock_1.2.0_x64-setup.exe.exe",
        ] {
            blocked(
                vec![asset(spoofed), asset(&format!("{spoofed}.sig"))],
                MISSING_INSTALLER,
            );
        }
        for spoofed in [
            "SHA256SUMS.txt.sig",
            "LOA-Dock_1.1.9_x64-setup.exe.sig",
            &format!("{dotted}.sig"),
        ] {
            blocked(vec![asset(SETUP), asset(spoofed)], MISSING_SIGNATURE);
        }

        for url in ["http://github.com/file", "https://example.com/file"] {
            let mut untrusted = asset(SETUP);
            untrusted["browser_download_url"] = url.into();
            blocked(vec![untrusted, asset(SETUP_SIG)], MISSING_INSTALLER);
            let mut untrusted = asset(SETUP_SIG);
            untrusted["browser_download_url"] = url.into();
            blocked(vec![asset(SETUP), untrusted], MISSING_SIGNATURE);
        }

        for (index, limit) in [MAX_INSTALLER_BYTES, MAX_SIGNATURE_BYTES]
            .into_iter()
            .enumerate()
        {
            let mut assets = vec![asset(SETUP), asset(SETUP_SIG)];
            assets[index]["size"] = limit.into();
            assert!(check(assets.clone(), "1.1.1", KEY).can_self_update);
            assets[index]["size"] = (limit + 1).into();
            blocked(assets, OVERSIZED);
        }
    }
}
