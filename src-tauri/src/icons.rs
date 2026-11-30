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

fn save_icon_bytes(
    config_dir: &Path,
    bytes: &[u8],
    format: ImageFormat,
    hint: &str,
) -> Result<String, String> {
    let icons_dir = config_dir.join(CUSTOM_ICONS_DIR);
    fs::create_dir_all(&icons_dir).map_err(|_| "Could not create custom-icons directory.".to_string())?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let slug = sanitize_hint(hint);
    let filename = format!("{slug}-{ts}.{}", format.ext());
    let dest = icons_dir.join(&filename);
    let tmp = icons_dir.join(format!("{filename}.tmp"));

    fs::write(&tmp, bytes).map_err(|_| "Failed to write icon file.".to_string())?;
    if fs::rename(&tmp, &dest).is_err() {
        let _ = fs::remove_file(&dest);
        fs::rename(&tmp, &dest).map_err(|_| {
            let _ = fs::remove_file(&tmp);
            "Failed to finalize icon file.".to_string()
        })?;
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

pub fn delete_custom_icon_if_unreferenced(
    config_dir: &Path,
    icon_ref: &str,
    remaining_apps: &[AppConfigEntry],
) {
    let Some(filename) = icon_ref.strip_prefix("custom-icons/") else {
        return;
    };
    if !is_safe_icon_filename(filename) {
        return;
    }
    if remaining_apps.iter().any(|a| a.icon == icon_ref) {
        return;
    }
    let Ok(icons_dir) = fs::canonicalize(config_dir.join(CUSTOM_ICONS_DIR)) else {
        return;
    };
    let Ok(target) = fs::canonicalize(icons_dir.join(filename)) else {
        return;
    };
    if target.starts_with(&icons_dir) && target.is_file() {
        let _ = fs::remove_file(target);
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn http_get_single(url: &Url, max_bytes: usize) -> Result<(u32, Option<String>, Vec<u8>), String> {
    use std::ffi::c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_LOCATION: u32 = 33;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            pszagentw: *const u16,
            dwaccesstype: u32,
            pszproxyw: *const u16,
            pszproxybypassw: *const u16,
            dwflags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            hinternet: *mut c_void,
            nresolvetimeout: i32,
            nconnecttimeout: i32,
            nsendtimeout: i32,
            nreceivetimeout: i32,
        ) -> i32;
        fn WinHttpConnect(
            hsession: *mut c_void,
            pswzservername: *const u16,
            nserverport: u16,
            dwreserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            hconnect: *mut c_void,
            pwszverb: *const u16,
            pwszobjectname: *const u16,
            pwszversion: *const u16,
            pwszreferrer: *const u16,
            ppwszaccepttypes: *const *const u16,
            dwflags: u32,
        ) -> *mut c_void;
        fn WinHttpSetOption(
            hinternet: *mut c_void,
            dwoption: u32,
            lpbuffer: *const c_void,
            dwbufferlength: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            hrequest: *mut c_void,
            lpszheaders: *const u16,
            dwheaderslength: u32,
            lpoptional: *mut c_void,
            dwoptionallength: u32,
            dwtotallength: u32,
            dwcontext: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(hrequest: *mut c_void, lpreserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            hrequest: *mut c_void,
            dwinfolevel: u32,
            pwszname: *const u16,
            lpbuffer: *mut c_void,
            lpdwbufferlength: *mut u32,
            lpdwindex: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(hrequest: *mut c_void, lpdwnumberofbytesavailable: *mut u32) -> i32;
        fn WinHttpReadData(
            hrequest: *mut c_void,
            lpbuffer: *mut c_void,
            dwnumberofbytestoread: u32,
            lpdwnumberofbytesread: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(hinternet: *mut c_void) -> i32;
    }

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let host = url.host_str().ok_or_else(|| "Missing host.".to_string())?;
    let port = url.port_or_known_default().unwrap_or(443);
    let mut path = url.path().to_string();
    if let Some(q) = url.query() {
        path.push('?');
        path.push_str(q);
    }

    let ua = to_wide_null("Arkesia/0.1");
    let host_w = to_wide_null(host);
    let verb_w = to_wide_null("GET");
    let path_w = to_wide_null(&path);

    unsafe {
        let session = Handle(WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("Could not open HTTP session.".to_string());
        }
        let _ = WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 5000);

        let connect = Handle(WinHttpConnect(session.0, host_w.as_ptr(), port, 0));
        if connect.0.is_null() {
            return Err("Could not connect to website.".to_string());
        }

        let flags = if url.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("Could not create HTTP request.".to_string());
        }

        let no_redirect = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let _ = WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&no_redirect as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );

        if WinHttpSendRequest(
            request.0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            0,
            0,
        ) == 0
        {
            return Err("Failed to send HTTP request.".to_string());
        }

        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err("No HTTP response received.".to_string());
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            request.0,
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
                request.0,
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
            if WinHttpQueryDataAvailable(request.0, &mut avail) == 0 || avail == 0 {
                break;
            }
            let remaining = max_bytes.saturating_sub(body.len());
            if remaining == 0 {
                break;
            }
            let to_read = (avail as usize).min(remaining).min(16_384);
            let mut chunk = vec![0u8; to_read];
            let mut read: u32 = 0;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            ) == 0
                || read == 0
            {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }

        Ok((status_code, location, body))
    }
}

#[cfg(not(windows))]
fn http_get_single(_url: &Url, _max_bytes: usize) -> Result<(u32, Option<String>, Vec<u8>), String> {
    Err("Direct favicon fetch is only implemented on Windows.".to_string())
}

fn http_get_following_safe_redirects(start_url: &Url, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut current = start_url.clone();
    for _ in 0..4 {
        validate_public_url(&current)?;
        let (status, location, body) = http_get_single(&current, max_bytes)?;
        if matches!(status, 200..=299) {
            return Ok(body);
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

pub fn fetch_favicon_for_url(
    config_dir: &Path,
    site_url: &Url,
    hint: &str,
) -> Result<String, String> {
    validate_public_url(site_url)?;

    let mut candidates = Vec::new();
    if let Ok(html_bytes) = http_get_following_safe_redirects(site_url, MAX_HTML_BYTES) {
        let html = String::from_utf8_lossy(&html_bytes);
        candidates.extend(extract_favicon_urls(site_url, &html));
    }

    if let Ok(root_favicon) = site_url.join("/favicon.ico") {
        if !candidates.iter().any(|u| u.as_str() == root_favicon.as_str()) {
            candidates.push(root_favicon);
        }
    }

    for candidate in candidates.into_iter().take(6) {
        let Ok(bytes) = http_get_following_safe_redirects(&candidate, MAX_FETCH_ICON_BYTES) else {
            continue;
        };
        if let Some(format) = detect_image_format(&bytes) {
            return save_icon_bytes(config_dir, &bytes, format, hint);
        }
    }

    Err("No compatible PNG/JPEG/ICO/WebP favicon found on this site.".to_string())
}

pub fn icon_ref_to_preview_url(icon_ref: &str) -> Option<String> {
    if icon_ref.starts_with("icons/") {
        Some(icon_ref.to_string())
    } else if let Some(filename) = icon_ref.strip_prefix("custom-icons/") {
        if is_safe_icon_filename(filename) {
            Some(format!("http://appicon.localhost/{filename}"))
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
}
