use crate::config::AppConfigEntry;
use std::{
    collections::HashSet,
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::Url;

pub const CUSTOM_ICONS_DIR: &str = "custom-icons";
pub const MAX_UPLOAD_ICON_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_FETCH_ICON_BYTES: usize = 512 * 1024;
const MAX_HTML_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Ico,
    Webp,
    Gif,
}

impl ImageFormat {
    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Ico => "ico",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Ico => "image/x-icon",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

pub fn detect_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 4 && bytes[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some(ImageFormat::Ico);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    None
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0b1100_0000) == 64; // 100.64.0.0/10
    let is_benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19); // 198.18.0.0/15
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || is_cgnat
        || is_benchmark)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || is_ula || is_link_local)
}

pub fn validate_public_url(url: &Url) -> Result<(), String> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err("Only http and https URLs are allowed.".to_string());
    }
    let Some(host) = url.host_str() else {
        return Err("URL must include a valid host.".to_string());
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Could not resolve website host.".to_string())?
        .collect();
    if addrs.is_empty() {
        return Err("Host resolved to no addresses.".to_string());
    }
    if !addrs.iter().all(|a| is_public_ip(a.ip())) {
        return Err("Refusing to fetch from a private or local network address.".to_string());
    }
    Ok(())
}

fn extract_attr_value(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let needle = attr_name.as_bytes();
    let mut i = 0;

    while i + needle.len() < bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let boundary_ok =
                i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'<';
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if boundary_ok && j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= tag.len() {
                    return None;
                }
                let quote = bytes[j];
                if quote == b'"' || quote == b'\'' {
                    let start = j + 1;
                    let end = tag[start..].find(quote as char)? + start;
                    return Some(tag[start..end].trim().to_string());
                } else {
                    let start = j;
                    let end = tag[start..]
                        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                        .map(|o| start + o)
                        .unwrap_or(tag.len());
                    return Some(tag[start..end].trim().to_string());
                }
            }
        }
        i += 1;
    }
    None
}

pub fn extract_favicon_urls(base_url: &Url, html: &str) -> Vec<Url> {
    let lower = html.to_ascii_lowercase();
    let mut ranked: Vec<(u8, Url)> = Vec::new();
    let mut seen = HashSet::new();
    let mut pos = 0;

    while let Some(rel_start) = lower[pos..].find("<link") {
        let start = pos + rel_start;
        let Some(rel_end) = lower[start..].find('>') else {
            break;
        };
        let end = start + rel_end + 1;
        let tag = &html[start..end];
        pos = end;

        let Some(rel) = extract_attr_value(tag, "rel") else {
            continue;
        };
        let rel_lower = rel.to_ascii_lowercase();
        let is_icon = rel_lower
            .split_whitespace()
            .any(|tok| tok == "icon" || tok == "apple-touch-icon" || tok == "apple-touch-icon-precomposed");
        if !is_icon {
            continue;
        }

        let mime = extract_attr_value(tag, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if mime.contains("svg") {
            continue;
        }

        let Some(href) = extract_attr_value(tag, "href") else {
            continue;
        };
        if href.is_empty() || href.starts_with("data:") {
            continue;
        }

        let Ok(resolved) = base_url.join(&href) else {
            continue;
        };
        if (resolved.scheme() != "http" && resolved.scheme() != "https")
            || resolved.path().to_ascii_lowercase().ends_with(".svg")
        {
            continue;
        }

        let priority = if rel_lower.contains("apple-touch-icon") {
            0
        } else if mime.contains("png") || resolved.path().to_ascii_lowercase().ends_with(".png") {
            1
        } else if resolved.path().to_ascii_lowercase().ends_with(".webp")
            || resolved.path().to_ascii_lowercase().ends_with(".jpg")
            || resolved.path().to_ascii_lowercase().ends_with(".jpeg")
        {
            2
        } else {
            3
        };

        if seen.insert(resolved.as_str().to_string()) {
            ranked.push((priority, resolved));
        }
    }

    ranked.sort_by_key(|(prio, _)| *prio);
    ranked.into_iter().map(|(_, url)| url).collect()
}

pub fn is_safe_icon_filename(filename: &str) -> bool {
    !filename.is_empty()
        && filename.len() <= 96
        && !filename.contains("..")
        && filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn sanitize_hint(hint: &str) -> String {
    let cleaned: String = hint
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "site".to_string()
    } else {
        trimmed.chars().take(24).collect()
    }
}

pub fn save_icon_bytes(
    config_dir: &Path,
    bytes: &[u8],
    format: ImageFormat,
    hint: &str,
) -> Result<String, String> {
    let icons_dir = config_dir.join(CUSTOM_ICONS_DIR);
    fs::create_dir_all(&icons_dir).map_err(|_| "Could not create custom-icons directory.".to_string())?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let slug = sanitize_hint(hint);
    let filename = format!("{slug}-{ts}.{}", format.ext());
    let dest = icons_dir.join(&filename);
    let mut file =
        fs::File::create_new(&dest).map_err(|_| "Failed to create icon file.".to_string())?;
    if std::io::Write::write_all(&mut file, bytes).is_err() {
        drop(file);
        let _ = fs::remove_file(&dest);
        return Err("Failed to write icon file.".to_string());
    }

    Ok(format!("{CUSTOM_ICONS_DIR}/{filename}"))
}

pub fn save_uploaded_icon(
    config_dir: &Path,
    bytes: &[u8],
    hint: &str,
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Selected image file is empty.".to_string());
    }
    if bytes.len() > MAX_UPLOAD_ICON_BYTES {
        return Err("Image must be 2 MB or smaller.".to_string());
    }
    let format = match detect_image_format(bytes) {
        Some(ImageFormat::Png) => ImageFormat::Png,
        Some(ImageFormat::Jpeg) => ImageFormat::Jpeg,
        _ => return Err("Only PNG and JPEG images are supported.".to_string()),
    };
    save_icon_bytes(config_dir, bytes, format, hint)
}

