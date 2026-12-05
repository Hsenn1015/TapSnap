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
    UI::{
        Controls::EM_GETSEL,
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};

const TEXT: i32 = 1;
const COPY: i32 = 2;
const CLOSE: i32 = 3;
const TRANSLATE: i32 = 4;
const SOURCE: i32 = 5;
const DESTINATION: i32 = 6;
const POLL: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Task {
    Text,
    QuickText,
    Barcode,
    Table,
    Formula,
    Translation,
}
impl Task {
    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Text | Self::QuickText => ("文字识别", "正在识别文字…", "复制文字"),
            Self::Barcode => ("二维码 / 条码", "正在读取二维码和条码…", "复制码内容"),
            Self::Table => ("表格 CSV", "正在识别表格…", "复制 CSV"),
            Self::Formula => ("公式 LaTeX", "正在识别公式…", "复制 LaTeX"),
            Self::Translation => ("截图翻译", "正在识别原文…", "复制译文"),
        }
    }
    fn recognize(self, frame: &Frame) -> Result<String, String> {
        match self {
            Self::Text | Self::QuickText | Self::Translation => crate::ocr::read_text(frame),
            Self::Barcode => crate::ocr::barcode_text(frame),
            Self::Table => crate::ocr::table_csv(frame),
            Self::Formula => crate::ocr::formula(frame),
        }
    }
}

#[derive(Clone, Copy)]
enum Job {
    Recognize(Task),
    Translate,
}
struct Pending {
    receiver: Receiver<Result<String, String>>,
    job: Job,
    clipboard_sequence: u32,
}

unsafe fn create(task: Task) -> Result<HWND, String> {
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
        if task == Task::Translation { 545 } else { 420 },
        ptr::null_mut(),
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let control = |class: &str, id: i32, label: &str, style: u32, ex: u32| {
        let child = CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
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
            child,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
        child
    };
    let multiline = WS_TABSTOP | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32;
    let field = control(
        "EDIT",
        TEXT,
        waiting,
        multiline | ES_READONLY as u32,
        WS_EX_CLIENTEDGE,
    );
    if field.is_null() {
        DestroyWindow(window);
        return Err("无法创建结果窗口。".into());
    }
    let copy = control("BUTTON", COPY, caption, WS_TABSTOP, 0);
    EnableWindow(copy, 0);
    control("BUTTON", CLOSE, "关闭", WS_TABSTOP, 0);
    if matches!(task, Task::Text | Task::QuickText | Task::Translation) {
        let translate = control(
            "BUTTON",
            TRANSLATE,
            if task == Task::Translation {
                "翻译"
            } else {
                "翻译选中文字"
            },
            WS_TABSTOP,
            0,
        );
        EnableWindow(translate, 0);
    }
    if task == Task::Translation {
        let target = crate::translation::prepare()
            .map(|p| p.destination())
            .unwrap_or_else(|e| e);
        control("STATIC", DESTINATION, &format!("翻译服务 · {target}"), 0, 0);
        control("EDIT", SOURCE, "", multiline, WS_EX_CLIENTEDGE);
    }
    layout(window);
    if task != Task::QuickText {
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(field);
    }
    Ok(window)
}

pub(super) unsafe fn start(task: Task, frame: Frame) -> Result<(), String> {
    let window = create(task)?;
    if let Err(e) = work(window, Job::Recognize(task), move || task.recognize(&frame)) {
        DestroyWindow(window);
        return Err(e);
    }
    Ok(())
}

unsafe fn work(
    window: HWND,
    job: Job,
    run: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Result<(), String> {
    let (send, receiver) = mpsc::channel();
    let state = Box::new(Pending {
        receiver,
        job,
        clipboard_sequence: GetClipboardSequenceNumber(),
    });
    if GetWindowLongPtrW(window, GWLP_USERDATA) != 0 {
        return Err("正在处理中。".into());
    }
    SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(state) as isize);
    if SetTimer(window, POLL, 80, None) == 0 {
        clear(window);
        return Err("无法等待识别结果。".into());
    }
    if let Err(e) = thread::Builder::new()
        .name("tapsnap-recognition".into())
        .spawn(move || {
            let _ = send.send(run());
        })
    {
        KillTimer(window, POLL);
        clear(window);
        return Err(format!("无法启动识别线程：{e}"));
    }
    Ok(())
}

unsafe fn layout(window: HWND) {
    let mut r = mem::zeroed();
    GetClientRect(window, &mut r);
    let width = (r.right - 20).max(1);
    let area = (r.bottom - 62).max(1);
    let source = GetDlgItem(window, SOURCE);
    if source.is_null() {
        MoveWindow(GetDlgItem(window, TEXT), 10, 10, width, area, 1);
    } else {
        MoveWindow(GetDlgItem(window, DESTINATION), 10, 9, width, 24, 1);
        let h = ((area - 32) / 2).max(1);
        MoveWindow(source, 10, 38, width, h, 1);
        MoveWindow(
            GetDlgItem(window, TEXT),
            10,
            43 + h,
            width,
            (area - h - 32).max(1),
            1,
        );
    }
    let y = (r.bottom - 42).max(0);
    MoveWindow(GetDlgItem(window, TRANSLATE), 10, y, 125, 30, 1);
    MoveWindow(
        GetDlgItem(window, COPY),
        (r.right - 212).max(0),
        y,
        100,
        30,
        1,
    );
    MoveWindow(
        GetDlgItem(window, CLOSE),
        (r.right - 102).max(0),
        y,
        90,
        30,
        1,
    );
}

