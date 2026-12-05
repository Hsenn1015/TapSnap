use super::{report, wide};
use crate::pixels::Frame;
use std::{
    mem, ptr,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::{DataExchange::GetClipboardSequenceNumber, LibraryLoader::GetModuleHandleW},
    UI::WindowsAndMessaging::*,
};

const TEXT: i32 = 1;
const COPY: i32 = 2;
const CLOSE: i32 = 3;
const POLL: usize = 1;

#[derive(Clone, Copy)]
pub(super) enum Task {
    Text,
    QuickText,
    Barcode,
    Table,
    Formula,
}

impl Task {
    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Text | Self::QuickText => ("文字识别", "正在识别文字…", "复制文字"),
            Self::Barcode => ("二维码 / 条码", "正在读取二维码和条码…", "复制码内容"),
            Self::Table => ("表格 CSV", "正在识别表格…", "复制 CSV"),
            Self::Formula => ("公式 LaTeX", "正在识别公式…", "复制 LaTeX"),
        }
    }
    fn recognize(self, frame: &Frame) -> Result<String, String> {
        match self {
            Self::Text | Self::QuickText => crate::ocr::read_text(frame),
            Self::Barcode => crate::ocr::barcode_text(frame),
            Self::Table => crate::ocr::table_csv(frame),
            Self::Formula => crate::ocr::formula(frame),
        }
    }
}

struct Pending {
    receiver: Receiver<Result<String, String>>,
    task: Task,
    clipboard_sequence: u32,
}

pub(super) unsafe fn start(task: Task, frame: Frame) -> Result<(), String> {
    let (title, waiting, caption) = task.labels();
    let class = wide("TapSnap.Native.OcrReader");
    let module = GetModuleHandleW(ptr::null());
    let info = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        ..mem::zeroed()
    };
    if RegisterClassW(&info) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let window = CreateWindowExW(
        0,
        class.as_ptr(),
        wide(&format!("TapSnap · {title}")).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        650,
        420,
        ptr::null_mut(),
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let field = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        wide("EDIT").as_ptr(),
        wide(waiting).as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32,
        0,
        0,
        0,
        0,
        window,
        TEXT as usize as _,
        module,
        ptr::null(),
    );
    if field.is_null() {
        DestroyWindow(window);
        return Err("无法显示识别结果。".into());
    }
    for (id, label) in [(COPY, caption), (CLOSE, "关闭")] {
        let hwnd = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            0,
            0,
            0,
            0,
            window,
            id as usize as _,
            module,
            ptr::null(),
        );
        SendMessageW(
            hwnd,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
    }
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(GetDlgItem(window, COPY), 0);
    SendMessageW(
        field,
        WM_SETFONT,
        GetStockObject(DEFAULT_GUI_FONT) as usize,
        1,
    );
    let (send, receiver) = mpsc::channel();
    let pending = Box::new(Pending {
        receiver,
        task,
        clipboard_sequence: GetClipboardSequenceNumber(),
    });
    SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(pending) as isize);
    if SetTimer(window, POLL, 80, None) == 0 {
        DestroyWindow(window);
        return Err("无法等待识别结果。".into());
    }
    if let Err(e) = thread::Builder::new()
        .name("tapsnap-recognition".into())
        .spawn(move || {
            let _ = send.send(task.recognize(&frame));
        })
    {
        DestroyWindow(window);
        return Err(format!("无法启动识别线程：{e}"));
    }
    layout(window);
    if !matches!(task, Task::QuickText) {
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(field);
    }
    Ok(())
}

unsafe fn layout(window: HWND) {
    let mut bounds = mem::zeroed();
    GetClientRect(window, &mut bounds);
    let width = bounds.right.max(1);
    let height = bounds.bottom.max(1);
    MoveWindow(
        GetDlgItem(window, TEXT),
        10,
        10,
        (width - 20).max(1),
        (height - 62).max(1),
        1,
    );
    MoveWindow(
        GetDlgItem(window, COPY),
        (width - 212).max(0),
        (height - 42).max(0),
        100,
        30,
        1,
    );
    MoveWindow(
        GetDlgItem(window, CLOSE),
        (width - 102).max(0),
        (height - 42).max(0),
        90,
        30,
        1,
    );
}

unsafe fn poll(window: HWND) {
    let pending = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Pending;
    let Some(state) = pending.as_ref() else {
        return;
    };
    let result = match state.receiver.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("识别线程提前退出。".into()),
    };
    KillTimer(window, POLL);
    let quick = matches!(state.task, Task::QuickText);
    let seq = state.clipboard_sequence;
    clear_pending(window);
    match result {
        Ok(text) => {
            if quick
                && seq == GetClipboardSequenceNumber()
                && crate::capture::copy_unicode(&text, window).is_ok()
            {
                DestroyWindow(window);
                return;
            }
            SetDlgItemTextW(window, TEXT, wide(&text).as_ptr());
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                GetDlgItem(window, COPY),
                1,
            );
        }
        Err(e) => {
            SetDlgItemTextW(window, TEXT, wide(&e).as_ptr());
        }
    }
    if quick {
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
    }
}

unsafe fn clear_pending(window: HWND) {
    let state = SetWindowLongPtrW(window, GWLP_USERDATA, 0) as *mut Pending;
    if !state.is_null() {
        drop(Box::from_raw(state));
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => layout(window),
        WM_TIMER if w == POLL => poll(window),
        WM_COMMAND if (w as i32 & 0xffff) == COPY => {
            let field = GetDlgItem(window, TEXT);
            let mut buf = vec![0u16; GetWindowTextLengthW(field) as usize + 1];
            let len = GetWindowTextW(field, buf.as_mut_ptr(), buf.len() as i32);
            if let Err(e) = crate::capture::copy_unicode(
                &String::from_utf16_lossy(&buf[..len as usize]),
                window,
            ) {
                report(window, &e);
            }
        }
        WM_COMMAND if (w as i32 & 0xffff) == CLOSE => {
            DestroyWindow(window);
        }
        WM_NCDESTROY => {
            clear_pending(window);
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}
