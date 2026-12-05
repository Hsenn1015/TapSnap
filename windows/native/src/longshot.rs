use crate::capture::{copy_image, save_image, snapshot_region};
use crate::pixels::{Frame, Rect};
use crate::stitching::{Progress, Stitcher};
use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FINISH: usize = 1;
const CANCEL: usize = 2;
const COPY: usize = 3;
const SAVE: usize = 4;
const PIN: usize = 5;
const TIMER: usize = 1;

struct Session {
    stitcher: RefCell<Stitcher>,
    rect: Rect,
    horizontal: bool,
    finished: Cell<bool>,
    was_mismatch: Cell<bool>,
}

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }

pub fn start(first: &Frame, horizontal: bool) -> Result<(), String> {
    let stitcher = Stitcher::new(first, horizontal)?;
    let rect = Rect {
        left: first.x, top: first.y,
        right: first.x.checked_add(first.width as i32).ok_or("选区超出屏幕范围")?,
        bottom: first.y.checked_add(first.height as i32).ok_or("选区超出屏幕范围")?,
    };
    unsafe {
        let class = wide("TapSnap.Rust.LongShot");
        if !FindWindowW(class.as_ptr(), null()).is_null() {
            return Err("请先完成或取消正在进行的长截图".into());
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc), hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH, lpszClassName: class.as_ptr(), ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let (x, y, width, height, outside) = position(rect, style, ex)?;
        let hwnd = CreateWindowExW(ex, class.as_ptr(), wide("TapSnap 长截图").as_ptr(), style,
            x, y, width, height, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
        let session = Rc::new(Session {
            stitcher: RefCell::new(stitcher), rect, horizontal,
            finished: Cell::new(false), was_mismatch: Cell::new(false),
        });
        let state = Rc::into_raw(Rc::clone(&session));
        SetLastError(0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        if GetLastError() != 0 {
            let error = std::io::Error::last_os_error().to_string();
            drop(Rc::from_raw(state));
            DestroyWindow(hwnd);
            return Err(error);
        }
        for (id, label, left) in [
            (FINISH, "完成", 8), (CANCEL, "取消", 98), (COPY, "复制", 8),
            (SAVE, "另存为", 98), (PIN, "贴图", 188),
        ] {
            let button = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(label).as_ptr(),
                WS_CHILD | if id <= CANCEL { WS_VISIBLE } else { 0 },
                left, 5, 84, 28, hwnd, id as HMENU, instance, null());
            if button.is_null() {
                let error = std::io::Error::last_os_error().to_string();
                DestroyWindow(hwnd);
                return Err(error);
            }
        }
        let direction = if horizontal { "向右" } else { "向下" };
        title(hwnd, &format!("请在选区内缓慢{direction}滚动"));
        if outside {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            // There is no space for a toolbar beside a full-screen selection. Keep our
            // window completely hidden until the last frame has been captured.
            let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            if RegisterHotKey(hwnd, FINISH as i32, modifiers, VK_RETURN as u32) == 0
                || RegisterHotKey(hwnd, CANCEL as i32, modifiers, VK_ESCAPE as u32) == 0 {
                DestroyWindow(hwnd);
                return Err("全屏长截图快捷键已被占用，请缩小选区以显示控制栏".into());
            }
            let hint = format!("请在选区内缓慢{direction}滚动。\nCtrl+Alt+Enter 完成，Ctrl+Alt+Esc 取消。");
            MessageBoxW(null_mut(), wide(&hint).as_ptr(), wide("TapSnap 全屏长截图").as_ptr(), MB_OK);
            if IsWindow(hwnd) == 0 { return Ok(()); }
        }
        if SetTimer(hwnd, TIMER, 250, None) == 0 {
            DestroyWindow(hwnd);
            return Err("无法启动长截图采集".into());
        }
    }
    Ok(())
}

unsafe fn position(region: Rect, style: u32, ex: u32) -> Result<(i32, i32, i32, i32, bool), String> {
    let bounds = RECT { left: region.left, top: region.top, right: region.right, bottom: region.bottom };
    let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let mut size = RECT { left: 0, top: 0, right: 310, bottom: 38 };
    if AdjustWindowRectEx(&mut size, style, 0, ex) == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let (w, h) = (size.right - size.left, size.bottom - size.top);
    let area = info.rcWork;
    let x = region.left.clamp(area.left, (area.right - w).max(area.left));
    let y = region.top.clamp(area.top, (area.bottom - h).max(area.top));
    for (left, top) in [(x, region.bottom + 5), (x, region.top - h - 5),
        (region.right + 5, y), (region.left - w - 5, y)] {
        if left >= area.left && top >= area.top && left + w <= area.right && top + h <= area.bottom {
            return Ok((left, top, w, h, true));
        }
    }
    Ok((x, y, w, h, false))
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
    if raw.is_null() { return DefWindowProcW(hwnd, msg, w, l); }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(raw);
    let session = Rc::from_raw(raw);
    match msg {
        WM_TIMER if w == TIMER && !session.finished.get() => sample(hwnd, &session),
        WM_COMMAND | WM_HOTKEY => match w & 0xffff {
            FINISH if !session.finished.get() => {
                sample(hwnd, &session);
                session.finished.set(true);
                KillTimer(hwnd, TIMER);
                UnregisterHotKey(hwnd, FINISH as i32);
                UnregisterHotKey(hwnd, CANCEL as i32);
                for id in [FINISH, CANCEL, COPY, SAVE, PIN] {
                    ShowWindow(GetDlgItem(hwnd, id as i32), if id <= CANCEL { SW_HIDE } else { SW_SHOW });
                }
                let length = session.stitcher.borrow().length();
                let suffix = if session.was_mismatch.get() { "（已保留成功匹配的部分）" } else { "" };
                title(hwnd, &format!("完成 · {length} 像素{suffix}"));
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
            CANCEL => { DestroyWindow(hwnd); }
            action @ (COPY | SAVE | PIN) if session.finished.get() => {
                let image = session.stitcher.borrow().image();
                let result = match action {
                    COPY => copy_image(&image, hwnd).map(|_| true),
                    SAVE => save_image(&image, hwnd),
                    _ => crate::pin::show(&image).map(|_| true),
                };
                match result {
                    Ok(true) => { DestroyWindow(hwnd); }
                    Ok(false) => {}
                    Err(error) => { MessageBoxW(hwnd, wide(&error).as_ptr(), wide("TapSnap").as_ptr(), MB_OK | MB_ICONERROR); }
                }
            }
            _ => {}
        },
        WM_DESTROY => {
            KillTimer(hwnd, TIMER);
            UnregisterHotKey(hwnd, FINISH as i32);
            UnregisterHotKey(hwnd, CANCEL as i32);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn sample(hwnd: HWND, session: &Session) {
    let rect = session.rect;
    let mut panel: RECT = zeroed();
    if IsWindowVisible(hwnd) != 0 && GetWindowRect(hwnd, &mut panel) != 0
        && panel.left < rect.right && panel.right > rect.left && panel.top < rect.bottom && panel.bottom > rect.top {
        session.was_mismatch.set(true);
        title(hwnd, "请把控制栏移出截图选区");
        return;
    }
    let progress = match snapshot_region(rect) {
        Ok(next) => session.stitcher.borrow_mut().append(next),
        Err(error) => {
            session.was_mismatch.set(true);
            title(hwnd, &error);
            return;
        }
    };
    match progress {
        Progress::Unchanged => {}
        Progress::Added => {
            session.was_mismatch.set(false);
            let length = session.stitcher.borrow().length();
            let direction = if session.horizontal { "向右" } else { "向下" };
            title(hwnd, &format!("{length} 像素 · 继续{direction}滚动"));
        }
        Progress::Reversed | Progress::Mismatch => {
            session.was_mismatch.set(true);
            title(hwnd, "未匹配 · 请回到上次位置后缓慢滚动");
        }
        Progress::Limit => {
            session.was_mismatch.set(true);
            KillTimer(hwnd, TIMER);
            title(hwnd, "已到达图像大小上限，请完成");
        }
    }
}

unsafe fn title(hwnd: HWND, status: &str) {
    SetWindowTextW(hwnd, wide(&format!("TapSnap 长截图 · {status}")).as_ptr());
}
