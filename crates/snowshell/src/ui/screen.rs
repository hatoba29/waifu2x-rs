//! Saving and restoring the main window position across the monitor layout; the
//! placement rules are in [`snowshell_core::placement`].

use std::mem::size_of;

use snowshell_core::placement::{self, Rect};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    MONITORINFO, MonitorFromPoint, MonitorFromRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, IsIconic, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WINDOWPLACEMENT,
};
use windows::core::BOOL;

/// Top-left corner of the window in screen coordinates; for a minimized window,
/// where it is restored to.
pub fn position(hwnd: HWND) -> Option<(i32, i32)> {
    // SAFETY: queries our own window.
    if !unsafe { IsIconic(hwnd) }.as_bool() {
        let mut rect = RECT::default();
        // SAFETY: the RECT is writable.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        return Some((rect.left, rect.top));
    }
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is writable and its length is set.
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    // The restored position is in workspace coordinates: relative to the work area
    // of the primary monitor, which starts at the screen origin.
    // SAFETY: (0, 0) is always on the primary monitor.
    let primary = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let work = monitor_info(primary)?.rcWork;
    let normal = placement.rcNormalPosition;
    Some((normal.left + work.left, normal.top + work.top))
}

/// Moves the window by the least distance that puts it wholly on the screens, if
/// it is not (the monitor layout changed since its position was saved).
///
/// Moving onto a monitor of another DPI resizes the window (WM_DPICHANGED), so the
/// result is checked again.
pub fn fit(hwnd: HWND) {
    for _ in 0..3 {
        let mut window = RECT::default();
        // SAFETY: the RECT is writable.
        if unsafe { GetWindowRect(hwnd, &mut window) }.is_err() {
            return;
        }
        // SAFETY: reads a RECT we own.
        let nearest = unsafe { MonitorFromRect(&window, MONITOR_DEFAULTTONEAREST) };
        let Some(nearest) = monitor_info(nearest) else { return };
        let (x, y) = placement::fit(rect(window), &work_areas(), rect(nearest.rcWork));
        if (x, y) == (window.left, window.top) {
            return;
        }
        // SAFETY: moves our own window.
        if unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) }.is_err() {
            return;
        }
    }
}

fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure is writable and its size is set.
    unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool().then_some(info)
}

/// Work areas of every monitor.
fn work_areas() -> Vec<Rect> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the Vec passed to EnumDisplayMonitors below, alive and
        // not otherwise borrowed during the enumeration.
        let areas = unsafe { &mut *(data.0 as *mut Vec<Rect>) };
        if let Some(info) = monitor_info(monitor) {
            areas.push(rect(info.rcWork));
        }
        BOOL::from(true)
    }
    let mut areas: Vec<Rect> = Vec::new();
    // SAFETY: the callback only uses `areas`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut areas as *mut Vec<Rect> as isize)) };
    areas
}

fn rect(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}
