//! Cross-platform native multi-monitor enumeration, desktop layout capture, and window placement.
//!
//! All minimal OS FFI stays strictly isolated inside `ncx-sandbox` (`#![deny(unsafe_op_in_unsafe_fn)]`)
//! so `ncx-core` and `ncx-gui` retain `#![forbid(unsafe_code)]`.

use std::collections::HashSet;
use std::time::Duration;

/// Physical display metadata with taskbar/dock-safe work area coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Deterministic left-to-right 0-based index (0, 1, 2, ...).
    pub index: usize,
    /// Human-readable display label (e.g. `"Monitor 1 (Primary) · 2560×1440"`).
    pub name: String,
    pub is_primary: bool,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: i32,
    pub work_h: i32,
    pub total_w: i32,
    pub total_h: i32,
}

/// Target desktop placement zone on a selected monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowSnapZone {
    #[default]
    KeepDefault,
    Maximized,
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
    ExactRect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
}

/// Snapshot of a currently open visible desktop application window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedWindow {
    pub title: String,
    pub process_name: String,
    pub exe_path: Option<String>,
    pub monitor_index: usize,
    pub zone: WindowSnapZone,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub maximized: bool,
}

/// Opaque snapshot of visible window handles taken immediately before launching an app or URL
/// so single-instance apps (Chrome, Edge, Brave, VS Code) that spawn windows under an existing
/// parent PID can still be reliably identified and snapped onto the target monitor.
#[derive(Debug, Clone, Default)]
pub struct VisibleWindowSnapshot {
    pub handles: HashSet<usize>,
}

/// Computes the exact `(x, y, width, height)` work-area pixel rectangle for `zone` on `monitor`.
/// Returns `None` for `WindowSnapZone::KeepDefault`.
pub fn compute_zone_rect(
    monitor: &MonitorInfo,
    zone: WindowSnapZone,
) -> Option<(i32, i32, i32, i32)> {
    let x = monitor.work_x;
    let y = monitor.work_y;
    let w = monitor.work_w.max(320);
    let h = monitor.work_h.max(240);
    let half_w = (w / 2).max(200);
    let half_h = (h / 2).max(200);

    match zone {
        WindowSnapZone::KeepDefault => None,
        WindowSnapZone::Maximized => Some((x, y, w, h)),
        WindowSnapZone::LeftHalf => Some((x, y, half_w, h)),
        WindowSnapZone::RightHalf => Some((x + half_w, y, w - half_w, h)),
        WindowSnapZone::TopHalf => Some((x, y, w, half_h)),
        WindowSnapZone::BottomHalf => Some((x, y + half_h, w, h - half_h)),
        WindowSnapZone::TopLeft => Some((x, y, half_w, half_h)),
        WindowSnapZone::TopRight => Some((x + half_w, y, w - half_w, half_h)),
        WindowSnapZone::BottomLeft => Some((x, y + half_h, half_w, h - half_h)),
        WindowSnapZone::BottomRight => Some((x + half_w, y + half_h, w - half_w, h - half_h)),
        WindowSnapZone::Center => {
            let cw = ((w as f32) * 0.72).round() as i32;
            let ch = ((h as f32) * 0.78).round() as i32;
            Some((x + (w - cw) / 2, y + (h - ch) / 2, cw, ch))
        }
        WindowSnapZone::ExactRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        } => Some((rx, ry, rw.max(200), rh.max(160))),
    }
}

/// Resolves which monitor owns a window centered at `(cx, cy)`.
pub fn find_monitor_for_point(monitors: &[MonitorInfo], cx: i32, cy: i32) -> usize {
    for m in monitors {
        if cx >= m.work_x && cx < m.work_x + m.work_w && cy >= m.work_y && cy < m.work_y + m.work_h
        {
            return m.index;
        }
    }
    monitors
        .iter()
        .min_by_key(|m| {
            let mx = m.work_x + m.work_w / 2;
            let my = m.work_y + m.work_h / 2;
            let dx = i64::from(cx - mx);
            let dy = i64::from(cy - my);
            dx * dx + dy * dy
        })
        .map(|m| m.index)
        .unwrap_or(0)
}

