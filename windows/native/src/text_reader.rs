use super::{report, wide};
use crate::ocr_views as views;
#[path = "ocr_workbench.rs"]
mod workbench;
const VIEW: i32 = 7;
const SRC_LANG: i32 = 8;
const DST_LANG: i32 = 9;
const SWAP: i32 = 10;
const COPY_SOURCE: i32 = 11;
const STYLE: i32 = 12;
const STYLES: &[(&str, &str, u32, u32)] = &[
    ("CleanCard", "极简分块卡片", 0xffffff, 0x282018),
    ("LiquidGlass", "液态玻璃语义胶囊", 0xfff8f4, 0x431f16),
    ("Editorial", "聚光取词取景器", 0xfefdfd, 0x292018),
    ("InlineBilingual", "原地双语嵌注", 0xf5fcff, 0x162b38),
    ("DynamicBubble", "动态悬浮气泡", 0xfbfff5, 0x233e19),
];
const LANGS: &[(&str, &str)] = &[
    ("auto", "自动"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("en", "英语"),
    ("ja", "日语"),
    ("ko", "韩语"),
    ("fr", "法语"),
    ("de", "德语"),
    ("es", "西班牙语"),
];
thread_local! {static VIEWS:std::cell::RefCell<std::collections::HashMap<usize,views::Views>>=Default::default();}
struct Answer {
    text: String,
    formats: Option<views::Views>,
}
impl From<String> for Answer {
    fn from(text: String) -> Self {
        Self {
            text,
            formats: None,
        }
    }
}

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
        Controls::{EM_GETSEL, EM_SETLIMITTEXT, EM_SETREADONLY},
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
    receiver: Receiver<Result<Answer, String>>,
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
        if task == Task::Text { 940 } else { 650 },
        if task == Task::Translation { 545 } else { 420 },
        ptr::null_mut(),
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(window).max(96);
    let ui_font = crate::ui_theme::ui_font(dpi, 13, false);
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
        let f = if ui_font.is_null() {
            GetStockObject(DEFAULT_GUI_FONT) as usize
        } else {
            ui_font as usize
        };
        SendMessageW(child, WM_SETFONT, f, 1);
        child
    };
    let multiline = WS_TABSTOP | WS_VSCROLL | WS_BORDER | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32;
    let field = control(
        "EDIT",
        TEXT,
        waiting,
        multiline | ES_READONLY as u32,
        0,
    );
    if field.is_null() {
        DestroyWindow(window);
        return Err("无法创建结果窗口。".into());
    }
    let copy = control("BUTTON", COPY, caption, BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
    EnableWindow(copy, 0);
    control("BUTTON", CLOSE, "关闭", BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
    if matches!(task, Task::Text | Task::QuickText | Task::Translation) {
        let translate = control(
            "BUTTON",
            TRANSLATE,
            if task == Task::Translation {
                "翻译"
            } else {
                "翻译选中文字"
            },
            BS_OWNERDRAW as u32 | WS_TABSTOP,
            0,
        );
        EnableWindow(translate, 0);
    }
    if task == Task::Text {
        let pick = control(
            "COMBOBOX",
            VIEW,
            "",
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
            0,
        );
        workbench::add(window, &control);
        for label in ["段落", "原图分行", "Markdown 源码", "Markdown 预览"] {
            SendMessageW(pick, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
        }
        SendMessageW(pick, CB_SETCURSEL, 0, 0);
        EnableWindow(pick, 0);
    }
    if task == Task::Translation {
        for (id, default) in [
            (SRC_LANG, "auto".to_string()),
            (
                DST_LANG,
                crate::translation::read_options()
                    .map(|o| o.target)
                    .unwrap_or_else(|_| "zh-Hans".into()),
            ),
        ] {
            let pick = control("COMBOBOX", id, "", CBS_DROPDOWNLIST as u32 | WS_TABSTOP, 0);
            for (_, name) in LANGS {
                SendMessageW(pick, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
            }
            set_language(window, id, &default);
        }
        control("BUTTON", SWAP, "互换语言", BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
        control("BUTTON", COPY_SOURCE, "复制原文", BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
        let style = control(
            "COMBOBOX",
            STYLE,
            "",
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
            0,
        );
        let prefs = crate::ocr::preferences().unwrap_or_default();
        let saved = &prefs["Translation"]["QuickTranslateStyle"];
        let idx = saved
            .as_u64()
            .map(|n| n as usize)
            .or_else(|| STYLES.iter().position(|p| Some(p.0) == saved.as_str()))
            .unwrap_or(0)
            .min(STYLES.len() - 1);
        for (_, label, _, _) in STYLES {
            SendMessageW(style, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
        }
        SendMessageW(style, CB_SETCURSEL, idx, 0);
        let target = crate::translation::prepare()
            .map(|p| p.destination())
            .unwrap_or_else(|e| e);
        control("STATIC", DESTINATION, &format!("翻译服务 · {target}"), 0, 0);
        control("EDIT", SOURCE, "", multiline, 0);
    }
    layout(window);
    crate::ui_theme::modernize_dialog(window);
    if task != Task::QuickText {
        attach_webview(window, task, waiting, caption);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        if !crate::webview_host::has_host(window) {
            SetFocus(field);
        }
    }
    Ok(window)
}

unsafe fn attach_webview(window: HWND, task: Task, waiting: &str, caption: &str) {
    let theme = if crate::ui_theme::is_dark_mode() {
        "dark"
    } else {
        "light"
    };
    let html = include_str!("ui_web/ocr_reader.html")
        .replace("__THEME__", theme)
        .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
    let attached = crate::webview_host::attach(
        window,
        html,
        Box::new(|hwnd, raw| handle_web_message(hwnd, raw)),
    );
    if !attached {
        return;
    }
    // Hide legacy Win32 child controls while keeping `TEXT` (id 1) alive for automation / `verify-ocr.ps1`.
    for id in [
        TEXT,
        COPY,
        CLOSE,
        TRANSLATE,
        SOURCE,
        DESTINATION,
        VIEW,
        SRC_LANG,
        DST_LANG,
        SWAP,
        COPY_SOURCE,
        STYLE,
        workbench::IMAGE,
        32,
        33,
        34,
        35,
        36,
    ] {
        let child = GetDlgItem(window, id);
        if !child.is_null() {
            ShowWindow(child, SW_HIDE);
        }
    }
    let (title, _, _) = task.labels();
    let mode = match task {
        Task::Text => "text",
        Task::Translation => "translation",
        _ => "simple",
    };
    let mut init = serde_json::json!({
        "type": "init",
        "mode": mode,
        "title": title,
        "waiting": waiting,
        "copyCaption": caption,
    });
    if task == Task::Translation {
        let langs: Vec<[&str; 2]> = LANGS.iter().map(|&(c, n)| [c, n]).collect();
        let styles: Vec<&str> = STYLES.iter().map(|&(_, n, _, _)| n).collect();
        let style_idx = SendDlgItemMessageW(window, STYLE, CB_GETCURSEL, 0, 0).max(0) as usize;
        let dst = crate::translation::read_options()
            .map(|o| o.target)
            .unwrap_or_else(|_| "zh-Hans".into());
        let dest_label = crate::translation::prepare()
            .map(|p| format!("翻译服务 · {}", p.destination()))
            .unwrap_or_else(|e| e);
        init["langs"] = serde_json::json!(langs);
        init["styles"] = serde_json::json!(styles);
        init["srcLang"] = serde_json::json!("auto");
        init["dstLang"] = serde_json::json!(dst);
        init["styleIndex"] = serde_json::json!(style_idx);
        init["destination"] = serde_json::json!(dest_label);
    }
    crate::webview_host::post_json(window, &init);
}

unsafe fn handle_web_message(window: HWND, raw: &str) {
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    match msg["type"].as_str().unwrap_or("") {
        "syncText" => {
            if let Some(t) = msg["text"].as_str() {
                SetDlgItemTextW(window, TEXT, wide(t).as_ptr());
            }
        }
        "copy" => {
            if let Some(t) = msg["text"].as_str() {
                let _ = crate::capture::copy_unicode(t, window);
            }
        }
        "close" => {
            DestroyWindow(window);
        }
        "openTranslate" => {
            let selected = msg["text"].as_str().unwrap_or("").trim();
            if selected.is_empty() {
                return;
            }
            if let Ok(translator) = create(Task::Translation) {
                SetDlgItemTextW(translator, SOURCE, wide(selected).as_ptr());
                EnableWindow(GetDlgItem(translator, TRANSLATE), 1);
                crate::webview_host::post_json(
                    translator,
                    &serde_json::json!({ "type": "translateSource", "text": selected }),
                );
                if let Err(error) = begin_translation(translator) {
                    SetDlgItemTextW(translator, TEXT, wide(&error).as_ptr());
                    crate::webview_host::post_json(
                        translator,
                        &serde_json::json!({ "type": "translateResult", "error": error }),
                    );
                }
            }
        }
        "translate" => {
            if let Some(t) = msg["text"].as_str() {
                SetDlgItemTextW(window, SOURCE, wide(t).as_ptr());
            }
            if let Some(src) = msg["src"].as_str() {
                set_language(window, SRC_LANG, src);
            }
            if let Some(dst) = msg["dst"].as_str() {
                set_language(window, DST_LANG, dst);
            }
            if let Err(e) = begin_translation(window) {
                crate::webview_host::post_json(
                    window,
                    &serde_json::json!({ "type": "translateResult", "error": e }),
                );
            }
        }
        "swap" => {
            let text = msg["text"].as_str().unwrap_or("").to_owned();
            SetDlgItemTextW(window, SOURCE, wide(&text).as_ptr());
            if !text.trim().is_empty() && GetWindowLongPtrW(window, GWLP_USERDATA) == 0 {
                let mut src = msg["src"].as_str().unwrap_or("auto").to_owned();
                let mut dst = msg["dst"].as_str().unwrap_or("zh-Hans").to_owned();
                if src == "auto" {
                    src = crate::translation::detect_language(&text).to_owned();
                }
                if dst == "auto" {
                    dst = if src.starts_with("zh") {
                        "en".into()
                    } else {
                        "zh-Hans".into()
                    };
                }
                set_language(window, SRC_LANG, &dst);
                set_language(window, DST_LANG, &src);
                crate::webview_host::post_json(
                    window,
                    &serde_json::json!({
                        "type": "translateSource",
                        "text": text,
                        "src": dst,
                        "dst": src,
                    }),
                );
                if let Err(e) = begin_translation(window) {
                    crate::webview_host::post_json(
                        window,
                        &serde_json::json!({ "type": "translateResult", "error": e }),
                    );
                }
            }
        }
        "saveStyle" => {
            let idx = msg["index"].as_u64().unwrap_or(0) as usize;
            SendDlgItemMessageW(window, STYLE, CB_SETCURSEL, idx.min(STYLES.len() - 1), 0);
            let _ = (|| -> Result<(), String> {
                let mut cfg = crate::ocr::preferences()?;
                if cfg.is_null() {
                    cfg = serde_json::json!({});
                }
                cfg["Translation"]["QuickTranslateStyle"] = idx.into();
                let path = crate::settings::directory()
                    .map_err(|e| e.to_string())?
                    .join("recognition.json");
                crate::settings::write_json(&path, &cfg).map_err(|e| e.to_string())
            })();
        }
        _ => {}
    }
}

pub(super) unsafe fn start(task: Task, frame: Frame) -> Result<(), String> {
    let window = create(task)?;
    if task == Task::Text {
        // Show the captured image immediately inside the preview pane even while OCR is
        // running or when no text is detected in the selected area.
        if crate::webview_host::has_host(window) {
            if let Ok(png) = crate::capture::encode_png(&frame) {
                use base64::Engine as _;
                let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
                crate::webview_host::post_json(
                    window,
                    &serde_json::json!({
                        "type": "image",
                        "imageDataUrl": format!("data:image/png;base64,{encoded}"),
                        "imgW": frame.width,
                        "imgH": frame.height,
                    }),
                );
            }
        }
        let initial = views::format(frame.clone(), &[]);
        VIEWS.with(|v| v.borrow_mut().insert(window as usize, initial));
        workbench::repaint(window);
    }
    if let Err(e) = work(window, Job::Recognize(task), move || {
        if task == Task::Text {
            let lines = crate::ocr::privacy_document(&frame)?;
            if lines.is_empty() {
                return Err("选区内没有识别到文字。".into());
            }
            let formats = views::format(frame, &lines);
            Ok(Answer {
                text: formats.text[0].clone(),
                formats: Some(formats),
            })
        } else {
            task.recognize(&frame).map(Answer::from)
        }
    }) {
        DestroyWindow(window);
        return Err(e);
    }
    Ok(())
}

unsafe fn work(
    window: HWND,
    job: Job,
    run: impl FnOnce() -> Result<Answer, String> + Send + 'static,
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
    let pad = 16;
    let width = (r.right - pad * 2).max(1);
    let area = (r.bottom - 78).max(1);
    let source = GetDlgItem(window, SOURCE);
    if !GetDlgItem(window, VIEW).is_null() {
        workbench::layout(window, r.right, r.bottom);
    } else if source.is_null() {
        let pick = GetDlgItem(window, VIEW);
        let top = if pick.is_null() {
            pad
        } else {
            MoveWindow(pick, pad, 12, 160, 120, 1);
            50
        };
        MoveWindow(
            GetDlgItem(window, TEXT),
            pad,
            top,
            width,
            (area - (top - pad)).max(1),
            1,
        );
    } else {
        MoveWindow(
            GetDlgItem(window, DESTINATION),
            pad,
            14,
            (width - 172).max(1),
            24,
            1,
        );
        MoveWindow(
            GetDlgItem(window, STYLE),
            (r.right - pad - 156).max(1),
            10,
            156,
            170,
            1,
        );
        for (id, x, w) in [
            (SRC_LANG, pad, 108),
            (SWAP, pad + 116, 88),
            (DST_LANG, pad + 212, 108),
            (COPY_SOURCE, pad + 328, 96),
        ] {
            MoveWindow(
                GetDlgItem(window, id),
                x,
                44,
                w,
                if id == SRC_LANG || id == DST_LANG {
                    250
                } else {
                    30
                },
                1,
            );
        }
        let h = ((area - 72) / 2).max(1);
        MoveWindow(source, pad, 84, width, h, 1);
        MoveWindow(
            GetDlgItem(window, TEXT),
            pad,
            92 + h,
            width,
            (area - h - 72).max(1),
            1,
        );
    }
    let y = (r.bottom - 48).max(0);
    MoveWindow(GetDlgItem(window, TRANSLATE), pad, y, 132, 34, 1);
    MoveWindow(
        GetDlgItem(window, COPY),
        (r.right - pad - 208).max(0),
        y,
        108,
        34,
        1,
    );
    MoveWindow(
        GetDlgItem(window, CLOSE),
        (r.right - pad - 92).max(0),
        y,
        92,
        34,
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

unsafe fn language(window: HWND, id: i32) -> &'static str {
    let ix = SendMessageW(GetDlgItem(window, id), CB_GETCURSEL, 0, 0) as usize;
    LANGS.get(ix).map(|pair| pair.0).unwrap_or("auto")
}
unsafe fn set_language(window: HWND, id: i32, code: &str) {
    SendMessageW(
        GetDlgItem(window, id),
        CB_SETCURSEL,
        LANGS.iter().position(|(c, _)| *c == code).unwrap_or(0),
        0,
    );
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
    let profile = crate::translation::prepare_languages(
        language(window, SRC_LANG),
        language(window, DST_LANG),
    )?;
    let target = profile.destination();
    SetDlgItemTextW(
        window,
        DESTINATION,
        wide(&format!("翻译服务 · {target}")).as_ptr(),
    );
    SetDlgItemTextW(window, TEXT, wide("正在翻译…").as_ptr());
    EnableWindow(GetDlgItem(window, COPY), 0);
    EnableWindow(GetDlgItem(window, TRANSLATE), 0);
    crate::webview_host::post_json(
        window,
        &serde_json::json!({
            "type": "translateLoading",
            "destination": format!("翻译服务 · {target}"),
        }),
    );
    // Credential and transport failures are presented in the result field by the UI thread.
    let result = work(window, Job::Translate, move || {
        profile.translate(&text).map(Answer::from)
    });
    if result.is_err() {
        EnableWindow(GetDlgItem(window, TRANSLATE), 1);
    }
    result
}

unsafe fn translate_click(window: HWND) -> Result<(), String> {
    if !GetDlgItem(window, SOURCE).is_null() {
        return begin_translation(window);
    }
    let selected = workbench::selected(window);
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
    if let Ok(answer) = result {
        let text = &answer.text;
        let mut auto_copied = false;
        let mut web_texts: Option<[String; 3]> = None;
        let mut web_rows: Vec<serde_json::Value> = Vec::new();
        if let Some(formats) = answer.formats {
            web_texts = Some(formats.text.clone());
            web_rows = formats
                .rows
                .iter()
                .map(|(t, b)| {
                    serde_json::json!({
                        "text": t,
                        "x": b.left,
                        "y": b.top,
                        "w": (b.right - b.left).max(1),
                        "h": (b.bottom - b.top).max(1),
                    })
                })
                .collect();
            VIEWS.with(|v| v.borrow_mut().insert(window as usize, formats));
            workbench::repaint(window);
            EnableWindow(GetDlgItem(window, VIEW), 1);
        }
        SendMessageW(GetDlgItem(window, TEXT), EM_SETLIMITTEXT, 0, 0);
        SendMessageW(GetDlgItem(window, TEXT), EM_SETREADONLY, 0, 0);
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
                    if crate::capture::copy_unicode(output, window).is_ok() {
                        auto_copied = true;
                    }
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
            crate::webview_host::post_json(
                window,
                &serde_json::json!({ "type": "translateSource", "text": text }),
            );
            let start = crate::translation::auto_translate_on_open().and_then(|enabled| {
                if enabled {
                    begin_translation(window)
                } else {
                    Ok(())
                }
            });
            if let Err(e) = start {
                SetDlgItemTextW(window, TEXT, wide(&e).as_ptr());
                crate::webview_host::post_json(
                    window,
                    &serde_json::json!({ "type": "translateResult", "error": e }),
                );
            }
            return;
        }
        SetDlgItemTextW(window, TEXT, wide(text).as_ptr());
        EnableWindow(GetDlgItem(window, COPY), 1);
        if matches!(job, Job::Translate) {
            crate::webview_host::post_json(
                window,
                &serde_json::json!({ "type": "translateResult", "text": text }),
            );
        } else {
            crate::webview_host::post_json(
                window,
                &serde_json::json!({
                    "type": "ocrResult",
                    "text": text,
                    "texts": web_texts,
                    "rows": web_rows,
                    "autoCopied": auto_copied,
                }),
            );
        }
    } else if let Err(error) = result {
        SetDlgItemTextW(window, TEXT, wide(&error).as_ptr());
        if matches!(job, Job::Translate) {
            crate::webview_host::post_json(
                window,
                &serde_json::json!({ "type": "translateResult", "error": error }),
            );
        } else {
            crate::webview_host::post_json(
                window,
                &serde_json::json!({ "type": "ocrResult", "error": error }),
            );
        }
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

pub(super) unsafe fn intercept(msg: &MSG) -> bool {
    workbench::intercept(msg)
}

unsafe fn clear(window: HWND) {
    let raw = SetWindowLongPtrW(window, GWLP_USERDATA, 0) as *mut Pending;
    if !raw.is_null() {
        drop(Box::from_raw(raw));
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            if crate::webview_host::has_host(window) {
                crate::webview_host::resize(window);
            } else {
                layout(window);
            }
        }
        WM_ERASEBKGND => {
            let mut client = mem::zeroed();
            GetClientRect(window, &mut client);
            crate::ui_controls::erase_canvas(w as _, client);
            return 1;
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC
            if !GetDlgItem(window, STYLE).is_null()
                && [TEXT, SOURCE, DESTINATION].contains(&GetDlgCtrlID(l as HWND)) =>
        {
            use windows_sys::Win32::Graphics::Gdi::{
                SetBkColor, SetDCBrushColor, SetTextColor, DC_BRUSH,
            };
            let idx = SendDlgItemMessageW(window, STYLE, CB_GETCURSEL, 0, 0).max(0) as usize;
            let (_, _, bg, fg) = STYLES[idx.min(STYLES.len() - 1)];
            let dc = w as _;
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            SetTextColor(dc, fg);
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(res) = crate::ui_controls::handle_ctlcolor(msg, w) {
                return res;
            }
        }
        WM_COMMAND if w as u16 as i32 == STYLE && (w >> 16) as u32 == CBN_SELCHANGE => {
            let idx = SendDlgItemMessageW(window, STYLE, CB_GETCURSEL, 0, 0).max(0) as usize;
            let save = (|| {
                let mut cfg = crate::ocr::preferences()?;
                if cfg.is_null() {
                    cfg = serde_json::json!({})
                }
                cfg["Translation"]["QuickTranslateStyle"] = idx.into();
                let path = crate::settings::directory()
                    .map_err(|e| e.to_string())?
                    .join("recognition.json");
                crate::settings::write_json(&path, &cfg).map_err(|e| e.to_string())
            })();
            if let Err(e) = save {
                report(window, &e)
            }
            for id in [SOURCE, TEXT, DESTINATION] {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                    GetDlgItem(window, id),
                    ptr::null(),
                    1,
                );
            }
        }
        WM_DRAWITEM if w as i32 == workbench::IMAGE => {
            workbench::paint(window, l);
            return 1;
        }
        WM_DRAWITEM => {
            let id = w as i32;
            let primary = id == COPY || (id == TRANSLATE && !GetDlgItem(window, SOURCE).is_null());
            if crate::ui_controls::draw_owner_button(window, l, primary) {
                return 1;
            }
        }
        WM_COMMAND if workbench::command(window, w) => {}
        message if message == workbench::LOCATE => workbench::locate_caret(window),
        WM_COMMAND if w as u16 as i32 == COPY_SOURCE => {
            if let Err(e) =
                crate::capture::copy_unicode(&content(GetDlgItem(window, SOURCE), false), window)
            {
                report(window, &e);
            }
        }
        WM_COMMAND if w as u16 as i32 == SWAP && GetWindowLongPtrW(window, GWLP_USERDATA) == 0 => {
            let text = content(GetDlgItem(window, SOURCE), false);
            if !text.trim().is_empty() {
                let mut src = language(window, SRC_LANG);
                if src == "auto" {
                    src = crate::translation::detect_language(&text)
                }
                let mut dst = language(window, DST_LANG);
                if dst == "auto" {
                    dst = if src.starts_with("zh") {
                        "en"
                    } else {
                        "zh-Hans"
                    }
                }
                set_language(window, SRC_LANG, dst);
                set_language(window, DST_LANG, src);
                if let Err(e) = begin_translation(window) {
                    report(window, &e)
                }
            }
        }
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
            crate::webview_host::detach(window);
            VIEWS.with(|all| all.borrow_mut().remove(&(window as usize)));
            clear(window);
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}
