//! Native Win32 display & visible window enumeration.
//! Filters invisible, tool, minimized-only, system shell, and DWM-cloaked windows.

use crate::types::{CaptureSource, SourceKind};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT, TRUE};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GW_OWNER, GWL_EXSTYLE,
    GWL_STYLE, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

const MONITORINFOF_PRIMARY: u32 = 1;

fn utf16_slice_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()
}

fn process_name_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok == 0 || size == 0 {
            return None;
        }
        let full = OsString::from_wide(&buf[..size as usize]).to_string_lossy().into_owned();
        std::path::Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    }
}

unsafe extern "system" fn monitor_enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam as *mut Vec<CaptureSource>);
    let mut info: MONITORINFOEXW = std::mem::zeroed();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut _ as *mut _) != 0 {
        let rc = info.monitorInfo.rcMonitor;
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let refresh_hz = if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0
            && dm.dmDisplayFrequency > 1
        {
            dm.dmDisplayFrequency
        } else {
            60
        };
        let dev = utf16_slice_to_string(&info.szDevice);
        let idx = out.len() + 1;
        let title = if is_primary {
            format!("Pantalla {} (Principal) — {}×{}", idx, w, h)
        } else {
            format!("Pantalla {} — {}×{}", idx, w, h)
        };
        out.push(CaptureSource {
            id: format!("screen:{}", hmon as usize),
            kind: SourceKind::Screen,
            title: if dev.is_empty() { title } else { format!("{} [{}]", title, dev) },
            pid: 0,
            width: w,
            height: h,
            x: rc.left,
            y: rc.top,
            is_primary,
            hwnd: hmon as u64,
            process_name: None,
            refresh_hz,
        });
    }
    TRUE
}

pub fn list_monitors() -> Vec<CaptureSource> {
    let mut monitors: Vec<CaptureSource> = Vec::new();
    unsafe {
        let ptr = &mut monitors as *mut Vec<CaptureSource> as LPARAM;
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(monitor_enum_proc), ptr);
    }
    // Primary monitor first
    monitors.sort_by_key(|m| !m.is_primary);
    monitors
}

unsafe extern "system" fn window_enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam as *mut WindowEnumCtx);
    let out = &mut ctx.sources;

    if IsWindowVisible(hwnd) == 0 {
        return TRUE;
    }

    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    if (style & WS_CHILD) != 0 {
        return TRUE;
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let is_app_window = (ex_style & WS_EX_APPWINDOW) != 0;

    // Exclude tool windows, non-activatable docks/widgets/islands, and click-through overlays
    if (ex_style & WS_EX_TOOLWINDOW) != 0 && !is_app_window {
        return TRUE;
    }
    if (ex_style & WS_EX_NOACTIVATE) != 0 && !is_app_window {
        return TRUE;
    }
    if (ex_style & WS_EX_LAYERED) != 0 && (ex_style & WS_EX_TRANSPARENT) != 0 {
        return TRUE;
    }

    // Standard Alt+Tab rule: owned popups/dialogs are NOT top-level shareable apps unless WS_EX_APPWINDOW
    if !GetWindow(hwnd, GW_OWNER).is_null() && !is_app_window {
        return TRUE;
    }

    let mut cloaked: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if hr == 0 && cloaked != 0 {
        return TRUE;
    }

    // Skip Windows shell / desktop host window classes
    let mut cls_buf = [0u16; 128];
    let cls_len = GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
    if cls_len > 0 {
        let cls = utf16_slice_to_string(&cls_buf[..cls_len as usize]);
        let cls_lower = cls.to_lowercase();
        if matches!(
            cls_lower.as_str(),
            "shell_traywnd"
                | "shell_secondarytraywnd"
                | "progman"
                | "workerw"
                | "dv2controlhost"
                | "windows.ui.core.corewindow"
                | "foregroundstaging"
                | "multitaskingviewframe"
        ) {
            return TRUE;
        }
    }

    let title_len = GetWindowTextLengthW(hwnd);
    if title_len <= 0 {
        return TRUE;
    }

    let mut title_buf = vec![0u16; (title_len + 1) as usize];
    let copied = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if copied <= 0 {
        return TRUE;
    }
    let title = utf16_slice_to_string(&title_buf[..copied as usize]).trim().to_string();
    let lower = title.to_lowercase();
    if title.is_empty()
        || matches!(
            lower.as_str(),
            "program manager"
                | "windows input experience"
                | "microsoft text input application"
                | "barra de menus"
                | "barra de menús"
                | "menu bar"
                | "taskbar"
                | "barra de tareas"
                | "default ime"
                | "msctfime ui"
                | "mesa"
                | "dock"
                | "ilha dinâmica"
                | "ilha dinamica"
                | "isla dinámica"
                | "isla dinamica"
                | "dynamic island"
        )
    {
        return TRUE;
    }

    let mut rect: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut rect) == 0 {
        return TRUE;
    }
    let minimized = IsIconic(hwnd) != 0;
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if !minimized && (w < 200 || h < 120) {
        return TRUE;
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == std::process::id() {
        return TRUE;
    }

    let proc_name = ctx
        .pid_names
        .entry(pid)
        .or_insert_with(|| process_name_for_pid(pid))
        .clone();
    if let Some(ref pname) = proc_name {
        let pl = pname.to_lowercase();
        if matches!(
            pl.as_str(),
            "searchhost.exe"
                | "shellexperiencehost.exe"
                | "startmenuexperiencehost.exe"
                | "textinputhost.exe"
                | "lockapp.exe"
                | "dwm.exe"
                | "wacos.exe"
                | "rainmeter.exe"
                | "wallpaper32.exe"
                | "wallpaper64.exe"
                | "lively.exe"
                | "translucenttb.exe"
                | "seelenui.exe"
                | "yasb.exe"
        ) {
            return TRUE;
        }
    }

    out.push(CaptureSource {
        id: format!("window:{}", hwnd as usize),
        kind: SourceKind::Window,
        title,
        pid,
        width: w,
        height: h,
        x: rect.left,
        y: rect.top,
        is_primary: false,
        hwnd: hwnd as usize as u64,
        process_name: proc_name,
        refresh_hz: 0,
    });
    TRUE
}

struct WindowEnumCtx {
    sources: Vec<CaptureSource>,
    pid_names: HashMap<u32, Option<String>>,
}

pub fn list_windows() -> Vec<CaptureSource> {
    let mut ctx = WindowEnumCtx {
        sources: Vec::new(),
        pid_names: HashMap::new(),
    };
    unsafe {
        let ptr = &mut ctx as *mut WindowEnumCtx as LPARAM;
        EnumWindows(Some(window_enum_proc), ptr);
    }
    ctx.sources
}

pub fn list_sources() -> Result<Vec<CaptureSource>, String> {
    let mut all = list_monitors();
    all.extend(list_windows());
    Ok(all)
}
