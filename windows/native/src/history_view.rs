use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_DELETE,
    VK_ESCAPE, VK_RETURN,
};

const QUERY: usize = 41;
const FILTER: usize = 42;
const LIST: usize = 43;
const TEXT: usize = 44;
const COPY: usize = 45;
const PIN: usize = 46;
const TOGGLE: usize = 47;
const EDIT: usize = 48;
const REMOVE: usize = 49;
const CLEAR: usize = 50;
const GALLERY: usize = 51;
const OCR: usize = 52;
const UPDATED: u32 = WM_APP + 62;

struct Row {
    id: String,
    label: String,
    image: Option<String>,
    pinned: bool,
    date: String,
    dims: String,
    snippet: String,
}
struct View {
    folder: PathBuf,
    gallery: bool,
    gallery_theme: Cell<u8>,
    limit: usize,
    rows: RefCell<Vec<Row>>,
    preview: RefCell<Option<Rc<Frame>>>,
    miniatures: RefCell<HashMap<String, Rc<Frame>>>,
    thumb_b64: RefCell<HashMap<String, String>>,
    syncing: Cell<bool>,
    zoom: Cell<f64>,
    pan: Cell<(f64, f64)>,
    drag: Cell<Option<(POINT, (f64, f64))>>,
}

fn class(gallery: bool) -> Vec<u16> {
    wide(if gallery {
        "TapSnap.Rust.Gallery"
    } else {
        "TapSnap.Rust.History"
    })
}

pub(super) unsafe fn notify() {
    for gallery in [false, true] {
        let hwnd = FindWindowW(class(gallery).as_ptr(), null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, UPDATED, 0, 0);
        }
    }
}

