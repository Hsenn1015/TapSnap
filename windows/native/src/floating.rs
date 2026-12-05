use super::{report, wide};
use serde_json::{json, Value};
use std::{cell::Cell, io, mem, ptr};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    },
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy)]
struct Drag {
    window: HWND,
    start: POINT,
    origin: POINT,
    moved: bool,
}
thread_local! {
    static DRAG:Cell<Option<Drag>> = const {Cell::new(None)};
}

pub(super) fn config() -> io::Result<Value> {
    match crate::settings::directory()
        .and_then(|d| crate::settings::read_json(&d.join("settings.json")))
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({})),
        other => other,
    }
}

pub(super) fn update_settings(
    change: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> Result<(), String> {
    let result = || -> io::Result<()> {
        let path = crate::settings::directory()?.join("settings.json");
        let mut data = config()?;
        change(data.as_object_mut().ok_or(io::ErrorKind::InvalidData)?);
        crate::settings::write_json(&path, &data)
    };
    result().map_err(|e| format!("保存设置失败：{e}"))
}

fn class(ball: bool) -> Vec<u16> {
    wide(if ball {
        "TapSnap.Native.Ball"
    } else {
        "TapSnap.Native.Toolbar"
    })
}
fn state_name(ball: bool) -> &'static str {
    if ball {
        "ShowToolBall"
    } else {
        "ShowDesktopToolbar"
    }
}
fn position_keys(ball: bool) -> (&'static str, &'static str) {
    if ball {
        ("ToolBallX", "ToolBallY")
    } else {
        ("DesktopToolbarX", "DesktopToolbarY")
    }
}
pub(super) unsafe fn restore(tray: HWND) {
    if let Ok(data) = config() {
        for ball in [false, true] {
            if data[state_name(ball)].as_bool() == Some(true) {
                if let Err(e) = open(tray, ball, &data) {
                    report(tray, &e);
                }
            }
        }
    }
}

pub(super) unsafe fn toggle(tray: HWND, ball: bool) {
    let old = FindWindowW(class(ball).as_ptr(), ptr::null());
    let show = old.is_null();
    if show {
        let data = match config() {
            Ok(c) => c,
            Err(e) => {
                report(tray, &e.to_string());
                return;
            }
        };
        if let Err(e) = open(tray, ball, &data) {
            report(tray, &e);
            return;
        }
    } else {
        DestroyWindow(old);
    }
    if let Err(e) = update_settings(|data| {
        data.insert(state_name(ball).into(), json!(show));
    }) {
        report(tray, &e);
    }
}

unsafe fn open(tray: HWND, ball: bool, data: &Value) -> Result<(), String> {
    let name = class(ball);
    let module = GetModuleHandleW(ptr::null());
    let info = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: module,
        lpszClassName: name.as_ptr(),
        hCursor: LoadCursorW(ptr::null_mut(), IDC_HAND),
        ..mem::zeroed()
    };
    if RegisterClassW(&info) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let (x_name, y_name) = position_keys(ball);
    let mut cursor: POINT = mem::zeroed();
    GetCursorPos(&mut cursor);
    let stored = data[x_name]
        .as_i64()
        .zip(data[y_name].as_i64())
        .and_then(|(x, y)| Some((i32::try_from(x).ok()?, i32::try_from(y).ok()?)))
        .filter(|p| p.0 != i32::MIN && p.1 != i32::MIN);
    let point = stored.map(|(x, y)| POINT { x, y }).unwrap_or(cursor);
    let mut monitor: MONITORINFO = mem::zeroed();
    monitor.cbSize = mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(
        MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    ) == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let area = monitor.rcWork;
    let width = if ball { 50 } else { 340 };
    let height = if ball { 50 } else { 44 };
    let (x, y) = stored.unwrap_or((
        area.right - width - 12,
        if ball {
            area.top + (area.bottom - area.top) / 2
        } else {
            area.top + 12
        },
    ));
    let window = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        name.as_ptr(),
        wide(if ball {
            "TapSnap 悬浮球"
        } else {
            "TapSnap 桌面工具栏"
        })
        .as_ptr(),
        WS_POPUP | WS_CLIPCHILDREN,
        x.clamp(area.left, (area.right - width).max(area.left)),
        y.clamp(area.top, (area.bottom - height).max(area.top)),
        width,
        height,
        tray,
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    SetWindowLongPtrW(window, GWLP_USERDATA, ball as isize);
    SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
    if ball {
        let region = CreateEllipticRgn(0, 0, width, height);
        if !region.is_null() && SetWindowRgn(window, region, 0) == 0 {
            DeleteObject(region);
        }
    } else {
        for (i, label) in ["截图", "贴图", "长截", "录屏", "识字", "历史"]
            .iter()
            .enumerate()
        {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE,
                24 + i as i32 * 52,
                5,
                50,
                34,
                window,
                (i + 1) as _,
                module,
                ptr::null(),
            );
            SendMessageW(
                button,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                1,
            );
        }
    }
    ShowWindow(window, SW_SHOWNOACTIVATE);
    Ok(())
}