unsafe fn content(field: HWND, selected_only: bool) -> String {
    let mut buf = vec![0u16; GetWindowTextLengthW(field) as usize + 1];
    let len = GetWindowTextW(field, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let (mut first, mut end) = (0u32, 0u32);
    SendMessageW(
        field,
        EM_GETSEL,
        &mut first as *mut _ as usize,
        &mut end as *mut _ as isize,
    );
    let range = if selected_only {
        first.min(len as u32) as usize..end.min(len as u32) as usize
    } else {
        0..len
    };
    String::from_utf16_lossy(buf.get(range).unwrap_or_default())
}

unsafe fn begin_translation(window: HWND) -> Result<(), String> {
    let source = GetDlgItem(window, SOURCE);
    let marked = content(source, true);
    let text = if marked.trim().is_empty() {
        content(source, false)
    } else {
        marked
    };
    if text.trim().is_empty() {
        return Err("请输入要翻译的原文。".into());
    }
    let profile = crate::translation::prepare()?;
    let target = profile.destination();
    SetDlgItemTextW(
        window,
        DESTINATION,
        wide(&format!("翻译服务 · {target}")).as_ptr(),
    );
    SetDlgItemTextW(window, TEXT, wide("正在翻译…").as_ptr());
    EnableWindow(GetDlgItem(window, COPY), 0);
    EnableWindow(GetDlgItem(window, TRANSLATE), 0);
    // Credential and transport failures are presented in the result field by the UI thread.
    let result = work(window, Job::Translate, move || profile.translate(&text));
    if result.is_err() {
        EnableWindow(GetDlgItem(window, TRANSLATE), 1);
    }
    result
}

unsafe fn translate_click(window: HWND) -> Result<(), String> {
    if !GetDlgItem(window, SOURCE).is_null() {
        return begin_translation(window);
    }
    let selected = content(GetDlgItem(window, TEXT), true);
    if selected.trim().is_empty() {
        return Err("请先在结果中选中要翻译的文字。".into());
    }
    let translator = create(Task::Translation)?;
    SetDlgItemTextW(translator, SOURCE, wide(&selected).as_ptr());
    EnableWindow(GetDlgItem(translator, TRANSLATE), 1);
    if let Err(error) = begin_translation(translator) {
        SetDlgItemTextW(translator, TEXT, wide(&error).as_ptr());
    }
    Ok(())
}

unsafe fn poll(window: HWND) {
    let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Pending;
    let Some(state) = state.as_ref() else {
        return;
    };
    let result = match state.receiver.try_recv() {
        Ok(v) => v,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err("识别线程提前退出。".into()),
    };
    let (job, seq) = (state.job, state.clipboard_sequence);
    KillTimer(window, POLL);
    clear(window);
    let quick = matches!(job, Job::Recognize(Task::QuickText));
    if let Ok(text) = &result {
        if matches!(job, Job::Recognize(Task::Text)) && seq == GetClipboardSequenceNumber() {
            if let Ok(cfg) = crate::ocr::preferences() {
                if cfg["OcrAutoCopy"].as_bool().unwrap_or(true) {
                    let collapsed;
                    let output = if cfg["OcrCollapseNewlines"] == true {
                        collapsed = text.lines().collect::<Vec<_>>().join(" ");
                        &collapsed
                    } else {
                        text
                    };
                    let _ = crate::capture::copy_unicode(output, window);
                }
            }
        }
        if quick
            && seq == GetClipboardSequenceNumber()
            && crate::capture::copy_unicode(text, window).is_ok()
        {
            DestroyWindow(window);
            return;
        }
        if matches!(job, Job::Recognize(Task::Translation)) {
            SetDlgItemTextW(window, SOURCE, wide(text).as_ptr());
            SetDlgItemTextW(window, TEXT, ptr::null());
            EnableWindow(GetDlgItem(window, TRANSLATE), 1);
            let start = crate::translation::auto_translate_on_open().and_then(|enabled| {
                if enabled {
                    begin_translation(window)
                } else {
                    Ok(())
                }
            });
            if let Err(e) = start {
                SetDlgItemTextW(window, TEXT, wide(&e).as_ptr());
            }
            return;
        }
        SetDlgItemTextW(window, TEXT, wide(text).as_ptr());
        EnableWindow(GetDlgItem(window, COPY), 1);
    } else if let Err(error) = result {
        SetDlgItemTextW(window, TEXT, wide(&error).as_ptr());
    }
    if matches!(
        job,
        Job::Recognize(Task::Text | Task::QuickText) | Job::Translate
    ) {
        EnableWindow(GetDlgItem(window, TRANSLATE), 1);
    }
    if quick {
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
    }
}

unsafe fn clear(window: HWND) {
    let raw = SetWindowLongPtrW(window, GWLP_USERDATA, 0) as *mut Pending;
    if !raw.is_null() {
        drop(Box::from_raw(raw));
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => layout(window),
        WM_TIMER if w == POLL => poll(window),
        WM_COMMAND if (w as i32 & 0xffff) == TRANSLATE => {
            if let Err(e) = translate_click(window) {
                report(window, &e);
            }
        }
        WM_COMMAND if (w as i32 & 0xffff) == COPY => {
            if let Err(e) =
                crate::capture::copy_unicode(&content(GetDlgItem(window, TEXT), false), window)
            {
                report(window, &e);
            }
        }
        WM_COMMAND if (w as i32 & 0xffff) == CLOSE => {
            DestroyWindow(window);
        }
        WM_NCDESTROY => {
            clear(window);
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}
