use crate::capture::{copy_image, save_image};
use crate::pixels::Frame;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn show(frame: &Frame) -> Result<(), String> {
    let bytes = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|count| count.checked_mul(4));
    if frame.width == 0 || frame.height == 0 || frame.width > i32::MAX as u32
        || frame.height > i32::MAX as u32 || bytes != Some(frame.bgra.len())
    {
        return Err("贴图图像尺寸无效".into());
    }

    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("TapSnap.Rust.Pin");
        let definition = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&definition) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("无法注册贴图窗口：{}", std::io::Error::last_os_error()));
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class.as_ptr(), wide("TapSnap 贴图").as_ptr(),
            WS_POPUP, frame.x, frame.y, frame.width as i32, frame.height as i32,
            null_mut(), null_mut(), instance, null(),
        );
        if hwnd.is_null() {
            return Err(format!("无法创建贴图窗口：{}", std::io::Error::last_os_error()));
        }
        let image = Rc::into_raw(Rc::new(frame.clone()));
        SetLastError(0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, image as isize);
        if GetLastError() != 0 {
            let error = std::io::Error::last_os_error();
            drop(Rc::from_raw(image));
            DestroyWindow(hwnd);
            return Err(format!("无法初始化贴图窗口：{error}"));
        }
        ShowWindow(hwnd, SW_SHOW);
    }
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Frame;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    // Menus and file dialogs run nested message loops that can close this pin.
    Rc::increment_strong_count(raw);
    let frame = Rc::from_raw(raw);
    match msg {
        WM_PAINT => paint(hwnd, &frame),
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => return HTCAPTION as LRESULT,
        WM_NCRBUTTONUP | WM_CONTEXTMENU => menu(hwnd, l, &frame),
        WM_MOUSEWHEEL => zoom(hwnd, ((w >> 16) as i16) as f64, &frame),
        WM_KEYDOWN if matches!(w as u16, VK_ESCAPE | VK_DELETE | VK_BACK) => {
            DestroyWindow(hwnd);
        }
        WM_KEYDOWN if w == b'C' as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
            report(hwnd, copy_image(&frame, hwnd));
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn paint(hwnd: HWND, frame: &Frame) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut area: RECT = zeroed();
    if !dc.is_null() && GetClientRect(hwnd, &mut area) != 0 {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = frame.width as i32;
        info.bmiHeader.biHeight = -(frame.height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, null_mut());
        StretchDIBits(dc, 0, 0, area.right, area.bottom, 0, 0,
            frame.width as i32, frame.height as i32, frame.bgra.as_ptr().cast(),
            &info, DIB_RGB_COLORS, SRCCOPY);
    }
    EndPaint(hwnd, &ps);
}

unsafe fn zoom(hwnd: HWND, delta: f64, frame: &Frame) {
    let mut bounds: RECT = zeroed();
    let mut cursor: POINT = zeroed();
    if GetWindowRect(hwnd, &mut bounds) == 0 || GetCursorPos(&mut cursor) == 0 {
        return;
    }
    let old_width = (bounds.right - bounds.left).max(1) as f64;
    let old_height = (bounds.bottom - bounds.top).max(1) as f64;
    let scale = ((old_width / frame.width as f64) * 1.12_f64.powf(delta / 120.0)).clamp(0.1, 8.0);
    let width = (frame.width as f64 * scale).round().max(1.0);
    let height = (frame.height as f64 * scale).round().max(1.0);
    let left = cursor.x as f64 - (cursor.x - bounds.left) as f64 * width / old_width;
    let top = cursor.y as f64 - (cursor.y - bounds.top) as f64 * height / old_height;
    SetWindowPos(hwnd, null_mut(), left.round() as i32, top.round() as i32,
        width as i32, height as i32, SWP_NOACTIVATE | SWP_NOZORDER);
}

unsafe fn menu(hwnd: HWND, position: LPARAM, frame: &Frame) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (command, label) in [(1, "复制图片\tCtrl+C"), (2, "另存为"), (3, "关闭贴图\tEsc")] {
        AppendMenuW(menu, MF_STRING, command, wide(label).as_ptr());
    }
    let (x, y) = if position == -1 {
        let mut bounds: RECT = zeroed();
        GetWindowRect(hwnd, &mut bounds);
        (bounds.left + (bounds.right - bounds.left) / 2, bounds.top + (bounds.bottom - bounds.top) / 2)
    } else {
        ((position as i16) as i32, ((position >> 16) as i16) as i32)
    };
    let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
    DestroyMenu(menu);
    if IsWindow(hwnd) != 0 {
        match command {
            1 => report(hwnd, copy_image(frame, hwnd)),
            2 => report(hwnd, save_image(frame, hwnd).map(|_| ())),
            3 => { DestroyWindow(hwnd); }
            _ => {}
        }
    }
}

unsafe fn report(hwnd: HWND, result: Result<(), String>) {
    if let Err(message) = result {
        MessageBoxW(hwnd, wide(&message).as_ptr(), wide("TapSnap").as_ptr(), MB_OK | MB_ICONERROR);
    }
}
