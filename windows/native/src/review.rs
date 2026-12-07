use crate::{pixels::Frame, privacy::Candidate};
use std::{
    mem, ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};
use windows_sys::{
    w,
    Win32::{
        Foundation::{
            GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM,
        },
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            WindowsAndMessaging::*,
        },
    },
};

const LIST: i32 = 501;
const MASK: i32 = 502;
const IGNORE: i32 = 503;
const ALL: i32 = 504;
const STATUS: i32 = 505;
const TIMER: usize = 506;
type Scan = (Frame, Result<Vec<Candidate>, String>);

struct Preview {
    rx: Receiver<Scan>,
    frame: Option<Frame>,
    candidates: Vec<Candidate>,
    pending: Vec<bool>,
    accepted: bool,
    explicit: bool,
    scan_error: Option<String>,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe fn layout(hwnd: HWND) -> (i32, i32, i32) {
    let mut r = mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let w = r.right;
    let h = r.bottom;
    let sidebar = (w / 3).clamp(140, 260);
    for (id, x, y, width, height) in [
        (LIST, w - sidebar + 4, 10, sidebar - 14, h - 136),
        (MASK, w - sidebar + 4, h - 117, (sidebar - 20) / 2, 26),
        (IGNORE, w - sidebar / 2 + 2, h - 117, (sidebar - 20) / 2, 26),
        (ALL, w - sidebar + 4, h - 84, sidebar - 14, 26),
        (STATUS, 12, h - 49, (w - 248).max(30), 44),
        (IDCANCEL, w - 230, h - 42, 102, 30),
        (IDOK, w - 117, h - 42, 106, 30),
    ] {
        MoveWindow(GetDlgItem(hwnd, id), x, y, width.max(1), height.max(1), 1);
    }
    (w, h, sidebar)
}
unsafe fn refresh(hwnd: HWND, s: &Preview, active: usize) {
    let list = GetDlgItem(hwnd, LIST);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for (i, c) in s.candidates.iter().enumerate() {
        let status = if s.pending[i] {
            "待确认"
        } else if c.selected {
            "遮盖"
        } else {
            "忽略"
        };
        SendMessageW(
            list,
            LB_ADDSTRING,
            0,
            wide(&format!("{} · {} · {}", i + 1, c.label, status)).as_ptr() as isize,
        );
    }
    if !s.candidates.is_empty() {
        SendMessageW(list, LB_SETCURSEL, active.min(s.candidates.len() - 1), 0);
    }
    let pending = s.pending.iter().filter(|v| **v).count();
    let msg = if let Some(e) = &s.scan_error {
        format!("本机扫描未完成：{e} 请手动检查图像，或返回编辑。")
    } else if s.frame.is_none() {
        "正在本机检查图像…".into()
    } else if s.candidates.is_empty() {
        "当前规则未识别到敏感区域。".into()
    } else {
        format!("识别到 {} 项，{} 项待确认。", s.candidates.len(), pending)
    };
    SetWindowTextW(GetDlgItem(hwnd, STATUS), wide(&msg).as_ptr());
    EnableWindow(
        GetDlgItem(hwnd, IDOK),
        (s.frame.is_some() && pending == 0) as i32,
    );
    SetWindowTextW(
        GetDlgItem(hwnd, IDOK),
        wide(if s.scan_error.is_some() {
            "已手动检查"
        } else {
            "确认输出"
        })
        .as_ptr(),
    );
    for id in [MASK, IGNORE, ALL] {
        EnableWindow(
            GetDlgItem(hwnd, id),
            if id == ALL {
                pending > 0
            } else {
                !s.candidates.is_empty()
            } as i32,
        );
    }
    InvalidateRect(hwnd, ptr::null(), 1);
}
unsafe fn paint(hwnd: HWND, state: &Preview) {
    let mut ps = mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut r = mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let w = r.right - (r.right / 3).clamp(140, 260) - 12;
    let h = r.bottom - 66;
    if let Some(f) = &state.frame {
        let scale = (w as f64 / f.width as f64)
            .min(h as f64 / f.height as f64)
            .max(0.0);
        let dw = (f.width as f64 * scale) as i32;
        let dh = (f.height as f64 * scale) as i32;
        let x = (w - dw) / 2 + 4;
        let y = (h - dh) / 2 + 5;
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: f.width as i32,
            biHeight: -(f.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..mem::zeroed()
        };
        StretchDIBits(
            dc,
            x,
            y,
            dw,
            dh,
            0,
            0,
            f.width as i32,
            f.height as i32,
            f.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        let focus = SendMessageW(GetDlgItem(hwnd, LIST), LB_GETCURSEL, 0, 0);
        for (i, c) in state.candidates.iter().enumerate() {
            let b = c.bounds;
            let rect = RECT {
                left: x + (b.left as f64 * scale).floor() as i32,
                right: x + (b.right as f64 * scale).ceil() as i32,
                top: y + (b.top as f64 * scale).floor() as i32,
                bottom: y + (b.bottom as f64 * scale).ceil() as i32,
            };
            if c.selected {
                FillRect(dc, &rect, GetStockObject(BLACK_BRUSH));
            }
            if state.pending[i] || focus == i as isize {
                let brush = CreateSolidBrush(if focus == i as isize {
                    0x00d29b00
                } else {
                    0x001c76e2
                });
                FrameRect(dc, &rect, brush);
                DeleteObject(brush);
            }
        }
    }
    EndPaint(hwnd, &ps);
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return 1;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match msg {
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_PAINT => {
            paint(hwnd, &*ptr);
            0
        }
        WM_TIMER if w == TIMER => {
            let s = &mut *ptr;
            match s.rx.try_recv() {
                Ok((frame, result)) => {
                    KillTimer(hwnd, TIMER);
                    s.frame = Some(frame);
                    match result {
                        Ok(candidates) => {
                            s.candidates = candidates;
                            s.pending = s.candidates.iter().map(|c| !c.selected).collect();
                            // Strong detections need no additional approval on ordinary output.
                            if !s.explicit && !s.pending.contains(&true) {
                                s.accepted = true;
                                DestroyWindow(hwnd);
                                return 0;
                            }
                        }
                        Err(e) => s.scan_error = Some(e),
                    }
                    refresh(hwnd, s, 0);
                }
                Err(TryRecvError::Disconnected) => {
                    KillTimer(hwnd, TIMER);
                    s.scan_error = Some("隐私扫描进程已结束。".into());
                    refresh(hwnd, s, 0);
                }
                Err(TryRecvError::Empty) => {}
            }
            0
        }
        WM_COMMAND => {
            let id = w as u16 as i32;
            let s = &mut *ptr;
            match id {
                IDCANCEL => {
                    DestroyWindow(hwnd);
                }
                IDOK if s.frame.is_some() && !s.pending.contains(&true) => {
                    s.accepted = true;
                    DestroyWindow(hwnd);
                }
                MASK | IGNORE | ALL => {
                    let selected = SendMessageW(GetDlgItem(hwnd, LIST), LB_GETCURSEL, 0, 0);
                    if id == ALL {
                        for (i, c) in s.candidates.iter_mut().enumerate() {
                            if s.pending[i] {
                                c.selected = true;
                                s.pending[i] = false;
                            }
                        }
                    } else if selected >= 0 {
                        let i = selected as usize;
                        if let Some(c) = s.candidates.get_mut(i) {
                            c.selected = id == MASK;
                            s.pending[i] = false;
                        }
                    }
                    let active = s
                        .pending
                        .iter()
                        .position(|p| *p)
                        .unwrap_or(selected.max(0) as usize);
                    refresh(hwnd, s, active);
                }
                LIST => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

pub fn review(
    frame: Frame,
    settings: serde_json::Value,
    owner: HWND,
    explicit: bool,
) -> Result<Option<Frame>, String> {
    show(frame, owner, explicit, move |f, token| {
        crate::ocr::privacy_candidates(f, &settings, token)
    })
}

pub(crate) fn known(
    frame: Frame,
    candidates: Vec<Candidate>,
    owner: HWND,
) -> Result<Option<Frame>, String> {
    show(frame, owner, true, move |_, _| Ok(candidates))
}

fn show(
    frame: Frame,
    owner: HWND,
    explicit: bool,
    scan: impl FnOnce(&Frame, &AtomicBool) -> Result<Vec<Candidate>, String> + Send + 'static,
) -> Result<Option<Frame>, String> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let token = cancel.clone();
    let mut state = Preview {
        rx,
        frame: None,
        candidates: vec![],
        pending: vec![],
        accepted: false,
        explicit,
        scan_error: None,
    };
    unsafe {
        let class = w!("TapSnap.Native.PrivacyReview");
        let instance = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_CONTROLPARENT,
            class,
            w!("TapSnap · 隐私打码复核"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            900.min(GetSystemMetrics(SM_CXSCREEN)),
            660.min(GetSystemMetrics(SM_CYSCREEN)),
            owner,
            ptr::null_mut(),
            instance,
            (&mut state as *mut Preview).cast(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        for (kind, label, id, style) in [
            (
                "LISTBOX",
                "",
                LIST,
                WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
            ),
            ("BUTTON", "遮盖", MASK, WS_TABSTOP),
            ("BUTTON", "忽略", IGNORE, WS_TABSTOP),
            ("BUTTON", "遮盖全部待确认项", ALL, WS_TABSTOP),
            ("STATIC", "", STATUS, 0),
            ("BUTTON", "返回编辑", IDCANCEL, WS_TABSTOP),
            ("BUTTON", "确认输出", IDOK, WS_TABSTOP),
        ] {
            let control = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(label).as_ptr(),
                style | WS_CHILD | WS_VISIBLE,
                0,
                0,
                1,
                1,
                hwnd,
                id as usize as _,
                instance,
                ptr::null(),
            );
            if control.is_null() {
                DestroyWindow(hwnd);
                return Err("无法创建隐私复核控件。".into());
            }
            SendMessageW(
                control,
                WM_SETFONT,
                GetStockObject(DEFAULT_GUI_FONT) as usize,
                0,
            );
        }
        layout(hwnd);
        refresh(hwnd, &state, 0);
        if SetTimer(hwnd, TIMER, 65, None) == 0 {
            DestroyWindow(hwnd);
            return Err("无法启动隐私复核窗口。".into());
        }
        if let Err(e) = std::thread::Builder::new()
            .name("TapSnap privacy".into())
            .spawn(move || {
                let result = scan(&frame, &token);
                let _ = tx.send((frame, result));
            })
        {
            DestroyWindow(hwnd);
            return Err(e.to_string());
        }
        let restore = !owner.is_null() && EnableWindow(owner, 0) == 0;
        crate::ui_theme::modernize_dialog(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(GetDlgItem(hwnd, IDCANCEL));
        let mut message = mem::zeroed();
        while IsWindow(hwnd) != 0 {
            let status = GetMessageW(&mut message, ptr::null_mut(), 0, 0);
            if status <= 0 {
                if status == 0 {
                    PostQuitMessage(message.wParam as i32)
                }
                DestroyWindow(hwnd);
                break;
            }
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        cancel.store(true, Ordering::Relaxed);
        if restore && IsWindow(owner) != 0 {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
        }
    }
    if state.accepted {
        if let Some(mut frame) = state.frame {
            crate::privacy::apply(&mut frame, &state.candidates);
            return Ok(Some(frame));
        }
    }
    Ok(None)
}