unsafe extern "system" fn proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let ball = GetWindowLongPtrW(window, GWLP_USERDATA) != 0;
    let tray = GetWindow(window, GW_OWNER);
    match message {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_PAINT => {
            let mut paint = mem::zeroed();
            let dc = BeginPaint(window, &mut paint);
            let mut area: RECT = mem::zeroed();
            GetClientRect(window, &mut area);
            let brush = CreateSolidBrush(0x00423623);
            FillRect(dc, &area, brush);
            DeleteObject(brush);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            let old = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            if !ball {
                area.right = 23;
            }
            DrawTextW(
                dc,
                wide(if ball { "截" } else { "⋮" }).as_ptr(),
                -1,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(dc, old);
            EndPaint(window, &paint);
        }
        WM_LBUTTONDOWN => {
            let mut start = mem::zeroed();
            GetCursorPos(&mut start);
            let mut bounds = mem::zeroed();
            GetWindowRect(window, &mut bounds);
            DRAG.with(|d| {
                d.set(Some(Drag {
                    window,
                    start,
                    origin: POINT {
                        x: bounds.left,
                        y: bounds.top,
                    },
                    moved: false,
                }))
            });
            SetCapture(window);
        }
        WM_MOUSEMOVE => {
            if let Some(mut drag) = DRAG.with(Cell::get).filter(|d| d.window == window) {
                let mut current = mem::zeroed();
                GetCursorPos(&mut current);
                let dx = current.x - drag.start.x;
                let dy = current.y - drag.start.y;
                drag.moved |= dx.abs() >= GetSystemMetrics(SM_CXDRAG)
                    || dy.abs() >= GetSystemMetrics(SM_CYDRAG);
                if drag.moved {
                    SetWindowPos(
                        window,
                        ptr::null_mut(),
                        drag.origin.x + dx,
                        drag.origin.y + dy,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                    );
                }
                DRAG.with(|d| d.set(Some(drag)));
            }
        }
        WM_LBUTTONUP => {
            if let Some(drag) = DRAG.with(Cell::take).filter(|d| d.window == window) {
                ReleaseCapture();
                if drag.moved {
                    let mut r = mem::zeroed();
                    GetWindowRect(window, &mut r);
                    let (x, y) = position_keys(ball);
                    if let Err(e) = update_settings(|data| {
                        data.insert(x.into(), json!(r.left));
                        data.insert(y.into(), json!(r.top));
                    }) {
                        report(window, &e);
                    }
                } else if ball {
                    super::dispatch(tray, super::CAPTURE, GetForegroundWindow());
                }
            }
        }
        WM_COMMAND => super::dispatch(tray, w & 0xffff, GetForegroundWindow()),
        WM_CONTEXTMENU => super::choose_tray_action(tray),
        WM_CAPTURECHANGED => DRAG.with(|d| d.set(None)),
        _ => return DefWindowProcW(window, message, w, l),
    }
    0
}
