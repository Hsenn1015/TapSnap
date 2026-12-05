use std::{mem, ptr};
use windows_sys::{w, Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::{EnableWindow, SetFocus}, WindowsAndMessaging::*},
}};
use crate::pixels::Frame;

struct Preview<'a> {
    frame: &'a Frame,
    accepted: bool,
}

unsafe extern "system" fn proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCCREATE => {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            1
        }
        WM_PAINT => {
            let mut ps = mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Preview;
            if let Some(state) = state.as_ref() {
                let mut bounds: RECT = mem::zeroed();
                GetClientRect(hwnd, &mut bounds);
                let image = state.frame;
                let width = bounds.right.max(1);
                let height = (bounds.bottom - 88).max(1);
                let scale = (width as f64 / image.width as f64).min(height as f64 / image.height as f64);
                let w = (image.width as f64 * scale) as i32;
                let h = (image.height as f64 * scale) as i32;
                let mut info: BITMAPINFO = mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER { biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: image.width as i32, biHeight: -(image.height as i32), biPlanes: 1,
                    biBitCount: 32, biCompression: BI_RGB, ..mem::zeroed() };
                StretchDIBits(dc, (width-w)/2, (height-h)/2, w,h, 0,0,image.width as i32,image.height as i32,
                    image.bgra.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_COMMAND if wparam as u16 == IDOK as u16 || wparam as u16 == IDCANCEL as u16 => {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview;
            if let Some(state) = state.as_mut() { state.accepted = wparam as u16 == IDOK as u16; }
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

pub fn confirm(frame: &Frame, owner: HWND) -> Result<bool, String> {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = w!("TapSnap.Native.PrivacyReview");
        let definition = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: class,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW), hbrBackground: (COLOR_WINDOW+1) as _,
            ..mem::zeroed() };
        if RegisterClassW(&definition) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut state = Preview { frame, accepted: false };
        let window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_CONTROLPARENT, class, w!("TapSnap · 检查输出图像"),
            WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN, CW_USEDEFAULT,CW_USEDEFAULT,
            820.min(GetSystemMetrics(SM_CXSCREEN)), 600.min(GetSystemMetrics(SM_CYSCREEN)),
            owner, ptr::null_mut(), instance, (&mut state as *mut Preview).cast());
        if window.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
        let mut r = mem::zeroed();
        GetClientRect(window, &mut r);
        let add = |class, text, style, id: i32, x, y, w,h| {
            let child = CreateWindowExW(0, class, text, WS_CHILD | WS_VISIBLE | style, x,y,w,h, window, id as usize as _,instance,ptr::null());
            SendMessageW(child, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
            child
        };
        add(w!("STATIC"),w!("已按设置检查手机号和邮箱。请检查其余敏感信息，必要时返回选区手动遮盖。"),0,0,12,r.bottom-80,r.right-24,36);
        let back = add(w!("BUTTON"),w!("返回编辑"), WS_TABSTOP, IDCANCEL, r.right-224,r.bottom-38,100,28);
        let approve = add(w!("BUTTON"),w!("确认输出"), WS_TABSTOP, IDOK, r.right-112,r.bottom-38,100,28);
        if back.is_null() || approve.is_null() { DestroyWindow(window); return Err("无法显示输出检查按钮。".into()); }
        let was_enabled = EnableWindow(owner, 0) == 0;
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(back);
        let mut msg: MSG = mem::zeroed();
        while IsWindow(window) != 0 {
            let status = GetMessageW(&mut msg,ptr::null_mut(),0,0);
            if status <= 0 {
                if status == 0 { PostQuitMessage(msg.wParam as i32); }
                DestroyWindow(window);
                break;
            }
            if IsDialogMessageW(window,&msg) == 0 { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        if was_enabled && IsWindow(owner) != 0 { EnableWindow(owner,1); SetForegroundWindow(owner); }
        Ok(state.accepted)
    }
}
