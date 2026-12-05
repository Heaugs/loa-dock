use std::{
    backtrace::Backtrace,
    collections::VecDeque,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

pub const LOGS_DIR_NAME: &str = "logs";
const SESSION_LOG_FILE: &str = "session.log";
const PREV_SESSION_LOG_FILE: &str = "session-prev.log";
const RUNNING_MARKER_FILE: &str = ".running";
const MAX_SESSION_LOG_BYTES: u64 = 512 * 1024;
const MAX_CRASH_REPORTS: usize = 10;
const MAX_BREADCRUMBS: usize = 80;

struct LoggerState {
    breadcrumbs: VecDeque<String>,
}

struct Logger {
    logs_dir: PathBuf,
    app_name: String,
    app_version: String,
    state: Mutex<LoggerState>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn logs_dir_for(config_dir: &Path) -> PathBuf {
    config_dir.join(LOGS_DIR_NAME)
}

pub fn init_logging(config_dir: &Path, app_name: &str, app_version: &str) -> PathBuf {
    let logs_dir = logs_dir_for(config_dir);
    let _ = fs::create_dir_all(&logs_dir);

    rotate_session_log_if_needed(&logs_dir, MAX_SESSION_LOG_BYTES);

    let previous_unclean = check_and_write_running_marker(&logs_dir, app_name, app_version);

    let _ = LOGGER.set(Logger {
        logs_dir: logs_dir.clone(),
        app_name: app_name.to_string(),
        app_version: app_version.to_string(),
        state: Mutex::new(LoggerState {
            breadcrumbs: VecDeque::with_capacity(MAX_BREADCRUMBS),
        }),
    });

    log_info(format!(
        "=== SESSION START: {} v{} (pid={}, os={}/{}, {}) ===",
        app_name,
        app_version,
        std::process::id(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        process_memory_summary()
    ));

    if let Some(prev) = previous_unclean {
        log_warn(format!(
            "Previous session did not exit cleanly (possible crash, OOM, or force-close): {}",
            prev.trim()
        ));
    }

    install_panic_hook();
    install_unhandled_exception_filter();

    logs_dir
}

pub fn log_info(message: impl AsRef<str>) {
    log_line("INFO", message.as_ref());
}

pub fn log_warn(message: impl AsRef<str>) {
    log_line("WARN", message.as_ref());
}

pub fn log_error(message: impl AsRef<str>) {
    log_line("ERROR", message.as_ref());
}

fn log_line(level: &str, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let ts = format_utc_timestamp(SystemTime::now());
    let sanitized = message.replace(['\r', '\n'], " ");
    let line = format!("[{ts}] [{level}] {sanitized}");

    if let Ok(mut st) = logger.state.lock() {
        if st.breadcrumbs.len() >= MAX_BREADCRUMBS {
            st.breadcrumbs.pop_front();
        }
        st.breadcrumbs.push_back(line.clone());
    }

    append_line(&logger.logs_dir.join(SESSION_LOG_FILE), &line);
}

pub fn mark_clean_shutdown() {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    log_info(format!(
        "=== CLEAN SHUTDOWN ({}) ===",
        process_memory_summary()
    ));
    let _ = fs::remove_file(logger.logs_dir.join(RUNNING_MARKER_FILE));
}

pub fn record_crash_report(kind: &str, summary: &str, detail: &str) -> Option<PathBuf> {
    let logger = LOGGER.get()?;
    let breadcrumbs: Vec<String> = match logger.state.try_lock() {
        Ok(st) => st.breadcrumbs.iter().cloned().collect(),
        Err(_) => vec!["<breadcrumbs unavailable: logger mutex was locked>".to_string()],
    };

    let report_path = write_crash_report_to_dir(
        &logger.logs_dir,
        &logger.app_name,
        &logger.app_version,
        kind,
        summary,
        detail,
        &breadcrumbs,
    );

    let ts = format_utc_timestamp(SystemTime::now());
    let file_note = report_path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("unknown");
    let line = format!(
        "[{ts}] [CRASH] [{kind}] {} (report: {file_note})",
        summary.replace(['\r', '\n'], " ")
    );
    append_line(&logger.logs_dir.join(SESSION_LOG_FILE), &line);

    report_path
}

fn write_crash_report_to_dir(
    logs_dir: &Path,
    app_name: &str,
    app_version: &str,
    kind: &str,
    summary: &str,
    detail: &str,
    breadcrumbs: &[String],
) -> Option<PathBuf> {
    let _ = fs::create_dir_all(logs_dir);
    let now = SystemTime::now();
    let stamp = format_utc_filename_stamp(now);
    let pid = std::process::id();
    let path = logs_dir.join(format!("crash-{stamp}-pid{pid}.log"));

    let mut content = String::with_capacity(2048);
    content.push_str(&format!("App: {app_name} v{app_version}\n"));
    content.push_str(&format!("Timestamp: {}\n", format_utc_timestamp(now)));
    content.push_str(&format!(
        "Platform: {}/{} (pid={})\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        pid
    ));
    content.push_str(&format!("Memory: {}\n", process_memory_summary()));
    content.push_str(&format!("Crash Kind: {kind}\n"));
    content.push_str(&format!("Summary: {summary}\n"));
    if !detail.trim().is_empty() {
        content.push_str("\n--- Details ---\n");
        content.push_str(detail);
        if !detail.ends_with('\n') {
            content.push('\n');
        }
    }
    content.push_str("\n--- Recent Breadcrumbs ---\n");
    if breadcrumbs.is_empty() {
        content.push_str("(none)\n");
    } else {
        for line in breadcrumbs {
            content.push_str(line);
            content.push('\n');
        }
    }

    fs::write(&path, content).ok()?;
    prune_old_crash_reports(logs_dir, MAX_CRASH_REPORTS);
    Some(path)
}

fn rotate_session_log_if_needed(logs_dir: &Path, max_bytes: u64) {
    let current = logs_dir.join(SESSION_LOG_FILE);
    let Ok(meta) = fs::metadata(&current) else {
        return;
    };
    if meta.len() < max_bytes {
        return;
    }
    let prev = logs_dir.join(PREV_SESSION_LOG_FILE);
    let _ = fs::remove_file(&prev);
    let _ = fs::rename(&current, &prev);
}

fn check_and_write_running_marker(
    logs_dir: &Path,
    app_name: &str,
    app_version: &str,
) -> Option<String> {
    let marker = logs_dir.join(RUNNING_MARKER_FILE);
    let previous = fs::read_to_string(&marker).ok().filter(|s| !s.trim().is_empty());
    let now = format_utc_timestamp(SystemTime::now());
    let content = format!(
        "{app_name} v{app_version} pid={} started={now}\n",
        std::process::id()
    );
    let _ = fs::write(&marker, content);
    previous
}

fn prune_old_crash_reports(logs_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    let mut crash_files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("crash-") && n.ends_with(".log"))
                .unwrap_or(false)
        })
        .collect();

    if crash_files.len() <= keep {
        return;
    }

    crash_files.sort();
    let to_remove = crash_files.len().saturating_sub(keep);
    for old in crash_files.into_iter().take(to_remove) {
        let _ = fs::remove_file(old);
    }
}