pub(super) unsafe fn open(owner: HWND, gallery: bool) -> Result<(), String> {
    let class = class(gallery);
    let existing = FindWindowW(class.as_ptr(), null());
    if !existing.is_null() {
        if gallery {
            DestroyWindow(existing);
        } else {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        return Ok(());
    }
    let folder = folder().map_err(|e| e.to_string())?;
    load(&folder).map_err(|e| e.to_string())?;
    let instance = GetModuleHandleW(null());
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let prefs = directory()
        .and_then(|d| read_json(&d.join("settings.json")))
        .unwrap_or(Value::Null);
    let n = prefs["GalleryMaxItems"].as_u64().unwrap_or(6);
    let gallery_theme = prefs["GalleryTheme"].as_u64().unwrap_or(0) as u8;
    let view = Rc::new(View {
        folder,
        gallery,
        gallery_theme: Cell::new(gallery_theme),
        limit: if n == 0 { 6 } else { n.clamp(3, 12) as usize },
        rows: RefCell::new(Vec::new()),
        preview: RefCell::new(None),
        miniatures: RefCell::new(HashMap::new()),
        thumb_b64: RefCell::new(HashMap::new()),
        syncing: Cell::new(false),
        zoom: Cell::new(1.0),
        pan: Cell::new((0.0, 0.0)),
        drag: Cell::new(None),
    });
    let (mut x, mut y, mut width, mut height) = (CW_USEDEFAULT, CW_USEDEFAULT, 940, 620);
    if gallery {
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            let a = mi.rcWork;
            width = 300.min(a.right - a.left);
            height = (a.bottom - a.top).min(850);
            x = if prefs["GalleryEdge"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("left"))
            {
                a.left
            } else {
                a.right - width
            };
            y = a.top;
        }
    }
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | if gallery { WS_EX_TOPMOST } else { 0 },
        class.as_ptr(),
        wide(if gallery {
            "TapSnap · 侧边画廊"
        } else {
            "TapSnap · 剪贴板历史"
        })
        .as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        x,
        y,
        width,
        height,
        owner,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let raw = Rc::into_raw(Rc::clone(&view));
    SetLastError(0);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
    if GetLastError() != 0 {
        drop(Rc::from_raw(raw));
        DestroyWindow(hwnd);
        return Err("无法初始化剪贴板历史".into());
    }
    let controls = [
        (QUERY, "EDIT", "", WS_BORDER | ES_AUTOHSCROLL as u32),
        (FILTER, "COMBOBOX", "", CBS_DROPDOWNLIST as u32),
        (
            LIST,
            "LISTBOX",
            "",
            WS_BORDER
                | WS_VSCROLL
                | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_HASSTRINGS) as u32
                | if gallery {
                    LBS_OWNERDRAWFIXED as u32
                } else {
                    0
                },
        ),
        (
            TEXT,
            "EDIT",
            "",
            WS_BORDER
                | WS_VSCROLL
                | (ES_AUTOHSCROLL | ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
        ),
        (COPY, "BUTTON", "复制", 0),
        (PIN, "BUTTON", "贴到桌面", 0),
        (TOGGLE, "BUTTON", "固定 / 取消", 0),
        (EDIT, "BUTTON", "标注", 0),
        (REMOVE, "BUTTON", "删除", 0),
        (CLEAR, "BUTTON", "清空未固定", 0),
        (GALLERY, "BUTTON", "侧边画廊", 0),
    ];
    for (id, kind, label, style) in controls {
        if gallery && !matches!(id, LIST | COPY | PIN | EDIT) {
            continue;
        }
        let control = CreateWindowExW(
            0,
            wide(kind).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_TABSTOP | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            hwnd,
            id as HMENU,
            instance,
            null(),
        );
        if control.is_null() {
            let e = std::io::Error::last_os_error();
            DestroyWindow(hwnd);
            return Err(e.to_string());
        }
        SendMessageW(
            control,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
    }
    if !gallery {
        let combo = GetDlgItem(hwnd, FILTER as i32);
        for name in ["全部", "图片", "文字", "已固定"] {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
        SendMessageW(
            GetDlgItem(hwnd, QUERY as i32),
            0x1501,
            0,
            wide("搜索文字、日期或图片尺寸").as_ptr() as isize,
        );
    }
    layout(hwnd, &view);
    if let Err(e) = refresh(hwnd, &view) {
        DestroyWindow(hwnd);
        return Err(e);
    }
    crate::ui_theme::modernize_dialog(hwnd);
    if !gallery {
        attach_webview(hwnd, &view);
    }
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    if !crate::webview_host::has_host(hwnd) {
        SetFocus(GetDlgItem(hwnd, if gallery { LIST } else { QUERY } as i32));
    }
    Ok(())
}

unsafe fn attach_webview(hwnd: HWND, view: &View) {
    let theme = if crate::ui_theme::is_dark_mode() {
        "dark"
    } else {
        "light"
    };
    let html = include_str!("ui_web/history.html")
        .replace("__THEME__", theme)
        .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
    if crate::webview_host::attach(
        hwnd,
        html,
        Box::new(|win, raw| handle_web_message(win, raw)),
    ) {
        // Hide legacy Win32 child controls while keeping them alive & synced for
        // automation compatibility (GetDlgItem / WM_CHAR / LB_GETCOUNT / WM_COMMAND).
        for id in [QUERY, FILTER, LIST, TEXT, COPY, PIN, TOGGLE, EDIT, REMOVE, CLEAR, GALLERY] {
            let child = GetDlgItem(hwnd, id as i32);
            if !child.is_null() {
                ShowWindow(child, SW_HIDE);
            }
        }
        push_web_list(hwnd, view, "", 0);
        let _ = preview(hwnd, view);
    }
}

fn encode_data_url_png(bytes: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn thumbnail_data_url(view: &View, filename: &str) -> Option<String> {
    if let Some(cached) = view.thumb_b64.borrow().get(filename) {
        return Some(cached.clone());
    }
    let path = view.folder.join(filename);
    let thumb = crate::capture::thumbnail(&path, 160).ok()?;
    let png = crate::capture::encode_png(&thumb).ok()?;
    let url = encode_data_url_png(&png);
    view.thumb_b64
        .borrow_mut()
        .insert(filename.to_owned(), url.clone());
    Some(url)
}

fn preview_data_url(folder: &Path, filename: &str) -> Option<String> {
    let path = folder.join(filename);
    if let Ok(bytes) = fs::read(&path) {
        if bytes.len() >= 24 && bytes.len() <= 6 * 1024 * 1024 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
            return Some(encode_data_url_png(&bytes));
        }
    }
    let frame = crate::capture::thumbnail(&path, 1600).ok()?;
    let png = crate::capture::encode_png(&frame).ok()?;
    Some(encode_data_url_png(&png))
}

unsafe fn push_web_list(hwnd: HWND, view: &View, query: &str, filter: isize) {
    if !crate::webview_host::has_host(hwnd) {
        return;
    }
    let selected_id = selected(hwnd, view);
    let items: Vec<Value> = view
        .rows
        .borrow()
        .iter()
        .map(|r| {
            let thumb = r
                .image
                .as_deref()
                .and_then(|name| thumbnail_data_url(view, name));
            json!({
                "id": r.id,
                "isImage": r.image.is_some(),
                "pinned": r.pinned,
                "date": r.date,
                "dims": r.dims,
                "snippet": r.snippet,
                "thumb": thumb,
            })
        })
        .collect();
    crate::webview_host::post_json(
        hwnd,
        &json!({
            "type": "list",
            "items": items,
            "selectedId": selected_id,
            "query": query,
            "filter": filter,
        }),
    );
}

unsafe fn handle_web_message(hwnd: HWND, raw: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const View;
    if ptr.is_null() {
        return;
    }
    Rc::increment_strong_count(ptr);
    let view = Rc::from_raw(ptr);
    let res: Result<(), String> = match msg["type"].as_str().unwrap_or("") {
        "close" => {
            DestroyWindow(hwnd);
            return;
        }
        "search" => {
            let q = msg["query"].as_str().unwrap_or("");
            let f = msg["filter"].as_i64().unwrap_or(0).clamp(0, 3) as usize;
            view.syncing.set(true);
            SetWindowTextW(GetDlgItem(hwnd, QUERY as i32), wide(q).as_ptr());
            SendDlgItemMessageW(hwnd, FILTER as i32, CB_SETCURSEL, f, 0);
            view.syncing.set(false);
            refresh(hwnd, &view)
        }
        "select" => {
            if let Some(id) = msg["id"].as_str() {
                let idx = view.rows.borrow().iter().position(|r| r.id == id);
                if let Some(i) = idx {
                    SendDlgItemMessageW(hwnd, LIST as i32, LB_SETCURSEL, i, 0);
                }
            }
            preview(hwnd, &view)
        }
        "action" => {
            if let Some(id) = msg["id"].as_str() {
                let idx = view.rows.borrow().iter().position(|r| r.id == id);
                if let Some(i) = idx {
                    SendDlgItemMessageW(hwnd, LIST as i32, LB_SETCURSEL, i, 0);
                }
            }
            match msg["cmd"].as_str().unwrap_or("") {
                "copy" => action(hwnd, &view, COPY),
                "pin" => action(hwnd, &view, PIN),
                "toggle" => action(hwnd, &view, TOGGLE),
                "edit" => action(hwnd, &view, EDIT),
                "ocr" => action(hwnd, &view, OCR),
                "remove" => action(hwnd, &view, REMOVE),
                "gallery" => action(hwnd, &view, GALLERY),
                "clear" => clear_unpinned(&view),
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    };
    if let Err(e) = res {
        report(hwnd, &e);
    }
}

unsafe fn clear_unpinned(view: &View) -> Result<(), String> {
    let rows = load(&view.folder).map_err(|e| e.to_string())?;
    let (kept, removed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r["Pinned"] == true);
    persist(&view.folder, kept, &removed).map_err(|e| e.to_string())?;
    notify();
    Ok(())
}

unsafe fn layout(hwnd: HWND, view: &View) {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    let (w, h) = (r.right, r.bottom);
    let move_control = |id: usize, x: i32, y: i32, width: i32, height: i32| {
        MoveWindow(
            GetDlgItem(hwnd, id as i32),
            x,
            y,
            width.max(1),
            height.max(1),
            1,
        );
    };
    if view.gallery {
        move_control(LIST, 8, 8, w - 16, h - 55);
        for (i, id) in [COPY, PIN, EDIT].iter().enumerate() {
            let slot = (w - 16) / 3;
            move_control(*id, 8 + i as i32 * slot, h - 38, slot - 4, 29);
        }
    } else {
        let left = (w / 2).clamp(100, 390);
        move_control(QUERY, 8, 8, (w - 136).max(48), 27);
        move_control(FILTER, w - 122, 8, 114, 150);
        move_control(LIST, 8, 43, left - 13, h - 91);
        move_control(TEXT, left + 3, 43, w - left - 11, h - 91);
        let slot = ((w - 12) / 7).min(104);
        for (i, id) in [COPY, PIN, TOGGLE, EDIT, REMOVE, CLEAR, GALLERY]
            .iter()
            .enumerate()
        {
            move_control(*id, 8 + i as i32 * slot, h - 39, slot - 4, 29);
        }
    }
}

unsafe fn selected(hwnd: HWND, view: &View) -> Option<String> {
    let i = SendDlgItemMessageW(hwnd, LIST as i32, LB_GETCURSEL, 0, 0);
    if i < 0 {
        return None;
    }
    view.rows.borrow().get(i as usize).map(|r| r.id.clone())
}

fn dimensions(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut buf = [0u8; 24];
    fs::File::open(path).ok()?.read_exact(&mut buf).ok()?;
    if &buf[..8] != b"\x89PNG\r\n\x1a\n" || &buf[12..16] != b"IHDR" {
        return None;
    }
    Some((
        u32::from_be_bytes(buf[16..20].try_into().ok()?),
        u32::from_be_bytes(buf[20..24].try_into().ok()?),
    ))
}

unsafe fn refresh(hwnd: HWND, view: &View) -> Result<(), String> {
    let old = selected(hwnd, view);
    let input = GetDlgItem(hwnd, QUERY as i32);
    let mut buf = vec![0u16; (GetWindowTextLengthW(input).max(0) + 1) as usize];
    let got = GetWindowTextW(input, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let query = String::from_utf16_lossy(&buf[..got]).to_lowercase();
    let filter = if view.gallery {
        1
    } else {
        SendDlgItemMessageW(hwnd, FILTER as i32, CB_GETCURSEL, 0, 0)
    };
    let mut entries = load(&view.folder).map_err(|e| e.to_string())?;
    entries.sort_by_key(|r| r["Pinned"] != true);
    let mut rows = Vec::new();
    for row in entries {
        let image = image_name(&row).map(str::to_owned);
        if (filter == 1 && image.is_none())
            || (filter == 2 && image.is_some())
            || (filter == 3 && row["Pinned"] != true)
        {
            continue;
        }
        let date = row["Date"].as_str().unwrap_or("");
        let clean_date = date.split('.').next().unwrap_or(date).replace('T', " ");
        let text = row["Text"].as_str().unwrap_or("");
        let dims = image
            .as_deref()
            .and_then(|name| dimensions(&view.folder.join(name)))
            .map(|(w, h)| format!("{w}×{h}"))
            .unwrap_or_default();
        let snippet: String = text
            .chars()
            .take(140)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let label = if image.is_some() {
            format!("图片 {dims}  {clean_date}")
        } else {
            text.chars()
                .take(90)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect()
        };
        if !query.is_empty()
            && !label.to_lowercase().contains(&query)
            && !text.to_lowercase().contains(&query)
            && !date.contains(&query)
        {
            continue;
        }
        let pinned = row["Pinned"] == true;
        rows.push(Row {
            id: row["Id"].as_str().unwrap().to_owned(),
            label: format!("{}{}", if pinned { "★ " } else { "" }, label),
            image,
            pinned,
            date: clean_date,
            dims,
            snippet,
        });
        if view.gallery && rows.len() >= view.limit {
            break;
        }
    }
    let labels = rows.iter().map(|r| wide(&r.label)).collect::<Vec<_>>();
    let index = rows
        .iter()
        .position(|r| old.as_ref() == Some(&r.id))
        .unwrap_or(0);
    view.miniatures
        .borrow_mut()
        .retain(|key, _| rows.iter().any(|r| r.image.as_ref() == Some(key)));
    view.thumb_b64
        .borrow_mut()
        .retain(|key, _| rows.iter().any(|r| r.image.as_ref() == Some(key)));
    *view.rows.borrow_mut() = rows;
    let list = GetDlgItem(hwnd, LIST as i32);
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for label in labels {
        SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
    }
    SendMessageW(list, LB_SETCURSEL, index, 0);
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, null(), 1);
    if !view.gallery && crate::webview_host::has_host(hwnd) {
        let raw_query = String::from_utf16_lossy(&buf[..got]);
        push_web_list(hwnd, view, &raw_query, filter);
    }
    preview(hwnd, view)?;
    Ok(())
}

unsafe fn preview(hwnd: HWND, view: &View) -> Result<(), String> {
    let id = selected(hwnd, view);
    let entry = load(&view.folder)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r["Id"].as_str() == id.as_deref());
    let image = entry.as_ref().and_then(image_name);
    for cmd in [COPY, PIN, TOGGLE, REMOVE] {
        EnableWindow(GetDlgItem(hwnd, cmd as i32), entry.is_some() as i32);
    }
    EnableWindow(GetDlgItem(hwnd, EDIT as i32), image.is_some() as i32);
    if view.gallery {
        return Ok(());
    }
    if crate::webview_host::has_host(hwnd) {
        if let Some(ref e) = entry {
            let date = e["Date"].as_str().unwrap_or("");
            let clean_date = date.split('.').next().unwrap_or(date).replace('T', " ");
            let dims = image
                .and_then(|name| dimensions(&view.folder.join(name)))
                .map(|(w, h)| format!("{w}×{h}"))
                .unwrap_or_default();
            let image_url = image.and_then(|name| preview_data_url(&view.folder, name));
            crate::webview_host::post_json(
                hwnd,
                &json!({
                    "type": "preview",
                    "id": e["Id"].as_str().unwrap_or(""),
                    "isImage": image.is_some(),
                    "pinned": e["Pinned"] == true,
                    "date": clean_date,
                    "dims": dims,
                    "text": e["Text"].as_str().unwrap_or(""),
                    "imageDataUrl": image_url,
                }),
            );
        } else {
            crate::webview_host::post_json(hwnd, &json!({ "type": "preview", "id": null }));
        }
        return Ok(());
    }
    let text = GetDlgItem(hwnd, TEXT as i32);
    *view.preview.borrow_mut() = None;
    view.zoom.set(1.0);
    view.pan.set((0.0, 0.0));
    view.drag.set(None);
    let mut label = entry
        .as_ref()
        .and_then(|r| r["Text"].as_str())
        .unwrap_or("暂无匹配的记录")
        .to_owned();
    if let Some(name) = image {
        match crate::capture::thumbnail(&view.folder.join(name), 1600) {
            Ok(frame) => *view.preview.borrow_mut() = Some(Rc::new(frame)),
            Err(e) => label = e,
        }
    }
    SetWindowTextW(text, wide(&label).as_ptr());
    ShowWindow(
        text,
        if view.preview.borrow().is_some() {
            SW_HIDE
        } else {
            SW_SHOW
        },
    );
    InvalidateRect(hwnd, null(), 1);
    Ok(())
}

unsafe fn action(hwnd: HWND, view: &View, cmd: usize) -> Result<(), String> {
    if cmd == GALLERY {
        return open(GetWindow(hwnd, GW_OWNER), true);
    }
    let mut rows = load(&view.folder).map_err(|e| e.to_string())?;
    if cmd == CLEAR {
        if MessageBoxW(
            hwnd,
            wide("清空所有未固定的记录？").as_ptr(),
            wide("TapSnap").as_ptr(),
            MB_YESNO | MB_DEFBUTTON2,
        ) != IDYES
        {
            return Ok(());
        }
        let (kept, removed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r["Pinned"] == true);
        persist(&view.folder, kept, &removed).map_err(|e| e.to_string())?;
        notify();
        return Ok(());
    }
    let Some(id) = selected(hwnd, view) else {
        return Ok(());
    };
    let Some(i) = rows.iter().position(|r| r["Id"] == id) else {
        refresh(hwnd, view)?;
        return Ok(());
    };
    let row = &rows[i];
    match cmd {
        COPY | PIN => {
            let content = if let Some(name) = image_name(row) {
                Content::Image(read_image(&view.folder.join(name))?)
            } else {
                Content::Text(row["Text"].as_str().ok_or("缺少历史文字")?.to_owned())
            };
            if cmd == PIN {
                crate::pin::show_content(content)?;
            } else {
                match content {
                    Content::Image(f) => copy_image(&f, hwnd)?,
                    Content::Text(t) => copy_unicode(&t, hwnd)?,
                }
                LAST_SEQUENCE.set(Some(GetClipboardSequenceNumber()));
                if !view.gallery {
                    DestroyWindow(hwnd);
                }
            }
        }
        EDIT => {
            if let Some(name) = image_name(row) {
                crate::desktop::edit_image(read_image(&view.folder.join(name))?)?;
            }
        }
        OCR => {
            if let Some(name) = image_name(row) {
                crate::desktop::read_image_text(read_image(&view.folder.join(name))?)?;
            }
        }
        TOGGLE => {
            rows[i]["Pinned"] = json!(row["Pinned"] != true);
            persist(&view.folder, rows, &[]).map_err(|e| e.to_string())?;
            notify();
        }
        REMOVE => {
            let removed = rows.remove(i);
            persist(&view.folder, rows, &[removed]).map_err(|e| e.to_string())?;
            notify();
        }
        _ => {}
    }
    Ok(())
}

unsafe fn preview_rect(hwnd: HWND) -> RECT {
    let mut r: RECT = zeroed();
    GetClientRect(hwnd, &mut r);
    r.left = (r.right / 2).clamp(100, 390) + 3;
    r.top = 43;
    r.right -= 11;
    r.bottom -= 48;
    r
}

fn pt_in_rect(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

unsafe fn draw_zoomed(hwnd: HWND, dc: HDC, f: &Frame, r: RECT, view: &View) {
    let stage_w = (r.right - r.left).max(1);
    let stage_h = (r.bottom - r.top).max(1);
    let fit = (f64::from(stage_w - 16).max(1.0) / f64::from(f.width))
        .min(f64::from(stage_h - 16).max(1.0) / f64::from(f.height))
        .min(1.0);
    let zoom = view.zoom.get().clamp(0.5, 10.0);
    let scale = fit * zoom;
    let w = (f64::from(f.width) * scale).round().max(1.0) as i32;
    let h = (f64::from(f.height) * scale).round().max(1.0) as i32;
    let (px, py) = view.pan.get();
    let dst = RECT {
        left: r.left + (stage_w - w) / 2 + px.round() as i32,
        top: r.top + (stage_h - h) / 2 + py.round() as i32,
        right: r.left + (stage_w - w) / 2 + px.round() as i32 + w,
        bottom: r.top + (stage_h - h) / 2 + py.round() as i32 + h,
    };
    let dpi = GetDpiForWindow(hwnd).max(96);
    let drawn_stage = crate::ui_controls::paint_d2d(dc, r, dpi, |ui| {
        use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
        let p = ui.palette;
        ui.fill_rect(
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: stage_w as f32,
                bottom: stage_h as f32,
            },
            p.canvas,
        );
        ui.draw_card(
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: stage_w as f32,
                bottom: stage_h as f32,
            },
            10.0,
        );
    });
    if !drawn_stage {
        crate::ui_controls::erase_canvas(dc, r);
    }
    let saved = SaveDC(dc);
    IntersectClipRect(dc, r.left + 2, r.top + 2, r.right - 2, r.bottom - 2);
    if !crate::ui_d2d::draw_bgra_frame(dc, dst, f.width, f.height, &f.bgra) {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = f.width as i32;
        info.bmiHeader.biHeight = -(f.height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            dst.left,
            dst.top,
            w,
            h,
            0,
            0,
            f.width as i32,
            f.height as i32,
            f.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    RestoreDC(dc, saved);
    let pct = (zoom * 100.0).round() as i32;
    let badge_text = if (zoom - 1.0).abs() > 0.01 {
        format!("{pct}% · 双击复位")
    } else {
        format!("{}×{} · {pct}%", f.width, f.height)
    };
    let bw = ((badge_text.chars().count() as i32 * 8 + 20) * dpi as i32 / 96).clamp(88, stage_w - 16);
    let bh = (24 * dpi / 96) as i32;
    let badge = RECT {
        left: (r.right - bw - 10).max(r.left + 6),
        top: (r.bottom - bh - 10).max(r.top + 6),
        right: r.right - 10,
        bottom: r.bottom - 10,
    };
    crate::ui_d2d::draw_pill(dc, r, badge, &badge_text, dpi, (zoom - 1.0).abs() > 0.01);
}

unsafe fn draw(dc: HDC, f: &Frame, r: RECT) {
    let scale = (f64::from((r.right - r.left).max(1)) / f64::from(f.width))
        .min(f64::from((r.bottom - r.top).max(1)) / f64::from(f.height))
        .min(1.0);
    let (w, h) = (
        (f64::from(f.width) * scale).round().max(1.0) as i32,
        (f64::from(f.height) * scale).round().max(1.0) as i32,
    );
    let dst = RECT {
        left: r.left + (r.right - r.left - w) / 2,
        top: r.top + (r.bottom - r.top - h) / 2,
        right: r.left + (r.right - r.left - w) / 2 + w,
        bottom: r.top + (r.bottom - r.top - h) / 2 + h,
    };
    if !crate::ui_d2d::draw_bgra_frame(dc, dst, f.width, f.height, &f.bgra) {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = f.width as i32;
        info.bmiHeader.biHeight = -(f.height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            dst.left,
            dst.top,
            w,
            h,
            0,
            0,
            f.width as i32,
            f.height as i32,
            f.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const View;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        crate::webview_host::detach(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(raw);
    let view = Rc::from_raw(raw);
    let result = match msg {
        WM_ERASEBKGND => {
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            crate::ui_controls::erase_canvas(w as HDC, client);
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(res) = crate::ui_controls::handle_ctlcolor(msg, w) {
                return res;
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_CONTEXTMENU if view.gallery => {
            let menu = CreatePopupMenu();
            if !menu.is_null() {
                let cur = (view.gallery_theme.get() % 7) as usize;
                for (i, label) in [
                    "现代卡片",
                    "扭绞麻绳",
                    "徕卡伞绳",
                    "双轨垂绳",
                    "编织宽带",
                    "暗房胶片",
                    "日光白胶片",
                ]
                .iter()
                .enumerate()
                {
                    AppendMenuW(
                        menu,
                        MF_STRING | if i == cur { MF_CHECKED } else { 0 },
                        200 + i,
                        wide(label).as_ptr(),
                    );
                }
                let mut pt: POINT = zeroed();
                GetCursorPos(&mut pt);
                let picked = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    null(),
                );
                DestroyMenu(menu);
                if (200..207).contains(&picked) {
                    let next = (picked - 200) as u8;
                    view.gallery_theme.set(next);
                    if let Ok(d) = directory() {
                        let path = d.join("settings.json");
                        let mut cfg = read_json(&path).unwrap_or_else(|_| json!({}));
                        if let Some(obj) = cfg.as_object_mut() {
                            obj.insert("GalleryTheme".into(), json!(next));
                            if let Ok(text) = serde_json::to_string_pretty(&cfg) {
                                let _ = fs::write(&path, text);
                            }
                        }
                    }
                    InvalidateRect(GetDlgItem(hwnd, LIST as i32), null(), 1);
                }
            }
            return 0;
        }
        WM_SIZE => {
            if crate::webview_host::has_host(hwnd) {
                crate::webview_host::resize(hwnd);
            } else {
                layout(hwnd, &view);
            }
            Ok(())
        }
        UPDATED => refresh(hwnd, &view),
        WM_COMMAND => {
            let cmd = w & 0xffff;
            let notification = w >> 16;
            if ((cmd == QUERY && notification == EN_CHANGE as usize)
                || (cmd == FILTER && notification == CBN_SELCHANGE as usize))
                && !view.syncing.get()
            {
                // Read standard controls once their synchronous change notifications have returned.
                PostMessageW(hwnd, UPDATED, 0, 0);
                Ok(())
            } else if cmd == LIST && notification == LBN_SELCHANGE as usize {
                preview(hwnd, &view)
            } else if cmd == LIST && notification == LBN_DBLCLK as usize {
                action(hwnd, &view, COPY)
            } else if notification == BN_CLICKED as usize {
                action(hwnd, &view, cmd)
            } else {
                Ok(())
            }
        }
        WM_MOUSEWHEEL if !view.gallery && view.preview.borrow().is_some() => {
            let mut pt = POINT {
                x: (l & 0xffff) as i16 as i32,
                y: ((l >> 16) & 0xffff) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let pr = preview_rect(hwnd);
            if pt_in_rect(pr, pt) {
                let steps = ((w >> 16) as i16) as f64 / 120.0;
                let old_zoom = view.zoom.get();
                let next_zoom = (old_zoom * 1.15_f64.powf(steps)).clamp(0.5, 10.0);
                let ratio = next_zoom / old_zoom;
                let cx = f64::from(pr.left + pr.right) * 0.5;
                let cy = f64::from(pr.top + pr.bottom) * 0.5;
                let (ox, oy) = view.pan.get();
                let dx = f64::from(pt.x) - cx;
                let dy = f64::from(pt.y) - cy;
                view.zoom.set(next_zoom);
                if (next_zoom - 1.0).abs() < 0.02 {
                    view.zoom.set(1.0);
                    view.pan.set((0.0, 0.0));
                } else {
                    view.pan
                        .set((dx - (dx - ox) * ratio, dy - (dy - oy) * ratio));
                }
                InvalidateRect(hwnd, &pr, 0);
                return 0;
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_LBUTTONDOWN if !view.gallery && view.preview.borrow().is_some() => {
            let pt = POINT {
                x: (l & 0xffff) as i16 as i32,
                y: ((l >> 16) & 0xffff) as i16 as i32,
            };
            if pt_in_rect(preview_rect(hwnd), pt) {
                view.drag.set(Some((pt, view.pan.get())));
                SetCapture(hwnd);
                return 0;
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_MOUSEMOVE if view.drag.get().is_some() => {
            if let Some((start, base)) = view.drag.get() {
                let pt = POINT {
                    x: (l & 0xffff) as i16 as i32,
                    y: ((l >> 16) & 0xffff) as i16 as i32,
                };
                view.pan
                    .set((base.0 + f64::from(pt.x - start.x), base.1 + f64::from(pt.y - start.y)));
                let pr = preview_rect(hwnd);
                InvalidateRect(hwnd, &pr, 0);
                return 0;
            }
            Ok(())
        }
        WM_LBUTTONUP if view.drag.get().is_some() => {
            view.drag.set(None);
            ReleaseCapture();
            Ok(())
        }
        WM_LBUTTONDBLCLK if !view.gallery && view.preview.borrow().is_some() => {
            let pt = POINT {
                x: (l & 0xffff) as i16 as i32,
                y: ((l >> 16) & 0xffff) as i16 as i32,
            };
            let pr = preview_rect(hwnd);
            if pt_in_rect(pr, pt) {
                view.zoom.set(1.0);
                view.pan.set((0.0, 0.0));
                InvalidateRect(hwnd, &pr, 0);
                return 0;
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            if !crate::webview_host::has_host(hwnd) {
                if let Some(frame) = view.preview.borrow().as_deref() {
                    let r = preview_rect(hwnd);
                    draw_zoomed(hwnd, dc, frame, r, &view);
                }
            }
            EndPaint(hwnd, &ps);
            Ok(())
        }
        WM_MEASUREITEM if w == LIST => {
            (*(l as *mut MEASUREITEMSTRUCT)).itemHeight = 112;
            return 1;
        }
        WM_DRAWITEM if w == LIST && view.gallery => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            let r = item.rcItem;
            let selected = item.itemState & ODS_SELECTED != 0;
            let dpi = GetDpiForWindow(hwnd).max(96);
            let theme = view.gallery_theme.get() % 7;
            let item_index = item.itemID;
            let painted_card = crate::ui_controls::paint_d2d(item.hDC, r, dpi, |ui| {
                use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
                let p = ui.palette;
                let w_f = (r.right - r.left).max(1) as f32;
                let h_f = (r.bottom - r.top).max(1) as f32;
                let full = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w_f,
                    bottom: h_f,
                };
                match theme {
                    // 1: 扭绞麻绳
                    1 => {
                        ui.fill_rect(full, p.canvas);
                        let rope_c = crate::ui_controls::rgba(176, 138, 86, 0.85);
                        ui.draw_line(
                            D2D_POINT_2F { x: w_f * 0.5 - 1.0, y: 0.0 },
                            D2D_POINT_2F { x: w_f * 0.5 - 1.0, y: h_f },
                            rope_c,
                            3.0,
                        );
                        let card = D2D_RECT_F {
                            left: 4.0,
                            top: 4.0,
                            right: (w_f - 4.0).max(5.0),
                            bottom: (h_f - 2.0).max(5.0),
                        };
                        ui.fill_rounded(card, 7.0, if selected { p.card_hover } else { p.card });
                        ui.stroke_rounded(
                            card,
                            7.0,
                            if selected { p.accent } else { crate::ui_controls::rgba(176, 138, 86, 0.45) },
                            if selected { 1.8 } else { 1.1 },
                        );
                        // Wooden peg clip at top center
                        ui.fill_rounded(
                            D2D_RECT_F {
                                left: w_f * 0.5 - 10.0,
                                top: 0.0,
                                right: w_f * 0.5 + 10.0,
                                bottom: 6.0,
                            },
                            2.5,
                            crate::ui_controls::rgba(196, 152, 92, 0.96),
                        );
                    }
                    // 2: 徕卡伞绳
                    2 => {
                        ui.fill_rect(full, p.canvas);
                        ui.draw_line(
                            D2D_POINT_2F { x: w_f * 0.5, y: 0.0 },
                            D2D_POINT_2F { x: w_f * 0.5, y: h_f },
                            crate::ui_controls::rgba(48, 52, 62, 0.95),
                            3.5,
                        );
                        let card = D2D_RECT_F {
                            left: 4.0,
                            top: 4.0,
                            right: (w_f - 4.0).max(5.0),
                            bottom: (h_f - 2.0).max(5.0),
                        };
                        ui.fill_rounded(card, 8.0, if selected { p.card_hover } else { p.card });
                        ui.stroke_rounded(
                            card,
                            8.0,
                            if selected {
                                crate::ui_controls::rgba(226, 46, 52, 0.96)
                            } else {
                                p.card_border
                            },
                            if selected { 1.8 } else { 1.0 },
                        );
                        // Crimson Leica accent tab
                        ui.fill_rounded(
                            D2D_RECT_F {
                                left: w_f * 0.5 - 12.0,
                                top: 0.5,
                                right: w_f * 0.5 + 12.0,
                                bottom: 5.5,
                            },
                            2.5,
                            crate::ui_controls::rgba(220, 38, 48, 0.96),
                        );
                    }
                    // 3: 双轨垂绳
                    3 => {
                        ui.fill_rect(full, p.canvas);
                        let rail = crate::ui_controls::rgba(164, 174, 192, 0.65);
                        ui.draw_line(
                            D2D_POINT_2F { x: 10.0, y: 0.0 },
                            D2D_POINT_2F { x: 10.0, y: h_f },
                            rail,
                            1.8,
                        );
                        ui.draw_line(
                            D2D_POINT_2F { x: (w_f - 10.0).max(12.0), y: 0.0 },
                            D2D_POINT_2F { x: (w_f - 10.0).max(12.0), y: h_f },
                            rail,
                            1.8,
                        );
                        let card = D2D_RECT_F {
                            left: 4.0,
                            top: 3.0,
                            right: (w_f - 4.0).max(5.0),
                            bottom: (h_f - 2.0).max(5.0),
                        };
                        ui.fill_rounded(card, 7.0, if selected { p.card_hover } else { p.card });
                        ui.stroke_rounded(
                            card,
                            7.0,
                            if selected { p.accent } else { rail },
                            if selected { 1.8 } else { 1.0 },
                        );
                    }
                    // 4: 编织宽带
                    4 => {
                        ui.fill_rect(full, p.canvas);
                        ui.fill_rect(
                            D2D_RECT_F {
                                left: w_f * 0.5 - 18.0,
                                top: 0.0,
                                right: w_f * 0.5 + 18.0,
                                bottom: h_f,
                            },
                            crate::ui_controls::rgba(68, 76, 94, 0.55),
                        );
                        let card = D2D_RECT_F {
                            left: 3.0,
                            top: 3.0,
                            right: (w_f - 3.0).max(4.0),
                            bottom: (h_f - 2.0).max(4.0),
                        };
                        ui.fill_rounded(card, 8.0, if selected { p.card_hover } else { p.card });
                        ui.stroke_rounded(
                            card,
                            8.0,
                            if selected { p.accent } else { p.card_border },
                            if selected { 1.8 } else { 1.0 },
                        );
                    }
                    // 5: 暗房胶片 (35mm dark film strip with sprocket perforations)
                    5 => {
                        ui.fill_rect(full, crate::ui_controls::rgba(16, 17, 21, 1.0));
                        let hole_c = crate::ui_controls::rgba(235, 238, 246, 0.22);
                        let mut sy = 6.0_f32;
                        while sy + 8.0 < h_f {
                            ui.fill_rounded(
                                D2D_RECT_F { left: 2.0, top: sy, right: 6.5, bottom: sy + 7.5 },
                                1.5,
                                hole_c,
                            );
                            ui.fill_rounded(
                                D2D_RECT_F {
                                    left: (w_f - 6.5).max(8.0),
                                    top: sy,
                                    right: (w_f - 2.0).max(10.0),
                                    bottom: sy + 7.5,
                                },
                                1.5,
                                hole_c,
                            );
                            sy += 16.0;
                        }
                        let frame_r = D2D_RECT_F {
                            left: 9.0,
                            top: 3.0,
                            right: (w_f - 9.0).max(10.0),
                            bottom: (h_f - 3.0).max(5.0),
                        };
                        ui.stroke_rounded(
                            frame_r,
                            3.0,
                            if selected {
                                crate::ui_controls::rgba(255, 176, 46, 0.96)
                            } else {
                                crate::ui_controls::rgba(255, 176, 46, 0.35)
                            },
                            if selected { 1.8 } else { 1.0 },
                        );
                    }
                    // 6: 日光白胶片 (archival white slide film strip)
                    6 => {
                        ui.fill_rect(full, crate::ui_controls::rgba(246, 245, 241, 1.0));
                        let hole_c = crate::ui_controls::rgba(40, 44, 54, 0.16);
                        let mut sy = 6.0_f32;
                        while sy + 8.0 < h_f {
                            ui.fill_rounded(
                                D2D_RECT_F { left: 2.0, top: sy, right: 6.5, bottom: sy + 7.5 },
                                1.5,
                                hole_c,
                            );
                            ui.fill_rounded(
                                D2D_RECT_F {
                                    left: (w_f - 6.5).max(8.0),
                                    top: sy,
                                    right: (w_f - 2.0).max(10.0),
                                    bottom: sy + 7.5,
                                },
                                1.5,
                                hole_c,
                            );
                            sy += 16.0;
                        }
                        let frame_r = D2D_RECT_F {
                            left: 9.0,
                            top: 3.0,
                            right: (w_f - 9.0).max(10.0),
                            bottom: (h_f - 3.0).max(5.0),
                        };
                        ui.stroke_rounded(
                            frame_r,
                            3.0,
                            if selected { p.accent } else { crate::ui_controls::rgba(140, 145, 158, 0.45) },
                            if selected { 1.8 } else { 1.0 },
                        );
                    }
                    // 0: 经典现代卡片
                    _ => {
                        ui.fill_rect(full, p.canvas);
                        let card = D2D_RECT_F {
                            left: 3.0,
                            top: 2.0,
                            right: (w_f - 3.0).max(4.0),
                            bottom: (h_f - 2.0).max(4.0),
                        };
                        ui.fill_rounded(card, 9.0, if selected { p.card_hover } else { p.card });
                        ui.stroke_rounded(
                            card,
                            9.0,
                            if selected { p.accent } else { p.card_border },
                            if selected { 1.8 } else { 1.0 },
                        );
                    }
                }
                let _ = item_index;
            });
            if !painted_card {
                FillRect(
                    item.hDC,
                    &r,
                    GetSysColorBrush(if selected {
                        COLOR_HIGHLIGHT
                    } else {
                        COLOR_WINDOW
                    }),
                );
            }
            if let Some((filename, label)) = view
                .rows
                .borrow()
                .get(item.itemID as usize)
                .and_then(|row| Some((row.image.clone()?, row.label.clone())))
            {
                if !view.miniatures.borrow().contains_key(&filename) {
                    if let Ok(f) = crate::capture::thumbnail(&view.folder.join(&filename), 168) {
                        view.miniatures
                            .borrow_mut()
                            .insert(filename.clone(), Rc::new(f));
                    }
                }
                if let Some(f) = view.miniatures.borrow().get(&filename) {
                    draw(
                        item.hDC,
                        f,
                        RECT {
                            left: r.left + 4,
                            top: r.top + 4,
                            right: r.right - 4,
                            bottom: r.bottom - 23,
                        },
                    );
                }
                let mut label = wide(&label);
                let mut text = RECT {
                    left: r.left + 8,
                    top: r.bottom - 22,
                    right: r.right - 8,
                    bottom: r.bottom - 3,
                };
                let palette = crate::ui_controls::Palette::current();
                SetBkMode(item.hDC, TRANSPARENT as i32);
                SetTextColor(item.hDC, palette.text_cref);
                DrawTextW(
                    item.hDC,
                    label.as_mut_ptr(),
                    (label.len() - 1) as i32,
                    &mut text,
                    DT_SINGLELINE | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            return 1;
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    };
    if let Err(e) = result {
        report(hwnd, &e);
    }
    0
}

pub(crate) unsafe fn intercept(msg: &MSG) -> bool {
    if msg.message != WM_KEYDOWN {
        return false;
    }
    let hwnd = GetAncestor(msg.hwnd, GA_ROOT);
    let mut name = [0u16; 64];
    let n = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
    if !matches!(
        String::from_utf16_lossy(&name[..n]).as_str(),
        "TapSnap.Rust.History" | "TapSnap.Rust.Gallery"
    ) {
        return false;
    }
    if crate::webview_host::has_host(hwnd) {
        return false;
    }
    let vk = msg.wParam;
    if vk == VK_ESCAPE as usize {
        DestroyWindow(hwnd);
        return true;
    }
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    let list = GetDlgItem(hwnd, LIST as i32);
    if ctrl && (0x31..=0x39).contains(&vk) {
        if SendMessageW(list, LB_SETCURSEL, vk - 0x31, 0) < 0 {
            return true;
        }
        SendMessageW(hwnd, WM_COMMAND, COPY, 0);
        return true;
    }
    if vk == VK_RETURN as usize {
        SendMessageW(hwnd, WM_COMMAND, COPY, 0);
        return true;
    }
    if vk == VK_DELETE as usize && msg.hwnd == list {
        SendMessageW(hwnd, WM_COMMAND, REMOVE, 0);
        return true;
    }
    false
}
