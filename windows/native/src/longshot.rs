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
const AUTO: usize = 6;
const TIMER: usize = 1;
#[path = "longshot_review.rs"]
mod review;

struct Session {
    stitcher: RefCell<Option<Stitcher>>,
    review: RefCell<Option<review::Review>>,
    rect: Rect,
    horizontal: bool,
    finished: Cell<bool>,
    was_mismatch: Cell<bool>,
    automatic: Cell<bool>,
    target: Cell<HWND>,
    stationary: Cell<u8>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn start(first: &Frame, horizontal: bool) -> Result<(), String> {
    let stitcher = Stitcher::new(first, horizontal)?;
    let rect = Rect {
        left: first.x,
        top: first.y,
        right: first
            .x
            .checked_add(first.width as i32)
            .ok_or("选区超出屏幕范围")?,
        bottom: first
            .y
            .checked_add(first.height as i32)
            .ok_or("选区超出屏幕范围")?,
    };
    unsafe {
        let class = wide("TapSnap.Rust.LongShot");
        if !FindWindowW(class.as_ptr(), null()).is_null() {
            return Err("请先完成或取消正在进行的长截图".into());
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let (x, y, width, height, outside) = position(rect, style, ex)?;
        let hwnd = CreateWindowExW(
            ex,
            class.as_ptr(),
            wide("TapSnap 长截图").as_ptr(),
            style,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let session = Rc::new(Session {
            stitcher: RefCell::new(Some(stitcher)),
            review: RefCell::new(None),
            rect,
            horizontal,
            finished: Cell::new(false),
            was_mismatch: Cell::new(false),
            automatic: Cell::new(false),
            target: Cell::new(null_mut()),
            stationary: Cell::new(0),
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
            (FINISH, "完成", 8),
            (CANCEL, "取消", 98),
            (COPY, "复制", 8),
            (SAVE, "另存为", 98),
            (PIN, "贴图", 188),
            (AUTO, "自动滚动", 188),
        ] {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD
                    | if id <= CANCEL || id == AUTO {
                        WS_VISIBLE
                    } else {
                        0
                    },
                left,
                5,
                84,
                28,
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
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
                || RegisterHotKey(hwnd, CANCEL as i32, modifiers, VK_ESCAPE as u32) == 0
                || RegisterHotKey(hwnd, AUTO as i32, modifiers, VK_SPACE as u32) == 0
            {
                DestroyWindow(hwnd);
                return Err("全屏长截图快捷键已被占用，请缩小选区以显示控制栏".into());
            }
            let hint = format!("请在选区内缓慢{direction}滚动。\nCtrl+Alt+空格 自动滚动或暂停\nCtrl+Alt+Enter 完成，Ctrl+Alt+Esc 取消");
            MessageBoxW(
                null_mut(),
                wide(&hint).as_ptr(),
                wide("TapSnap 全屏长截图").as_ptr(),
                MB_OK,
            );
            if IsWindow(hwnd) == 0 {
                return Ok(());
            }
        }
        if SetTimer(hwnd, TIMER, 250, None) == 0 {
            DestroyWindow(hwnd);
            return Err("无法启动长截图采集".into());
        }
    }
    Ok(())
}

unsafe fn position(
    region: Rect,
    style: u32,
    ex: u32,
) -> Result<(i32, i32, i32, i32, bool), String> {
    let bounds = RECT {
        left: region.left,
        top: region.top,
        right: region.right,
        bottom: region.bottom,
    };
    let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut size = RECT {
        left: 0,
        top: 0,
        right: 310,
        bottom: 38,
    };
    if AdjustWindowRectEx(&mut size, style, 0, ex) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let (w, h) = (size.right - size.left, size.bottom - size.top);
    let primary = info.rcWork;
    let mut areas = vec![primary];
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        param: LPARAM,
    ) -> BOOL {
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            (*(param as *mut Vec<RECT>)).push(info.rcWork);
        }
        1
    }
    EnumDisplayMonitors(
        null_mut(),
        null(),
        Some(collect),
        (&mut areas as *mut Vec<RECT>) as isize,
    );
    for area in areas {
        if let Some((left, top)) = toolbar_position(region, area, w, h) {
            return Ok((left, top, w, h, true));
        }
    }
    let x = region
        .left
        .clamp(primary.left, (primary.right - w).max(primary.left));
    let y = region
        .top
        .clamp(primary.top, (primary.bottom - h).max(primary.top));
    Ok((x, y, w, h, false))
}

fn toolbar_position(region: Rect, area: RECT, width: i32, height: i32) -> Option<(i32, i32)> {
    let x = region
        .left
        .clamp(area.left, (area.right - width).max(area.left));
    let y = region
        .top
        .clamp(area.top, (area.bottom - height).max(area.top));
    for (left, top) in [
        (x, region.bottom + 5),
        (x, region.top - height - 5),
        (region.right + 5, y),
        (region.left - width - 5, y),
        (x, y),
    ] {
        let right = left + width;
        let bottom = top + height;
        let intersects = left < region.right
            && right > region.left
            && top < region.bottom
            && bottom > region.top;
        if !intersects
            && left >= area.left
            && top >= area.top
            && right <= area.right
            && bottom <= area.bottom
        {
            return Some((left, top));
        }
    }
    None
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(raw);
    let session = Rc::from_raw(raw);
    match msg {
        WM_TIMER if w == TIMER && !session.finished.get() => {
            sample(hwnd, &session);
            if session.automatic.get() {
                scroll_once(hwnd, &session);
            }
        }
        WM_COMMAND | WM_HOTKEY => match w & 0xffff {
            FINISH if !session.finished.get() => {
                session.automatic.set(false);
                sample(hwnd, &session);
                session.finished.set(true);
                KillTimer(hwnd, TIMER);
                UnregisterHotKey(hwnd, FINISH as i32);
                UnregisterHotKey(hwnd, CANCEL as i32);
                UnregisterHotKey(hwnd, AUTO as i32);
                for id in [FINISH, CANCEL, COPY, SAVE, PIN, AUTO] {
                    ShowWindow(
                        GetDlgItem(hwnd, id as i32),
                        if id <= CANCEL || id == AUTO {
                            SW_HIDE
                        } else {
                            SW_SHOW
                        },
                    );
                }
                let Some(stitcher) = session.stitcher.borrow_mut().take() else {
                    return 0;
                };
                let result = review::Review::new(stitcher.into_image(), session.horizontal);
                *session.review.borrow_mut() = Some(result);
                if let Err(error) = review::show(hwnd, session.horizontal) {
                    crate::desktop::report(hwnd, &error);
                }
                review::refresh(hwnd, &session);
                if session.was_mismatch.get() {
                    crate::desktop::report(hwnd, "已保留成功匹配的部分。");
                }
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
            CANCEL => {
                DestroyWindow(hwnd);
            }
            AUTO if !session.finished.get() => {
                if session.automatic.get() {
                    pause(hwnd, &session, "自动滚动已暂停");
                } else {
                    start_auto(hwnd, &session);
                }
            }
            action @ (COPY | SAVE | PIN | review::EDIT) if session.finished.get() => {
                let image = match session.review.borrow().as_ref().unwrap().output() {
                    Ok(image) => image,
                    Err(e) => {
                        crate::desktop::report(hwnd, &e);
                        return 0;
                    }
                };
                let result = match action {
                    COPY => copy_image(&image, hwnd).map(|_| true),
                    SAVE => save_image(&image, hwnd),
                    PIN => crate::pin::show(&image).map(|_| true),
                    _ => crate::desktop::edit_image((*image).clone()).map(|_| true),
                };
                match result {
                    Ok(true) => {
                        DestroyWindow(hwnd);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        MessageBoxW(
                            hwnd,
                            wide(&error).as_ptr(),
                            wide("TapSnap").as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            id if session.finished.get() => {
                review::command(hwnd, &session, id, w >> 16);
            }
            _ => {}
        },
        WM_PAINT if session.finished.get() => review::paint(hwnd, &session),
        WM_MOUSEWHEEL if session.finished.get() => review::scroll(hwnd, &session, (w >> 16) as i16),
        WM_KEYDOWN if w == VK_ESCAPE as usize => {
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER);
            UnregisterHotKey(hwnd, FINISH as i32);
            UnregisterHotKey(hwnd, CANCEL as i32);
            UnregisterHotKey(hwnd, AUTO as i32);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn sample(hwnd: HWND, session: &Session) {
    let rect = session.rect;
    let mut panel: RECT = zeroed();
    if IsWindowVisible(hwnd) != 0
        && GetWindowRect(hwnd, &mut panel) != 0
        && panel.left < rect.right
        && panel.right > rect.left
        && panel.top < rect.bottom
        && panel.bottom > rect.top
    {
        session.was_mismatch.set(true);
        pause(hwnd, session, "请把控制栏移出截图选区");
        return;
    }
    let progress = match snapshot_region(rect) {
        Ok(next) => match session.stitcher.borrow_mut().as_mut() {
            Some(s) => s.append(next),
            None => return,
        },
        Err(error) => {
            session.was_mismatch.set(true);
            pause(hwnd, session, &error);
            return;
        }
    };
    match progress {
        Progress::Unchanged => {
            if session.automatic.get() && session.stationary.get() >= 5 {
                pause(hwnd, session, "画面已停止移动，可以完成或继续手动滚动");
            }
        }
        Progress::Added => {
            session.was_mismatch.set(false);
            session.stationary.set(0);
            let length = session.stitcher.borrow().as_ref().unwrap().length();
            let direction = if session.horizontal {
                "向右"
            } else {
                "向下"
            };
            title(hwnd, &format!("{length} 像素 · 继续{direction}滚动"));
        }
        Progress::Reversed | Progress::Mismatch => {
            session.was_mismatch.set(true);
            pause(hwnd, session, "未匹配 · 请回到上次位置后缓慢滚动");
        }
        Progress::Limit => {
            session.was_mismatch.set(true);
            KillTimer(hwnd, TIMER);
            pause(hwnd, session, "已到达图像大小上限，请完成");
        }
    }
}

unsafe fn start_auto(hwnd: HWND, session: &Session) {
    let r = session.rect;
    let rect = RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mon = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if mon.is_null() || GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let area = mi.rcMonitor;
    let (left, top) = (r.left.max(area.left), r.top.max(area.top));
    let (right, bottom) = (r.right.min(area.right), r.bottom.min(area.bottom));
    let point = POINT {
        x: left + (right - left) / 2,
        y: top + (bottom - top) / 2,
    };
    let target = GetAncestor(WindowFromPoint(point), GA_ROOT);
    if target.is_null() || target == hwnd || SetCursorPos(point.x, point.y) == 0 {
        title(hwnd, "未找到可滚动的窗口");
        return;
    }
    session.stationary.set(0);
    session.target.set(target);
    session.automatic.set(true);
    SetWindowTextW(GetDlgItem(hwnd, AUTO as i32), wide("暂停滚动").as_ptr());
    title(hwnd, "正在自动滚动 · 移出选区可暂停");
}

unsafe fn pause(hwnd: HWND, session: &Session, status: &str) {
    if session.automatic.replace(false) {
        SetWindowTextW(GetDlgItem(hwnd, AUTO as i32), wide("自动滚动").as_ptr());
    }
    title(hwnd, status);
}

unsafe fn scroll_once(hwnd: HWND, session: &Session) {
    let mut cursor: POINT = zeroed();
    let r = session.rect;
    if GetCursorPos(&mut cursor) == 0
        || cursor.x < r.left
        || cursor.x >= r.right
        || cursor.y < r.top
        || cursor.y >= r.bottom
        || GetAncestor(WindowFromPoint(cursor), GA_ROOT) != session.target.get()
        || GetAsyncKeyState(VK_LBUTTON as i32) < 0
        || GetAsyncKeyState(VK_RBUTTON as i32) < 0
    {
        pause(hwnd, session, "自动滚动已暂停");
        return;
    }
    if [VK_CONTROL, VK_MENU, VK_SHIFT]
        .iter()
        .any(|&k| GetAsyncKeyState(k as i32) < 0)
    {
        return;
    }
    let mut input: INPUT = zeroed();
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi.dwFlags = if session.horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    input.Anonymous.mi.mouseData = if session.horizontal {
        120
    } else {
        (-120i32) as u32
    };
    if SendInput(1, &input, size_of::<INPUT>() as i32) == 1 {
        session
            .stationary
            .set(session.stationary.get().saturating_add(1));
    } else {
        pause(hwnd, session, "无法控制目标窗口，请手动滚动");
    }
}

unsafe fn title(hwnd: HWND, status: &str) {
    SetWindowTextW(hwnd, wide(&format!("TapSnap 长截图 · {status}")).as_ptr());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolbar_can_use_a_second_monitor_with_negative_coordinates() {
        let selected = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let same = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let other = RECT {
            left: -1280,
            top: -240,
            right: 0,
            bottom: 740,
        };
        assert!(toolbar_position(selected, same, 340, 72).is_none());
        let (x, y) = toolbar_position(selected, other, 340, 72).unwrap();
        assert!(x >= -1280 && x + 340 <= 0 && y >= -240 && y + 72 <= 740);
    }
}