fn append_line(path: &Path, line: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread_name = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };

        let backtrace = Backtrace::force_capture();
        let summary = format!("Thread '{thread_name}' panicked at {location}: {payload}");
        let detail = format!("Backtrace:\n{backtrace}");
        let _ = record_crash_report("RUST_PANIC", &summary, &detail);

        prev_hook(info);
    }));
}

#[cfg(windows)]
fn install_unhandled_exception_filter() {
    #[repr(C)]
    struct ExceptionRecord {
        exception_code: u32,
        exception_flags: u32,
        exception_record: *const ExceptionRecord,
        exception_address: *const std::ffi::c_void,
        number_parameters: u32,
        exception_information: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *const ExceptionRecord,
        context_record: *const std::ffi::c_void,
    }

    type UnhandledExceptionFilterFn =
        unsafe extern "system" fn(*const ExceptionPointers) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(
            lp_top_level_exception_filter: Option<UnhandledExceptionFilterFn>,
        ) -> Option<UnhandledExceptionFilterFn>;
    }

    unsafe extern "system" fn seh_handler(pointers: *const ExceptionPointers) -> i32 {
        const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

        let (code, addr) = if !pointers.is_null() && !(*pointers).exception_record.is_null() {
            let rec = &*(*pointers).exception_record;
            (rec.exception_code, rec.exception_address as usize)
        } else {
            (0, 0)
        };

        let code_name = describe_win32_exception(code);
        let summary = format!("Unhandled Windows exception {code_name} (0x{code:08X}) at 0x{addr:016X}");
        let detail = format!("ExceptionCode=0x{code:08X} ({code_name})\nExceptionAddress=0x{addr:016X}");
        let _ = record_crash_report("WIN32_EXCEPTION", &summary, &detail);

        EXCEPTION_CONTINUE_SEARCH
    }

    unsafe {
        let _ = SetUnhandledExceptionFilter(Some(seh_handler));
    }
}

#[cfg(not(windows))]
fn install_unhandled_exception_filter() {}

