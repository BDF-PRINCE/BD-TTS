//! Small platform helpers. Windows-specific code is behind `cfg(windows)` so
//! the crate still builds (and tests run) on other systems.

/// Maximum number of worker threads the engine defaults to.
pub fn default_threads() -> usize {
    let cores = physical_cores().unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
    });
    cores.saturating_sub(1).max(1)
}

/// A CPU-utilisation sample taken from the operating system's own counters.
///
/// The first sample is captured when the job starts; [`CpuUsage::percent`]
/// compares it with a second reading, so the number is the average load over
/// the export rather than a single instantaneous spike.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuUsage {
    start: Option<(u64, u64)>,
}

impl CpuUsage {
    pub fn start() -> Self {
        Self {
            start: system_times(),
        }
    }

    pub fn percent(&self) -> Option<f64> {
        let start = self.start?;
        cpu_percent(start, system_times()?)
    }
}

/// A reusable CPU sampler for live charts. Each call compares the operating
/// system's counters with the previous call, so samples reflect the interval
/// between frames rather than the whole export.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuMeter {
    last: Option<(u64, u64)>,
}

impl CpuMeter {
    pub fn new() -> Self {
        Self { last: system_times() }
    }

    pub fn sample(&mut self) -> Option<f64> {
        let now = system_times()?;
        let previous = self.last.replace(now)?;
        cpu_percent(previous, now)
    }
}

/// The process working set in MiB, the memory this app is actively using.
#[cfg(windows)]
pub fn memory_mb() -> Option<f64> {
    use std::ffi::c_void;
    #[repr(C)]
    struct ProcessMemoryCounters {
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
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            size: u32,
        ) -> i32;
    }
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
    }
    let mut counters = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        page_fault_count: 0,
        peak_working_set_size: 0,
        working_set_size: 0,
        quota_peak_paged_pool_usage: 0,
        quota_paged_pool_usage: 0,
        quota_peak_non_paged_pool_usage: 0,
        quota_non_paged_pool_usage: 0,
        pagefile_usage: 0,
        peak_pagefile_usage: 0,
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            counters.cb,
        )
    };
    if ok == 0 {
        None
    } else {
        Some(counters.working_set_size as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(not(windows))]
pub fn memory_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest.trim().trim_end_matches(" kB").trim().parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

/// `(idle, total)` counter deltas to a busy percentage.
pub fn cpu_percent(start: (u64, u64), end: (u64, u64)) -> Option<f64> {
    let idle = end.0.saturating_sub(start.0) as f64;
    let total = end.1.saturating_sub(start.1) as f64;
    if total <= 0.0 {
        return None;
    }
    Some(((total - idle).max(0.0) / total * 100.0).clamp(0.0, 100.0))
}

#[cfg(windows)]
fn system_times() -> Option<(u64, u64)> {
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    fn ticks(time: FileTime) -> u64 {
        ((time.high as u64) << 32) | u64::from(time.low)
    }
    extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }

    let mut idle = FileTime { low: 0, high: 0 };
    let mut kernel = FileTime { low: 0, high: 0 };
    let mut user = FileTime { low: 0, high: 0 };
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

#[cfg(not(windows))]
fn system_times() -> Option<(u64, u64)> {
    None
}

#[cfg(windows)]
pub fn physical_cores() -> Option<usize> {
    use std::ffi::c_void;
    #[repr(C)]
    struct LogicalProcessorInformationEx {
        relationship: u32,
        size: u32,
    }
    const RELATION_PROCESSOR_CORE: u32 = 0;
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    extern "system" {
        fn GetLogicalProcessorInformationEx(
            relationship: u32,
            buffer: *mut c_void,
            returned_length: *mut u32,
        ) -> i32;
    }

    let mut len: u32 = 0;
    // First call sizes the buffer; the expected failure leaves the size set.
    let ok = unsafe { GetLogicalProcessorInformationEx(RELATION_PROCESSOR_CORE, std::ptr::null_mut(), &mut len) };
    let err = std::io::Error::last_os_error();
    if (ok != 0 || len == 0 || err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) && err.raw_os_error() != Some(122))
        && ok == 0 && len == 0 {
            return None;
        }

    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RELATION_PROCESSOR_CORE,
            buf.as_mut_ptr() as *mut c_void,
            &mut len,
        )
    };
    if ok == 0 {
        return None;
    }

    let mut cores = 0usize;
    let mut offset = 0usize;
    while offset + 8 <= len as usize {
        let entry = unsafe { &*(buf.as_ptr().add(offset) as *const LogicalProcessorInformationEx) };
        if entry.size < 8 {
            break;
        }
        if entry.relationship == RELATION_PROCESSOR_CORE {
            cores += 1;
        }
        offset += entry.size as usize;
    }
    if cores == 0 {
        None
    } else {
        Some(cores)
    }
}

