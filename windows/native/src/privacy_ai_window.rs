use super::super::Candidate;
use super::{prepare, run, Prepared};
use crate::pixels::Frame;
use std::{
    mem, ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc,
    },
};
use windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT;
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};
const STATUS: i32 = 561;
const TEXT: i32 = 562;
const TIMER: usize = 563;
enum Event {
    Prepared(Result<Prepared, String>),
    Complete(Vec<Candidate>, Option<String>),
}
struct Stage {
    image: bool,
    data: Option<Arc<Prepared>>,
    error: Option<String>,
    out: Option<Vec<Candidate>>,
    rx: Receiver<Event>,
    tx: Sender<Event>,
    cancel: Arc<AtomicBool>,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe fn resize(h: HWND) {
    let mut r = mem::zeroed();
    GetClientRect(h, &mut r);
    for (id, x, y, w, height) in [
        (STATUS, 12, 10, r.right - 24, 78),
        (TEXT, 12, 93, r.right - 24, r.bottom - 153),
        (IDCANCEL, r.right - 254, r.bottom - 46, 100, 30),
        (IDOK, r.right - 143, r.bottom - 46, 130, 30),
    ] {
        MoveWindow(GetDlgItem(h, id), x, y, w.max(1), height.max(1), 1);
    }
}
unsafe fn paint(h: HWND, s: &Stage) {
    let mut ps = mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    if let Some(img) = s.data.as_ref().and_then(|p| p.clean.as_ref()) {
        let mut r = mem::zeroed();
        GetClientRect(h, &mut r);
        let w = r.right - 24;
        let height = r.bottom - 153;
        let ratio = (w as f64 / img.width as f64)
            .min(height as f64 / img.height as f64)
            .max(0.0);
        let dw = (img.width as f64 * ratio) as i32;
        let dh = (img.height as f64 * ratio) as i32;
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: img.width as i32,
            biHeight: -(img.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..mem::zeroed()
        };
        StretchDIBits(
            dc,
            12 + (w - dw) / 2,
            93 + (height - dh) / 2,
            dw,
            dh,
            0,
            0,
            img.width as i32,
            img.height as i32,
            img.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    EndPaint(h, &ps);
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            h,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return 1;
    }
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Stage;
    if p.is_null() {
        return DefWindowProcW(h, msg, w, l);
    }
    match msg {
        WM_SIZE => {
            resize(h);
            0
        }
        WM_PAINT => {
            paint(h, &*p);
            0
        }
        WM_TIMER if w == TIMER => {
            let s = &mut *p;
            match s.rx.try_recv() {
                Ok(Event::Prepared(Ok(data))) => {
                    let detail = if s.image {
                        format!("以下脱敏图像将分 {} 块发送。", data.tiles.len())
                    } else {
                        format!(
                            "下方为全部将发送的 OCR 文本，共 {} 批。",
                            data.batches.len()
                        )
                    };
                    let status = format!(
                        "模型 {}　服务 {}\r\n{} 请检查仍可见的内容，再决定是否发送。",
                        data.model, data.url, detail
                    );
                    SetDlgItemTextW(h, STATUS, wide(&status).as_ptr());
                    if !s.image {
                        let edit = GetDlgItem(h, TEXT);
                        let text = data.preview_text();
                        SendMessageW(edit, EM_SETLIMITTEXT, text.encode_utf16().count() + 1, 0);
                        SetWindowTextW(edit, wide(&text).as_ptr());
                        ShowWindow(edit, SW_SHOW);
                    }
                    s.data = Some(Arc::new(data));
                    EnableWindow(GetDlgItem(h, IDOK), 1);
                    InvalidateRect(h, ptr::null(), 0);
                }
                Ok(Event::Complete(c, error)) => {
                    s.out = Some(c);
                    s.error = error;
                    DestroyWindow(h);
                }
                Ok(Event::Prepared(Err(e))) => {
                    s.error = Some(e);
                    DestroyWindow(h);
                }
                Err(TryRecvError::Disconnected) => {
                    s.error = Some("AI 补查任务中断。".into());
                    DestroyWindow(h);
                }
                Err(TryRecvError::Empty) => {}
            }
            0
        }
        WM_COMMAND if w as u16 as i32 == IDCANCEL => {
            DestroyWindow(h);
            0
        }
        WM_COMMAND if w as u16 as i32 == IDOK => {
            let s = &mut *p;
            if let Some(data) = s.data.take() {
                EnableWindow(GetDlgItem(h, IDOK), 0);
                SetDlgItemTextW(h, STATUS, wide("正在等待模型返回补查结果…").as_ptr());
                let tx = s.tx.clone();
                let cancel = s.cancel.clone();
                if let Err(e) = std::thread::Builder::new()
                    .name("TapSnap AI review".into())
                    .spawn(move || {
                        let mut found = data.local.clone();
                        let failure = run(&data, &cancel, &mut found).err();
                        let _ = tx.send(Event::Complete(found, failure));
                    })
                {
                    s.error = Some(e.to_string());
                    DestroyWindow(h);
                }
            }
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}

pub(crate) fn review(frame: Frame, owner: HWND, image: bool) -> Result<Option<Frame>, String> {
    let cfg = crate::ocr::preferences()?;
    super::endpoint(
        cfg["AiEndpoint"].as_str().unwrap_or(""),
        cfg["AiModel"].as_str().unwrap_or(""),
    )?;
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut stage = Stage {
        image,
        data: None,
        error: None,
        out: None,
        rx,
        tx: tx.clone(),
        cancel: cancel.clone(),
    };
    let image_source = Arc::new(frame);
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = wide("TapSnap.Native.AiPrivacyConsent");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let h = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("TapSnap · AI 隐私补查发送预览").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            850.min(GetSystemMetrics(SM_CXSCREEN)),
            610.min(GetSystemMetrics(SM_CYSCREEN)),
            owner,
            ptr::null_mut(),
            instance,
            (&mut stage as *mut Stage).cast(),
        );
        if h.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        for (kind, label, id, style) in [
            (
                "STATIC",
                "正在本机识别并预先遮盖敏感内容…",
                STATUS,
                WS_VISIBLE,
            ),
            (
                "EDIT",
                "",
                TEXT,
                ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL | WS_TABSTOP | WS_BORDER,
            ),
            ("BUTTON", "取消", IDCANCEL, WS_VISIBLE | WS_TABSTOP),
            (
                "BUTTON",
                if image {
                    "同意发送图片"
                } else {
                    "同意发送文字"
                },
                IDOK,
                WS_VISIBLE | WS_TABSTOP,
            ),
        ] {
            let c = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | style,
                0,
                0,
                1,
                1,
                h,
                id as usize as _,
                instance,
                ptr::null(),
            );
            if c.is_null() {
                DestroyWindow(h);
                return Err("无法显示 AI 补查预览控件。".into());
            }
            SendMessageW(c, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
        }
        EnableWindow(GetDlgItem(h, IDOK), 0);
        resize(h);
        if SetTimer(h, TIMER, 70, None) == 0 {
            DestroyWindow(h);
            return Err("无法启动 AI 补查预览。".into());
        }
        let source = image_source.clone();
        let stop = cancel.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("TapSnap AI preflight".into())
            .spawn(move || {
                let result = prepare(&source, image, cfg, &stop);
                drop(source);
                let _ = tx.send(Event::Prepared(result));
            })
        {
            DestroyWindow(h);
            return Err(e.to_string());
        }
        let restore = !owner.is_null() && EnableWindow(owner, 0) == 0;
        crate::ui_theme::modernize_dialog(h);
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
        SetFocus(GetDlgItem(h, IDCANCEL));
        let mut msg: MSG = mem::zeroed();
        while IsWindow(h) != 0 {
            let status = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if status <= 0 {
                if status == 0 {
                    PostQuitMessage(msg.wParam as i32)
                }
                DestroyWindow(h);
                break;
            }
            if IsDialogMessageW(h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        cancel.store(true, Ordering::Relaxed);
        if restore && IsWindow(owner) != 0 {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
        }
    }
    if let Some(e) = stage.error {
        if stage.out.is_none() {
            return Err(e);
        }
        unsafe {
            MessageBoxW(
                owner,
                wide(&format!("{e}\n本机和已返回的候选项已保留，可以继续复核。")).as_ptr(),
                wide("AI 补查未完成").as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
    if let Some(c) = stage.out {
        let f = Arc::try_unwrap(image_source).map_err(|_| "本机图像处理尚未结束。")?;
        let c = crate::privacy::prepare(c, f.width, f.height);
        return crate::review::known(f, c, owner);
    }
    Ok(None)
}