#[cfg(windows)]
fn describe_win32_exception(code: u32) -> &'static str {
    match code {
        0xC0000005 => "ACCESS_VIOLATION",
        0xC000001D => "ILLEGAL_INSTRUCTION",
        0xC000008C => "ARRAY_BOUNDS_EXCEEDED",
        0xC0000094 => "INT_DIVIDE_BY_ZERO",
        0xC00000FD => "STACK_OVERFLOW",
        0xC0000374 => "HEAP_CORRUPTION",
        0xC0000409 => "STACK_BUFFER_OVERRUN",
        0xE06D7363 => "CPP_EXCEPTION",
        _ => "UNKNOWN_EXCEPTION",
    }
}

#[cfg(windows)]
fn process_memory_mb() -> Option<(f64, f64)> {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            ppsmem_counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }

    let mut counters = ProcessMemoryCountersEx {
        cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
        ..Default::default()
    };
    let ok =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) != 0 };
    const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
    ok.then_some((
        counters.working_set_size as f64 / BYTES_PER_MB,
        counters.private_usage as f64 / BYTES_PER_MB,
    ))
}

#[cfg(not(windows))]
fn process_memory_mb() -> Option<(f64, f64)> {
    None
}

pub fn process_working_set_mb() -> Option<u64> {
    process_memory_mb().map(|(working_set, _)| working_set.round() as u64)
}

#[cfg(windows)]
pub fn process_memory_summary() -> String {
    match process_memory_mb() {
        Some((ws_mb, priv_mb)) => format!("working_set={ws_mb:.1}MB, private={priv_mb:.1}MB"),
        None => "memory=unavailable".to_string(),
    }
}

#[cfg(not(windows))]
pub fn process_memory_summary() -> String {
    "memory=n/a".to_string()
}

fn utc_parts(time: SystemTime) -> (i64, u32, u32, u32, u32, u32, u32) {
    let dur = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();

    let days = (total_secs / 86_400) as i64;
    let secs_of_day = (total_secs % 86_400) as u32;
    let hour = secs_of_day / 3600;
    let min = (secs_of_day % 3600) / 60;
    let sec = secs_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar, UTC).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };

    (year, month, day, hour, min, sec, millis)
}

pub fn format_utc_timestamp(time: SystemTime) -> String {
    let (y, mo, d, h, mi, s, ms) = utc_parts(time);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}Z")
}

fn format_utc_filename_stamp(time: SystemTime) -> String {
    let (y, mo, d, h, mi, s, ms) = utc_parts(time);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{ms:03}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "loa_dock_log_test_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn format_utc_timestamp_formats_known_epochs() {
        assert_eq!(
            format_utc_timestamp(UNIX_EPOCH),
            "1970-01-01 00:00:00.000Z"
        );
        // 2026-11-29 12:34:56.789Z = 1795955696.789s
        let t = UNIX_EPOCH + Duration::from_millis(1_795_955_696_789);
        assert_eq!(format_utc_timestamp(t), "2026-11-29 12:34:56.789Z");
    }

    #[test]
    fn unclean_shutdown_marker_detects_previous_crash_and_clears_on_clean_exit() {
        let dir = temp_test_dir("marker");
        assert!(check_and_write_running_marker(&dir, "LOA Dock", "1.0.0").is_none());
        let prev = check_and_write_running_marker(&dir, "LOA Dock", "1.0.1");
        assert!(prev.is_some());
        assert!(prev.unwrap().contains("LOA Dock v1.0.0"));

        let _ = fs::remove_file(dir.join(RUNNING_MARKER_FILE));
        assert!(check_and_write_running_marker(&dir, "LOA Dock", "1.0.1").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_report_writes_breadcrumbs_and_prunes_old_files() {
        let dir = temp_test_dir("crash_prune");
        for i in 0..12 {
            let fake = dir.join(format!("crash-20260101-0000{i:02}-000-pid1.log"));
            fs::write(&fake, "old").unwrap();
        }
        let crumbs = vec!["[t] [INFO] Switched to neria".to_string()];
        let report = write_crash_report_to_dir(
            &dir,
            "LOA Dock",
            "1.0.1",
            "WEBVIEW2_PROCESS_FAILED",
            "Renderer exited",
            "ExitCode=1",
            &crumbs,
        )
        .expect("report should be created");

        let body = fs::read_to_string(&report).unwrap();
        assert!(body.contains("LOA Dock v1.0.1"));
        assert!(body.contains("WEBVIEW2_PROCESS_FAILED"));
        assert!(body.contains("Switched to neria"));

        let remaining: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .map(|n| n.starts_with("crash-") && n.ends_with(".log"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(remaining.len(), MAX_CRASH_REPORTS);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_log_rotates_when_exceeding_max_bytes() {
        let dir = temp_test_dir("rotate");
        let cur = dir.join(SESSION_LOG_FILE);
        fs::write(&cur, vec![b'x'; 128]).unwrap();

        rotate_session_log_if_needed(&dir, 64);
        assert!(!cur.exists());
        assert!(dir.join(PREV_SESSION_LOG_FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