#[cfg(not(windows))]
pub fn physical_cores() -> Option<usize> {
    None
}

/// Difference between local time and UTC, in seconds east of UTC.
#[cfg(windows)]
pub fn utc_offset_seconds() -> Option<i32> {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    extern "system" {
        fn GetLocalTime(time: *mut SystemTime);
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }

    let mut info = TimeZoneInformation {
        bias: 0,
        standard_name: [0; 32],
        standard_date: [0; 8],
        standard_bias: 0,
        daylight_name: [0; 32],
        daylight_date: [0; 8],
        daylight_bias: 0,
    };
    // TIME_ZONE_ID_INVALID = 0xFFFFFFFF
    let state = unsafe { GetTimeZoneInformation(&mut info) };
    if state == 0xFFFF_FFFF {
        return None;
    }
    let mut local = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut local) };
    // Bias is in minutes, positive west of UTC.
    let daylight = if state == 2 { info.daylight_bias } else { 0 };
    Some(-(info.bias + daylight) * 60)
}

#[cfg(not(windows))]
pub fn utc_offset_seconds() -> Option<i32> {
    None
}

/// Opens the OS file browser with `path` selected (Windows) or its folder.
pub fn show_in_folder(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,{}", path.display()))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let dir = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::path::PathBuf::from("."))
        };
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener).arg(dir).spawn()?;
        Ok(())
    }
}

/// Opens a folder in the OS file browser.
pub fn open_folder(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("explorer")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener).arg(path).spawn()?;
        Ok(())
    }
}

/// Opens an http(s) URL in the user's default browser.
pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener).arg(url).spawn()?;
        Ok(())
    }
}

/// Switches the native title bar between dark and light so it matches the
/// palette. Returns false when our window cannot be found or the system
/// ignores the attribute.
#[cfg(windows)]
pub fn set_dark_title_bar(dark: bool) -> bool {
    use std::ffi::c_void;

    // DWMWA_USE_IMMERSIVE_DARK_MODE. Builds before Windows 10 20H2 used 19.
    const USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const USE_IMMERSIVE_DARK_MODE_PRE_20H2: u32 = 19;

    #[repr(C)]
    struct Search {
        process: u32,
        found: *mut c_void,
    }

    /// `EnumWindowsProc`: stops at the first visible, titled window that
    /// belongs to this process, which is the one eframe created.
    unsafe extern "system" fn find_own_window(window: *mut c_void, lparam: isize) -> i32 {
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut process = 0u32;
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        if process == search.process
            && unsafe { IsWindowVisible(window) } != 0
            && unsafe { GetWindowTextLengthW(window) } > 0
        {
            search.found = window;
            return 0;
        }
        1
    }

    extern "system" {
        fn EnumWindows(
            callback: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
        fn IsWindowVisible(window: *mut c_void) -> i32;
        fn GetWindowTextLengthW(window: *mut c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            window: *mut c_void,
            attribute: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }

    let mut search = Search {
        process: unsafe { GetCurrentProcessId() },
        found: std::ptr::null_mut(),
    };
    unsafe { EnumWindows(find_own_window, &mut search as *mut Search as isize) };
    if search.found.is_null() {
        return false;
    }

    let value: i32 = i32::from(dark);
    let size = std::mem::size_of::<i32>() as u32;
    let mut result = unsafe {
        DwmSetWindowAttribute(
            search.found,
            USE_IMMERSIVE_DARK_MODE,
            &value as *const i32 as *const c_void,
            size,
        )
    };
    if result != 0 {
        result = unsafe {
            DwmSetWindowAttribute(
                search.found,
                USE_IMMERSIVE_DARK_MODE_PRE_20H2,
                &value as *const i32 as *const c_void,
                size,
            )
        };
    }
    result == 0
}

#[cfg(not(windows))]
pub fn set_dark_title_bar(_dark: bool) -> bool {
    false
}

#[cfg(test)]
mod cpu_tests {
    use super::cpu_percent;

    #[test]
    fn cpu_percent_uses_the_busy_share_of_the_delta() {
        // 1000 ticks elapsed, of which 200 were idle: 80 % busy.
        assert_eq!(cpu_percent((100, 1_000), (300, 2_000)), Some(80.0));
        assert_eq!(cpu_percent((0, 0), (0, 0)), None);
        // A counter that appears to go backwards cannot produce a negative or
        // nonsensical percentage.
        assert_eq!(cpu_percent((500, 9_000), (100, 8_000)), None);
        assert_eq!(cpu_percent((0, 100), (0, 100)), None);
    }
}