pub fn read_custom_icon(config_dir: &Path, filename: &str) -> Option<(Vec<u8>, &'static str)> {
    if !is_safe_icon_filename(filename) {
        return None;
    }
    let icons_dir = fs::canonicalize(config_dir.join(CUSTOM_ICONS_DIR)).ok()?;
    let target = fs::canonicalize(icons_dir.join(filename)).ok()?;
    if !target.starts_with(&icons_dir) || !target.is_file() {
        return None;
    }
    let bytes = fs::read(target).ok()?;
    let fmt = detect_image_format(&bytes)?;
    Some((bytes, fmt.mime_type()))
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and other reparse points as well as symlinks.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

pub fn sweep_orphan_icons(config_dir: &Path, apps: &[AppConfigEntry]) {
    // Preserve references from the last successful save if a config write failed.
    let Some(saved) = crate::config::load_saved_config(config_dir) else {
        return;
    };
    let icons_dir = config_dir.join(CUSTOM_ICONS_DIR);
    #[cfg(windows)]
    let Ok(directory) = ({
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(3) // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE.
            .custom_flags(0x0220_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT.
            .open(&icons_dir)
    }) else {
        return;
    };
    #[cfg(windows)]
    let metadata = directory.metadata();
    #[cfg(not(windows))]
    let metadata = fs::symlink_metadata(&icons_dir);
    if !metadata.is_ok_and(|m| m.is_dir() && !is_link(&m)) {
        return;
    }
    let Ok(entries) = fs::read_dir(&icons_dir) else {
        return;
    };
    let referenced: Vec<_> = apps
        .iter()
        .chain(&saved.apps)
        .filter_map(|app| app.icon.strip_prefix("custom-icons/"))
        .collect();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let keep = name.to_str().is_some_and(|name| {
            referenced.iter().any(|reference| {
                if cfg!(windows) {
                    reference.trim_end_matches('.').eq_ignore_ascii_case(name)
                } else {
                    *reference == name
                }
            })
        });
        if !keep && entry.metadata().is_ok_and(|m| m.is_file() && !is_link(&m)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn favicon_user_agent() -> String {
    format!("LOA-Dock/{}", crate::updater::APP_VERSION)
}

#[cfg(windows)]
fn http_get_single(url: &Url, max_bytes: usize) -> Result<(u32, Option<String>, Vec<u8>), String> {
    use crate::platform::winhttp::*;

    let session = Handle::open(&favicon_user_agent(), [4000, 4000, 4000, 5000])?;
    let (_connect, request) = session.get(url)?;
    let raw = request.raw();

    unsafe {
        if WinHttpSendRequest(raw, std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, 0) == 0 {
            return Err("Failed to send HTTP request.".to_string());
        }

        if WinHttpReceiveResponse(raw, std::ptr::null_mut()) == 0 {
            return Err("No HTTP response received.".to_string());
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            raw,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_len,
            std::ptr::null_mut(),
        );

        let mut location = None;
        if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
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
                let units = (loc_bytes as usize) / 2;
                location = Some(String::from_utf16_lossy(&loc_buf[..units]));
            }
            return Ok((status_code, location, Vec::new()));
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(raw, &mut avail) == 0 || avail == 0 {
                break;
            }
            let remaining = max_bytes.saturating_sub(body.len());
            if remaining == 0 {
                break;
            }
            let to_read = (avail as usize).min(remaining).min(16_384);
            let mut chunk = vec![0u8; to_read];
            let mut read: u32 = 0;
            if WinHttpReadData(raw, chunk.as_mut_ptr().cast(), to_read as u32, &mut read) == 0
                || read == 0
            {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }

        Ok((status_code, location, body))
    }
}

#[cfg(target_os = "linux")]
fn http_get_single(url: &Url, max_bytes: usize) -> Result<(u32, Option<String>, Vec<u8>), String> {
    use std::io::Read;

    let mut response = crate::platform::http::Response::get(url, &favicon_user_agent(), &[], 5)
        .map_err(|_| "Failed to send HTTP request.".to_string())?;
    let status = response.status();
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Ok((status, response.location(), Vec::new()));
    }
    let mut body = Vec::new();
    // Like on Windows, a cut connection keeps what arrived; the image check decides.
    let _ = response.by_ref().take(max_bytes as u64).read_to_end(&mut body);
    Ok((status, None, body))
}

type HttpResponse = (u32, Option<String>, Vec<u8>);

fn http_get_following_safe_redirects(
    start_url: &Url,
    max_bytes: usize,
    mut get: impl FnMut(&Url, usize) -> Result<HttpResponse, String>,
) -> Result<(Url, Vec<u8>), String> {
    let mut current = start_url.clone();
    for _ in 0..4 {
        validate_public_url(&current)?;
        let (status, location, body) = get(&current, max_bytes)?;
        if matches!(status, 200..=299) {
            return Ok((current, body));
        }
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = location else {
                return Err("Redirect missing Location header.".to_string());
            };
            current = current
                .join(loc.trim())
                .map_err(|_| "Invalid redirect URL.".to_string())?;
            continue;
        }
        return Err(format!("HTTP status {status}"));
    }
    Err("Too many redirects.".to_string())
}

fn favicon_candidates(site_url: &Url, page: Option<(Url, Vec<u8>)>) -> Vec<Url> {
    let mut candidates = Vec::new();
    if let Some((final_url, html_bytes)) = page {
        let html = String::from_utf8_lossy(&html_bytes);
        candidates.extend(extract_favicon_urls(&final_url, &html));
        if let Ok(root_favicon) = final_url.join("/favicon.ico") {
            if !candidates.contains(&root_favicon) {
                candidates.push(root_favicon);
            }
        }
    }

    if let Ok(root_favicon) = site_url.join("/favicon.ico") {
        if !candidates.contains(&root_favicon) {
            candidates.push(root_favicon);
        }
    }
    candidates
}

pub fn fetch_favicon_for_url(site_url: &Url) -> Result<(Vec<u8>, ImageFormat), String> {
    validate_public_url(site_url)?;

    let page = http_get_following_safe_redirects(site_url, MAX_HTML_BYTES, http_get_single).ok();
    for candidate in favicon_candidates(site_url, page).into_iter().take(6) {
        let Ok((_, bytes)) =
            http_get_following_safe_redirects(&candidate, MAX_FETCH_ICON_BYTES, http_get_single)
        else {
            continue;
        };
        if let Some(format) = detect_image_format(&bytes) {
            return Ok((bytes, format));
        }
    }

    Err("No compatible PNG/JPEG/ICO/WebP favicon found on this site.".to_string())
}

pub fn icon_ref_to_preview_url(icon_ref: &str) -> Option<String> {
    if icon_ref.starts_with("icons/") {
        Some(icon_ref.to_string())
    } else if let Some(filename) = icon_ref.strip_prefix("custom-icons/") {
        if is_safe_icon_filename(filename) {
            // WebView2 maps custom schemes to http://<scheme>.localhost.
            Some(if cfg!(windows) {
                format!("http://appicon.localhost/{filename}")
            } else {
                format!("appicon://localhost/{filename}")
            })
        } else {
            None
        }
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use tauri::Url;

    #[test]
    fn favicon_user_agent_uses_loa_dock_build_version() {
        assert_eq!(
            favicon_user_agent().strip_prefix("LOA-Dock/"),
            Some(env!("APP_BUILD_VERSION"))
        );
    }

    #[test]
    fn image_magic_bytes_detects_raster_formats_and_rejects_svg_or_garbage() {
        assert_eq!(
            detect_image_format(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0]),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            detect_image_format(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            detect_image_format(&[0x00, 0x00, 0x01, 0x00, 0x01, 0x00]),
            Some(ImageFormat::Ico)
        );
        assert_eq!(
            detect_image_format(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some(ImageFormat::Webp)
        );
        assert_eq!(detect_image_format(b"GIF89a\x01\x00"), Some(ImageFormat::Gif));

        // Must reject SVG, HTML, and empty payloads
        assert_eq!(detect_image_format(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>"), None);
        assert_eq!(detect_image_format(b"<!doctype html><html></html>"), None);
        assert_eq!(detect_image_format(&[]), None);
    }

    #[test]
    fn ssrf_guard_blocks_private_loopback_and_link_local_ips() {
        for blocked in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.50",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
        ] {
            let ip: IpAddr = blocked.parse().unwrap();
            assert!(!is_public_ip(ip), "{blocked} must be blocked");
        }

        for allowed in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            let ip: IpAddr = allowed.parse().unwrap();
            assert!(is_public_ip(ip), "{allowed} should be allowed");
        }
    }

    #[test]
    fn favicon_html_extractor_prioritizes_raster_icons_and_resolves_relative_urls() {
        let base = Url::parse("https://example.com/app/home").unwrap();
        let html = r#"
            <html><head>
                <link rel="icon" type="image/svg+xml" href="/logo.svg">
                <link rel="shortcut icon" href="/favicon.ico">
                <link rel="apple-touch-icon" sizes="180x180" href="/assets/apple-icon.png">
                <link rel="icon" type="image/png" href="icons/32.png">
            </head></html>
        "#;

        let urls = extract_favicon_urls(&base, html);
        let strs: Vec<&str> = urls.iter().map(|u| u.as_str()).collect();
        // Raster apple-touch-icon / png should precede .ico, and svg should be excluded
        assert_eq!(strs[0], "https://example.com/assets/apple-icon.png");
        assert!(strs.contains(&"https://example.com/app/icons/32.png"));
        assert!(strs.contains(&"https://example.com/favicon.ico"));
        assert!(!strs.iter().any(|u| u.ends_with(".svg")));
    }

    #[test]
    fn favicon_candidates_resolve_against_the_final_redirect_url() {
        let start = Url::parse("https://1.1.1.1/start").unwrap();
        let page = http_get_following_safe_redirects(&start, MAX_HTML_BYTES, |url, limit| {
            assert_eq!(limit, MAX_HTML_BYTES);
            match url.as_str() {
                "https://1.1.1.1/start" => Ok((
                    302,
                    Some("https://8.8.8.8/locale/de/home".to_string()),
                    Vec::new(),
                )),
                "https://8.8.8.8/locale/de/home" => Ok((
                    200,
                    None,
                    b"<link rel='icon' href='assets/logo.png'>".to_vec(),
                )),
                other => panic!("Unexpected URL {other}"),
            }
        })
        .unwrap();
        let urls = favicon_candidates(&start, Some(page));
        assert_eq!(
            urls[0].as_str(),
            "https://8.8.8.8/locale/de/assets/logo.png"
        );
        assert_eq!(urls[1].as_str(), "https://8.8.8.8/favicon.ico");
        assert_eq!(urls[2].as_str(), "https://1.1.1.1/favicon.ico");
    }

    #[test]
    fn redirect_guard_still_checks_the_destination_before_requesting_it() {
        let start = Url::parse("https://1.1.1.1/start").unwrap();
        let err = http_get_following_safe_redirects(&start, MAX_HTML_BYTES, |url, _| {
            assert_eq!(url, &start);
            Ok((
                302,
                Some("https://127.0.0.1/private".to_string()),
                Vec::new(),
            ))
        })
        .unwrap_err();
        assert!(err.contains("private or local network"));
    }

    #[test]
    fn orphan_sweep_preserves_config_references_and_skips_links_and_directories() {
        use crate::config::{default_config, save_config};
        let dir = std::env::temp_dir().join(format!(
            "arkesia-sweep-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let icons = dir.join(CUSTOM_ICONS_DIR);
        let outside = dir.join("outside");
        fs::create_dir_all(icons.join("nested")).unwrap();
        fs::create_dir(&outside).unwrap();
        for file in [
            icons.join("saved.png"),
            icons.join("current.png"),
            icons.join("orphan.png"),
            icons.join("nested/untouched.png"),
            outside.join("untouched.png"),
        ] {
            fs::write(file, b"test").unwrap();
        }
        directory_link(&icons.join("link"), &outside);
        let mut cfg = default_config();
        cfg.apps[0].icon = if cfg!(windows) {
            "custom-icons/SAVED.png".to_string()
        } else {
            "custom-icons/saved.png".to_string()
        };
        // Without a readable saved config the sweep has no authoritative references.
        sweep_orphan_icons(&dir, &cfg.apps);
        assert!(icons.join("orphan.png").is_file());
        save_config(&dir, &cfg).unwrap();
        cfg.apps[0].icon = "custom-icons/current.png".to_string();

        sweep_orphan_icons(&dir, &cfg.apps);
        assert!(!icons.join("orphan.png").exists());
        assert!(icons.join("saved.png").is_file());
        assert!(icons.join("current.png").is_file());
        assert!(icons.join("nested/untouched.png").is_file());
        assert!(icons.join("link").exists());
        assert!(outside.join("untouched.png").is_file());

        fs::rename(&icons, dir.join("old-icons")).unwrap();
        directory_link(&icons, &outside);
        sweep_orphan_icons(&dir, &cfg.apps);
        assert!(outside.join("untouched.png").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    fn directory_link(link: &Path, target: &Path) {
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn uploaded_icon_validates_png_jpeg_and_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!(
            "arkesia-icon-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let fake_png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        let icon_ref = save_uploaded_icon(&dir, &fake_png, "my-site").expect("valid png");
        assert!(icon_ref.starts_with("custom-icons/"));
        assert!(icon_ref.ends_with(".png"));

        let filename = icon_ref.strip_prefix("custom-icons/").unwrap();
        let (bytes, mime) = read_custom_icon(&dir, filename).expect("should read saved icon");
        assert_eq!(bytes, fake_png);
        assert_eq!(mime, "image/png");

        // Reject SVG upload and oversized payload
        assert!(save_uploaded_icon(&dir, b"<svg></svg>", "bad").is_err());
        let too_big = vec![0xFFu8; MAX_UPLOAD_ICON_BYTES + 1];
        assert!(save_uploaded_icon(&dir, &too_big, "huge").is_err());

        // Reject path traversal on read
        assert!(read_custom_icon(&dir, "../config.json").is_none());
        assert!(read_custom_icon(&dir, "..\\config.json").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn qa_upload_enforces_exact_2mib_boundary_and_rejects_ico_and_empty() {
        let dir = std::env::temp_dir().join(format!(
            "arkesia-qa-upload-boundary-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        // Empty payload rejected
        assert!(save_uploaded_icon(&dir, b"", "empty").is_err());

        // ICO magic bytes allowed for favicon fetch, but must be rejected for custom upload
        let fake_ico = [0x00, 0x00, 0x01, 0x00, 1, 2, 3, 4];
        assert!(detect_image_format(&fake_ico) == Some(ImageFormat::Ico));
        assert!(save_uploaded_icon(&dir, &fake_ico, "ico").is_err());

        // Exact 2 MiB PNG succeeds
        let mut exact_png = vec![0u8; MAX_UPLOAD_ICON_BYTES];
        exact_png[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let saved = save_uploaded_icon(&dir, &exact_png, "../../evil\\name")
            .expect("exact 2 MiB PNG should succeed");
        assert!(saved.starts_with("custom-icons/evil-name-"));
        assert!(saved.ends_with(".png"));

        // 2 MiB + 1 byte PNG rejected before writing
        let mut over_png = vec![0u8; MAX_UPLOAD_ICON_BYTES + 1];
        over_png[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(save_uploaded_icon(&dir, &over_png, "over").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn qa_orphan_sweep_ignores_traversal_config_paths_and_deletes_only_unreferenced_children() {
        use crate::config::{default_config, save_config};
        let dir = std::env::temp_dir().join(format!(
            "arkesia-qa-sweep-traversal-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let icons = dir.join(CUSTOM_ICONS_DIR);
        fs::create_dir_all(&icons).unwrap();
        let outside_file = dir.join("secret.txt");
        fs::write(&outside_file, b"keep-me").unwrap();
        fs::write(icons.join("orphan.png"), b"orphan").unwrap();

        let mut cfg = default_config();
        cfg.apps[0].icon = "custom-icons/../secret.txt".to_string();
        save_config(&dir, &cfg).unwrap();

        sweep_orphan_icons(&dir, &cfg.apps);
        assert!(outside_file.is_file(), "outside file must never be deleted");
        assert!(!icons.join("orphan.png").exists(), "orphan inside custom-icons must be swept");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn qa_redirect_loop_terminates_at_hop_limit() {
        let start = Url::parse("https://1.1.1.1/loop").unwrap();
        let mut hops = 0usize;
        let err = http_get_following_safe_redirects(&start, MAX_HTML_BYTES, |_, _| {
            hops += 1;
            Ok((302, Some("https://1.1.1.1/loop".to_string()), Vec::new()))
        })
        .unwrap_err();
        assert_eq!(err, "Too many redirects.");
        assert_eq!(hops, 4);
    }
}
