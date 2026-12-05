use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};
use super::{report, wide};

const TEXT: i32 = 1;
const COPY: i32 = 2;
const CLOSE: i32 = 3;

pub(super) unsafe fn show(text: &str) -> Result<(),String> {
    let class = wide("TapSnap.Native.OcrReader");
    let module = GetModuleHandleW(ptr::null());
    let info = WNDCLASSW { lpfnWndProc:Some(proc), hInstance:module, lpszClassName:class.as_ptr(),
        hbrBackground:(COLOR_WINDOW+1) as _, hCursor:LoadCursorW(ptr::null_mut(),IDC_ARROW), ..mem::zeroed() };
    if RegisterClassW(&info) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS { return Err(std::io::Error::last_os_error().to_string()); }
    let window = CreateWindowExW(0,class.as_ptr(),wide("TapSnap · 文字识别结果").as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,CW_USEDEFAULT,650,420,ptr::null_mut(),ptr::null_mut(),module,ptr::null());
    if window.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
    let field = CreateWindowExW(WS_EX_CLIENTEDGE,wide("EDIT").as_ptr(),wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
        0,0,0,0,window,TEXT as usize as _,module,ptr::null());
    if field.is_null() { DestroyWindow(window); return Err("无法显示识别文字。".into()); }
    for (id,label) in [(COPY,"复制全部"),(CLOSE,"关闭")] {
        let hwnd = CreateWindowExW(0,wide("BUTTON").as_ptr(),wide(label).as_ptr(),WS_CHILD | WS_VISIBLE | WS_TABSTOP,0,0,0,0,
            window,id as usize as _,module,ptr::null());
        SendMessageW(hwnd,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT) as usize,1);
    }
    SendMessageW(field,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT) as usize,1);
    layout(window);
    ShowWindow(window,SW_SHOW);
    SetForegroundWindow(window);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(field);
    Ok(())
}

unsafe fn layout(window: HWND) {
    let mut bounds = mem::zeroed();
    GetClientRect(window,&mut bounds);
    let width = bounds.right.max(1);
    let height = bounds.bottom.max(1);
    MoveWindow(GetDlgItem(window,TEXT),10,10,(width-20).max(1),(height-62).max(1),1);
    MoveWindow(GetDlgItem(window,COPY),(width-212).max(0),(height-42).max(0),100,30,1);
    MoveWindow(GetDlgItem(window,CLOSE),(width-102).max(0),(height-42).max(0),90,30,1);
}

unsafe extern "system" fn proc(window:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT {
    match msg {
        WM_SIZE => layout(window),
        WM_COMMAND if (w as i32 & 0xffff) == COPY => {
            let field = GetDlgItem(window,TEXT);
            let mut buf = vec![0u16;GetWindowTextLengthW(field) as usize+1];
            let len = GetWindowTextW(field,buf.as_mut_ptr(),buf.len() as i32);
            if let Err(e) = crate::capture::copy_unicode(&String::from_utf16_lossy(&buf[..len as usize]),window) { report(window,&e); }
        }
        WM_COMMAND if (w as i32 & 0xffff) == CLOSE => { DestroyWindow(window); }
        _ => return DefWindowProcW(window,msg,w,l),
    }
    0
}