/// Enumerates all connected host monitors sorted cleanly left-to-right (top-to-bottom tiebreak).
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    #[cfg(target_os = "windows")]
    {
        windows_mon::enumerate_monitors()
    }
    #[cfg(target_os = "macos")]
    {
        macos_mon::enumerate_monitors()
    }
    #[cfg(target_os = "linux")]
    {
        linux_mon::enumerate_monitors()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        vec![fallback_primary_monitor()]
    }
}

/// Captures visible top-level desktop application windows across all monitors for one-click
/// "Capture Current Desktop Layout" routine authoring.
pub fn capture_visible_windows() -> Vec<CapturedWindow> {
    #[cfg(target_os = "windows")]
    {
        windows_mon::capture_visible_windows()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Takes a lightweight snapshot of currently visible top-level window handles before launching an app/URL.
pub fn snapshot_visible_windows() -> VisibleWindowSnapshot {
    #[cfg(target_os = "windows")]
    {
        windows_mon::snapshot_visible_windows()
    }
    #[cfg(not(target_os = "windows"))]
    {
        VisibleWindowSnapshot::default()
    }
}

/// Waits up to `timeout` for a newly launched window (matching `spawned_pid` or newly created
/// relative to `before`) and moves/snaps it onto `monitor_index` in `zone`.
///
/// Returns `true` if a window was located and positioned cleanly.
pub fn position_launched_window(
    spawned_pid: Option<u32>,
    before: &VisibleWindowSnapshot,
    monitor_index: usize,
    zone: WindowSnapZone,
    timeout: Duration,
) -> bool {
    if zone == WindowSnapZone::KeepDefault {
        return true;
    }
    let monitors = enumerate_monitors();
    let Some(mon) = monitors
        .iter()
        .find(|m| m.index == monitor_index)
        .or_else(|| monitors.first())
    else {
        return false;
    };
    let Some(rect) = compute_zone_rect(mon, zone) else {
        return true;
    };
    let maximize = matches!(zone, WindowSnapZone::Maximized);

    #[cfg(target_os = "windows")]
    {
        windows_mon::wait_and_position_window(spawned_pid, before, rect, maximize, timeout)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (spawned_pid, before, rect, maximize, timeout);
        false
    }
}

/// Positions NCX-Agent's own desktop window onto `monitor_index` in `zone`.
pub fn position_current_process_window(monitor_index: usize, zone: WindowSnapZone) -> bool {
    if zone == WindowSnapZone::KeepDefault {
        return true;
    }
    let monitors = enumerate_monitors();
    let Some(mon) = monitors
        .iter()
        .find(|m| m.index == monitor_index)
        .or_else(|| monitors.first())
    else {
        return false;
    };
    let Some(rect) = compute_zone_rect(mon, zone) else {
        return true;
    };
    let maximize = matches!(zone, WindowSnapZone::Maximized);

    #[cfg(target_os = "windows")]
    {
        windows_mon::position_pid_window(std::process::id(), rect, maximize)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (rect, maximize);
        false
    }
}

#[allow(dead_code)]
fn fallback_primary_monitor() -> MonitorInfo {
    MonitorInfo {
        index: 0,
        name: "Monitor 1 (Primary) · 1920×1080".to_owned(),
        is_primary: true,
        work_x: 0,
        work_y: 0,
        work_w: 1920,
        work_h: 1040,
        total_w: 1920,
        total_h: 1080,
    }
}

#[cfg(target_os = "windows")]
mod windows_mon {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::Path;
    use std::ptr;
    use std::time::Instant;

    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, MoveWindow,
        SW_MAXIMIZE, SW_RESTORE, SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
    };

    const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

    struct RawMonitor {
        is_primary: bool,
        work_x: i32,
        work_y: i32,
        work_w: i32,
        work_h: i32,
        total_w: i32,
        total_h: i32,
    }

    unsafe extern "system" fn enum_monitor_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> i32 {
        // SAFETY: `data` points to `Vec<RawMonitor>` alive for the duration of `EnumDisplayMonitors`.
        let list = unsafe { &mut *(data as *mut Vec<RawMonitor>) };
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let ok = unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut MONITORINFO) };
        if ok != 0 {
            let rc_m = info.monitorInfo.rcMonitor;
            let rc_w = info.monitorInfo.rcWork;
            list.push(RawMonitor {
                is_primary: (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0,
                work_x: rc_w.left,
                work_y: rc_w.top,
                work_w: (rc_w.right - rc_w.left).max(1),
                work_h: (rc_w.bottom - rc_w.top).max(1),
                total_w: (rc_m.right - rc_m.left).max(1),
                total_h: (rc_m.bottom - rc_m.top).max(1),
            });
        }
        1
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        let mut raw = Vec::<RawMonitor>::new();
        // SAFETY: `raw` pointer stays valid for the synchronous `EnumDisplayMonitors` call.
        unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(enum_monitor_cb),
                (&mut raw as *mut Vec<RawMonitor>) as LPARAM,
            );
        }
        if raw.is_empty() {
            return vec![fallback_primary_monitor()];
        }
        // Sort left-to-right (top-to-bottom tiebreak) so Monitor 1..N matches physical desk layout.
        raw.sort_by_key(|m| (m.work_x, m.work_y));
        raw.into_iter()
            .enumerate()
            .map(|(idx, m)| {
                let tag = if m.is_primary { " (Primary)" } else { "" };
                MonitorInfo {
                    index: idx,
                    name: format!("Monitor {}{} · {}×{}", idx + 1, tag, m.total_w, m.total_h),
                    is_primary: m.is_primary,
                    work_x: m.work_x,
                    work_y: m.work_y,
                    work_w: m.work_w,
                    work_h: m.work_h,
                    total_w: m.total_w,
                    total_h: m.total_h,
                }
            })
            .collect()
    }

    struct RawWindow {
        hwnd: HWND,
        pid: u32,
        title: String,
        rect: RECT,
        maximized: bool,
    }

    unsafe extern "system" fn enum_window_cb(hwnd: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` points to `Vec<RawWindow>` alive for the synchronous `EnumWindows` call.
        let list = unsafe { &mut *(data as *mut Vec<RawWindow>) };
        let visible = unsafe { IsWindowVisible(hwnd) };
        if visible == 0 {
            return 1;
        }
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let title_len = unsafe { GetWindowTextLengthW(hwnd) };
        if title_len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; (title_len as usize).min(512) + 1];
        let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if copied <= 0 {
            return 1;
        }
        let title = OsString::from_wide(&buf[..copied as usize])
            .to_string_lossy()
            .trim()
            .to_owned();
        if title.is_empty() || title == "Program Manager" || title == "Windows Input Experience" {
            return 1;
        }

        let mut rect: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            return 1;
        }
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w < 120 || h < 80 {
            return 1;
        }

        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        let maximized = unsafe { IsZoomed(hwnd) } != 0;

        list.push(RawWindow {
            hwnd,
            pid,
            title,
            rect,
            maximized,
        });
        1
    }

    fn list_visible_raw_windows() -> Vec<RawWindow> {
        let mut raw = Vec::<RawWindow>::new();
        // SAFETY: `raw` stays valid for the synchronous `EnumWindows` call.
        unsafe {
            EnumWindows(
                Some(enum_window_cb),
                (&mut raw as *mut Vec<RawWindow>) as LPARAM,
            );
        }
        raw
    }

    fn query_process_exe(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        // SAFETY: Read-only limited query handle closed immediately before returning.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(handle);
        }
        if ok == 0 || len == 0 {
            return None;
        }
        Some(
            OsString::from_wide(&buf[..len as usize])
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn snapshot_visible_windows() -> VisibleWindowSnapshot {
        let handles = list_visible_raw_windows()
            .into_iter()
            .map(|w| w.hwnd as usize)
            .collect();
        VisibleWindowSnapshot { handles }
    }

    pub fn capture_visible_windows() -> Vec<CapturedWindow> {
        let monitors = enumerate_monitors();
        let self_pid = std::process::id();
        let mut out = Vec::new();
        for w in list_visible_raw_windows() {
            if w.pid == self_pid {
                continue;
            }
            let exe_path = query_process_exe(w.pid);
            let process_name = exe_path
                .as_deref()
                .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
                .unwrap_or("app")
                .to_owned();
            // Skip core OS shell helper windows.
            if matches!(
                process_name.to_ascii_lowercase().as_str(),
                "textinputhost.exe"
                    | "applicationframehost.exe"
                    | "shellexperiencehost.exe"
                    | "searchhost.exe"
                    | "startmenuexperiencehost.exe"
            ) {
                continue;
            }
            let width = w.rect.right - w.rect.left;
            let height = w.rect.bottom - w.rect.top;
            let cx = w.rect.left + width / 2;
            let cy = w.rect.top + height / 2;
            let monitor_index = find_monitor_for_point(&monitors, cx, cy);
            let zone = if w.maximized {
                WindowSnapZone::Maximized
            } else {
                WindowSnapZone::ExactRect {
                    x: w.rect.left,
                    y: w.rect.top,
                    w: width,
                    h: height,
                }
            };
            out.push(CapturedWindow {
                title: w.title,
                process_name,
                exe_path,
                monitor_index,
                zone,
                x: w.rect.left,
                y: w.rect.top,
                w: width,
                h: height,
                maximized: w.maximized,
            });
        }
        out
    }

    fn apply_rect_to_hwnd(hwnd: HWND, rect: (i32, i32, i32, i32), maximize: bool) -> bool {
        let (x, y, w, h) = rect;
        // SAFETY: Valid top-level HWND returned by `EnumWindows`.
        unsafe {
            if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            let moved = MoveWindow(hwnd, x, y, w, h, 1) != 0;
            if maximize {
                ShowWindow(hwnd, SW_MAXIMIZE);
            }
            let _ = SetForegroundWindow(hwnd);
            moved
        }
    }

    pub fn position_pid_window(pid: u32, rect: (i32, i32, i32, i32), maximize: bool) -> bool {
        let windows = list_visible_raw_windows();
        if let Some(target) = windows.into_iter().find(|w| w.pid == pid) {
            apply_rect_to_hwnd(target.hwnd, rect, maximize)
        } else {
            false
        }
    }

    pub fn wait_and_position_window(
        spawned_pid: Option<u32>,
        before: &VisibleWindowSnapshot,
        rect: (i32, i32, i32, i32),
        maximize: bool,
        timeout: Duration,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        let self_pid = std::process::id();

        while Instant::now() < deadline {
            let current = list_visible_raw_windows();

            // 1. Prefer exact match on the spawned PID (standalone native apps).
            if let Some(pid) = spawned_pid
                && let Some(hit) = current.iter().find(|w| w.pid == pid)
            {
                return apply_rect_to_hwnd(hit.hwnd, rect, maximize);
            }

            // 2. Diff newly appeared top-level HWNDs (handles Chrome/Edge/Brave/VS Code single-instance
            //    delegation where the child exits after asking the existing host PID to open a window).
            if let Some(hit) = current
                .iter()
                .find(|w| w.pid != self_pid && !before.handles.contains(&(w.hwnd as usize)))
            {
                return apply_rect_to_hwnd(hit.hwnd, rect, maximize);
            }

            std::thread::sleep(Duration::from_millis(120));
        }
        false
    }
}

#[cfg(target_os = "macos")]
mod macos_mon {
    use super::*;

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        // Lightweight pure fallback using AppleScript Finder desktop bounds (0 external crates).
        let out = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "tell application \"Finder\" to get bounds of window of desktop",
            ])
            .output();
        if let Ok(o) = out
            && o.status.success()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            let nums: Vec<i32> = text
                .split(',')
                .filter_map(|s| s.trim().parse::<i32>().ok())
                .collect();
            if nums.len() == 4 {
                let w = (nums[2] - nums[0]).max(640);
                let h = (nums[3] - nums[1]).max(480);
                return vec![MonitorInfo {
                    index: 0,
                    name: format!("Monitor 1 (Primary) · {w}×{h}"),
                    is_primary: true,
                    work_x: nums[0],
                    work_y: nums[1] + 25,
                    work_w: w,
                    work_h: (h - 25).max(320),
                    total_w: w,
                    total_h: h,
                }];
            }
        }
        vec![fallback_primary_monitor()]
    }
}

#[cfg(target_os = "linux")]
mod linux_mon {
    use super::*;

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        // Best-effort `xrandr --listmonitors` parsing without adding X11 library dependencies.
        if let Ok(out) = std::process::Command::new("xrandr")
            .arg("--listmonitors")
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut mons = Vec::new();
            for line in text.lines().skip(1) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 3 {
                    continue;
                }
                let is_primary = parts[1].contains('*');
                if let Some((w, h, x, y)) = parse_xrandr_geom(parts[2]) {
                    mons.push((is_primary, x, y, w, h));
                }
            }
            if !mons.is_empty() {
                mons.sort_by_key(|m| (m.1, m.2));
                return mons
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (is_primary, x, y, w, h))| {
                        let tag = if is_primary { " (Primary)" } else { "" };
                        MonitorInfo {
                            index: idx,
                            name: format!("Monitor {}{} · {w}×{h}", idx + 1, tag),
                            is_primary,
                            work_x: x,
                            work_y: y,
                            work_w: w,
                            work_h: h,
                            total_w: w,
                            total_h: h,
                        }
                    })
                    .collect();
            }
        }
        vec![fallback_primary_monitor()]
    }

    fn parse_xrandr_geom(geom: &str) -> Option<(i32, i32, i32, i32)> {
        // Format: `2560/597x1440/336+0+0` or `1920/527x1080/296+2560+0`
        let (wh, xy) = geom.split_once('+')?;
        let (x_str, y_str) = xy.split_once('+')?;
        let (w_part, h_part) = wh.split_once('x')?;
        let w = w_part.split('/').next()?.parse::<i32>().ok()?;
        let h = h_part.split('/').next()?.parse::<i32>().ok()?;
        let x = x_str.parse::<i32>().ok()?;
        let y = y_str.parse::<i32>().ok()?;
        Some((w, h, x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_taskbar_safe_rects_for_all_window_zones_across_multi_monitor_offsets() {
        // Left secondary monitor at negative X coordinates (common dual-monitor layout)
        let left_mon = MonitorInfo {
            index: 0,
            name: "Monitor 1 · 1920×1080".to_owned(),
            is_primary: false,
            work_x: -1920,
            work_y: 0,
            work_w: 1920,
            work_h: 1040,
            total_w: 1920,
            total_h: 1080,
        };
        let right_mon = MonitorInfo {
            index: 1,
            name: "Monitor 2 (Primary) · 2560×1440".to_owned(),
            is_primary: true,
            work_x: 0,
            work_y: 0,
            work_w: 2560,
            work_h: 1400,
            total_w: 2560,
            total_h: 1440,
        };

        assert_eq!(
            compute_zone_rect(&left_mon, WindowSnapZone::KeepDefault),
            None
        );
        assert_eq!(
            compute_zone_rect(&left_mon, WindowSnapZone::Maximized),
            Some((-1920, 0, 1920, 1040))
        );
        assert_eq!(
            compute_zone_rect(&left_mon, WindowSnapZone::LeftHalf),
            Some((-1920, 0, 960, 1040))
        );
        assert_eq!(
            compute_zone_rect(&left_mon, WindowSnapZone::RightHalf),
            Some((-960, 0, 960, 1040))
        );
        assert_eq!(
            compute_zone_rect(&right_mon, WindowSnapZone::BottomRight),
            Some((1280, 700, 1280, 700))
        );
        assert_eq!(
            find_monitor_for_point(&[left_mon.clone(), right_mon.clone()], -500, 300),
            0
        );
        assert_eq!(find_monitor_for_point(&[left_mon, right_mon], 640, 400), 1);
    }

    #[test]
    fn enumerates_host_monitors_without_panicking() {
        let mons = enumerate_monitors();
        assert!(!mons.is_empty(), "expected at least one display");
        assert!(mons[0].work_w >= 320 && mons[0].work_h >= 240);
    }
}
