use super::{floating, overlay, report, wide};
use crate::pixels::{Frame, Rect};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    fs, io, mem,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
    },
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::{
        LibraryLoader::GetModuleHandleW,
        SystemInformation::GetLocalTime,
        Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::WindowsAndMessaging::*,
};

const LIST: i32 = 101;
const NAME: i32 = 102;
const FIXED: i32 = 103;
const X: i32 = 104;
const Y: i32 = 105;
const WIDTH: i32 = 106;
const HEIGHT: i32 = 107;
const FORMAT: i32 = 108;
const SAVE: i32 = 109;
const NEW: i32 = 110;
const STORE: i32 = 111;
const DELETE: i32 = 112;
const USE: i32 = 113;
const FORMATS: &[&str] = &[
    "", "png", "jpg", "webp", "avif", "heic", "tiff", "bmp", "gif",
];
thread_local! {static CURRENT:Cell<isize>=const {Cell::new(-1)};}

#[derive(Clone)]
pub(super) struct Preset {
    pub name: String,
    pub region: Option<Rect>,
    pub monitor: Option<String>,
    pub format: Option<String>,
    pub auto_save: Option<bool>,
}

pub(super) fn list() -> Result<Vec<Value>, String> {
    let root = floating::config().map_err(|e| e.to_string())?;
    if root["Presets"].is_null() {
        return Ok(vec![]);
    }
    root["Presets"]
        .as_array()
        .cloned()
        .ok_or("无法读取截图预设列表。".into())
}

pub(super) fn save_entry(index: Option<usize>, payload: &Value) -> Result<Preset, String> {
    let name = payload["Name"].as_str().unwrap_or("").trim().to_owned();
    if name.is_empty() {
        return Err("请输入预设名称。".into());
    }
    let fixed = payload["FixedRegion"].as_bool().unwrap_or(false);
    let x = payload["X"].as_i64().unwrap_or(0) as i32;
    let y = payload["Y"].as_i64().unwrap_or(0) as i32;
    let w = payload["Width"].as_i64().unwrap_or(0) as i32;
    let h = payload["Height"].as_i64().unwrap_or(0) as i32;
    let format = payload["SaveFormat"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && FORMATS.iter().any(|f| !f.is_empty() && *f == *s));
    let auto_save = payload["AutoSave"].as_bool();
    let mut rows = list()?;
    let existing = index.filter(|&i| i < rows.len());
    let mut row = existing
        .map(|i| rows[i].clone())
        .unwrap_or_else(|| json!({}));
    let fields = row.as_object_mut().ok_or("预设数据格式有误。")?;
    for (k, v) in [
        ("Name", json!(name)),
        ("FixedRegion", json!(fixed)),
        ("X", json!(x)),
        ("Y", json!(y)),
        ("Width", json!(w)),
        ("Height", json!(h)),
        ("SaveFormat", json!(format)),
        ("AutoSave", json!(auto_save)),
    ] {
        fields.insert(k.into(), v);
    }
    let preset = from_value(&row)?;
    if let Some(i) = existing {
        rows[i] = row;
    } else {
        rows.push(row);
    }
    floating::update_settings(|d| {
        d.insert("Presets".into(), Value::Array(rows));
    })?;
    Ok(preset)
}

pub(super) fn delete_entry(index: usize) -> Result<(), String> {
    let mut rows = list()?;
    if index >= rows.len() {
        return Err("未找到要删除的预设。".into());
    }
    rows.remove(index);
    floating::update_settings(|data| {
        data.insert("Presets".into(), Value::Array(rows));
    })
}

pub(super) fn from_value(row: &Value) -> Result<Preset, String> {
    let n = |key: &str| {
        row[key]
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or("预设坐标无效。")
    };
    let rect = if row["FixedRegion"].as_bool().unwrap_or(true) {
        let (left, top, w, h) = (n("X")?, n("Y")?, n("Width")?, n("Height")?);
        if w < 2 || h < 2 {
            return Err("预设宽高至少为 2 像素。".into());
        }
        Some(Rect {
            left,
            top,
            right: left.checked_add(w).ok_or("预设坐标越界。")?,
            bottom: top.checked_add(h).ok_or("预设坐标越界。")?,
        })
    } else {
        None
    };
    Ok(Preset {
        name: row["Name"].as_str().unwrap_or("截图预设").to_owned(),
        region: rect,
        monitor: row["MonitorName"].as_str().map(str::to_owned),
        format: row["SaveFormat"].as_str().map(str::to_owned),
        auto_save: row["AutoSave"].as_bool(),
    })
}

unsafe fn selected(window: HWND) -> Option<usize> {
    let i = SendDlgItemMessageW(window, LIST, LB_GETCURSEL, 0, 0);
    (i >= 0).then_some(i as usize)
}
unsafe fn set(window: HWND, id: i32, s: &str) {
    SetDlgItemTextW(window, id, wide(s).as_ptr());
}
unsafe fn get(window: HWND, id: i32) -> String {
    let c = GetDlgItem(window, id);
    let mut v = vec![0u16; (GetWindowTextLengthW(c).max(0) as usize).min(4096) + 1];
    let n = GetWindowTextW(c, v.as_mut_ptr(), v.len() as i32);
    String::from_utf16_lossy(&v[..n.max(0) as usize])
}
unsafe fn fill(window: HWND, row: &Value, index: isize) {
    CURRENT.with(|v| v.set(index));
    set(window, NAME, row["Name"].as_str().unwrap_or(""));
    SendDlgItemMessageW(
        window,
        FIXED,
        BM_SETCHECK,
        row["FixedRegion"].as_bool().unwrap_or(true) as usize,
        0,
    );
    for (id, name) in [(X, "X"), (Y, "Y"), (WIDTH, "Width"), (HEIGHT, "Height")] {
        set(window, id, &row[name].as_i64().unwrap_or(0).to_string());
    }
    let format = FORMATS
        .iter()
        .position(|s| Some(*s) == row["SaveFormat"].as_str())
        .unwrap_or(0);
    SendDlgItemMessageW(window, FORMAT, CB_SETCURSEL, format, 0);
    SendDlgItemMessageW(
        window,
        SAVE,
        CB_SETCURSEL,
        match row["AutoSave"].as_bool() {
            Some(true) => 1,
            Some(false) => 2,
            None => 0,
        },
        0,
    );
}
unsafe fn reload(window: HWND, active: Option<usize>) -> Result<(), String> {
    let rows = list()?;
    SendDlgItemMessageW(window, LIST, LB_RESETCONTENT, 0, 0);
    for row in &rows {
        SendDlgItemMessageW(
            window,
            LIST,
            LB_ADDSTRING,
            0,
            wide(row["Name"].as_str().unwrap_or("未命名")).as_ptr() as isize,
        );
    }
    if let Some(i) = active.filter(|&i| i < rows.len()) {
        SendDlgItemMessageW(window, LIST, LB_SETCURSEL, i, 0);
        fill(window, &rows[i], i as isize);
    } else {
        fill(window, &json!({"FixedRegion":false}), -1);
    }
    Ok(())
}

unsafe fn save(window: HWND) -> Result<Preset, String> {
    let name = get(window, NAME).trim().to_owned();
    if name.is_empty() {
        return Err("请输入预设名称。".into());
    }
    let fixed = SendDlgItemMessageW(window, FIXED, BM_GETCHECK, 0, 0) != 0;
    let n = |id| {
        if fixed {
            get(window, id)
                .parse::<i32>()
                .map_err(|_| "请输入有效的整数坐标。")
        } else {
            Ok(0)
        }
    };
    let format = SendDlgItemMessageW(window, FORMAT, CB_GETCURSEL, 0, 0);
    let format = FORMATS
        .get(format as usize)
        .copied()
        .filter(|s| !s.is_empty());
    let auto_save = match SendDlgItemMessageW(window, SAVE, CB_GETCURSEL, 0, 0) {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    let mut rows = list()?;
    let current = CURRENT.with(Cell::get);
    let existing = (current >= 0)
        .then_some(current as usize)
        .filter(|&i| i < rows.len());
    let index = existing.unwrap_or(rows.len());
    let mut row = existing
        .map(|i| rows[i].clone())
        .unwrap_or_else(|| json!({}));
    let fields = row.as_object_mut().ok_or("预设数据格式有误。")?;
    for (k, v) in [
        ("Name", json!(name)),
        ("FixedRegion", json!(fixed)),
        ("X", json!(n(X)?)),
        ("Y", json!(n(Y)?)),
        ("Width", json!(n(WIDTH)?)),
        ("Height", json!(n(HEIGHT)?)),
        ("SaveFormat", json!(format)),
        ("AutoSave", json!(auto_save)),
    ] {
        fields.insert(k.into(), v);
    }
    let preset = from_value(&row)?;
    if existing.is_some() {
        rows[index] = row;
    } else {
        rows.push(row);
    }
    floating::update_settings(|d| {
        d.insert("Presets".into(), Value::Array(rows));
    })?;
    reload(window, Some(index))?;
    Ok(preset)
}

pub(super) unsafe fn show(owner: HWND, area: Option<Rect>) -> Result<(), String> {
    let class = wide("TapSnap.Native.Presets");
    let mut window = FindWindowW(class.as_ptr(), ptr::null());
    if window.is_null() {
        let module = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as _,
            ..mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("TapSnap · 截图预设").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            632,
            327,
            owner,
            ptr::null_mut(),
            module,
            ptr::null(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let control = |kind: &str, label: &str, id: i32, x, y, w, h, style: u32| {
            let c = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                w,
                h,
                window,
                id as usize as _,
                module,
                ptr::null(),
            );
            SendMessageW(c, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
            c
        };
        control(
            "LISTBOX",
            "",
            LIST,
            10,
            12,
            170,
            213,
            LBS_NOTIFY as u32 | WS_BORDER | WS_TABSTOP | WS_VSCROLL,
        );
        control("STATIC", "名称", 0, 195, 17, 65, 20, 0);
        control(
            "EDIT",
            "",
            NAME,
            261,
            13,
            335,
            25,
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        );
        control(
            "BUTTON",
            "固定截取以下屏幕区域",
            FIXED,
            195,
            51,
            305,
            24,
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
        );
        for (i, (id, label)) in [(X, "左"), (Y, "上"), (WIDTH, "宽"), (HEIGHT, "高")]
            .into_iter()
            .enumerate()
        {
            let x = 195 + i as i32 * 101;
            control("STATIC", label, 0, x, 87, 21, 22, 0);
            control(
                "EDIT",
                "",
                id,
                x + 21,
                84,
                71,
                24,
                WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            );
        }
        for (id, label, y, items) in [
            (
                FORMAT,
                "图片格式",
                128,
                FORMATS
                    .iter()
                    .map(|&s| if s.is_empty() { "跟随全局" } else { s })
                    .collect::<Vec<_>>(),
            ),
            (SAVE, "自动保存", 175, vec!["跟随全局", "保存", "不保存"]),
        ] {
            control("STATIC", label, 0, 195, y + 4, 68, 20, 0);
            let c = control(
                "COMBOBOX",
                "",
                id,
                264,
                y,
                331,
                200,
                CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
            );
            for item in items {
                SendMessageW(c, CB_ADDSTRING, 0, wide(item).as_ptr() as isize);
            }
        }
        for (id, label, x) in [
            (NEW, "新建", 10),
            (DELETE, "删除", 97),
            (STORE, "保存预设", 364),
            (USE, "使用此预设截图", 467),
        ] {
            control(
                "BUTTON",
                label,
                id,
                x,
                236,
                if id == USE {
                    128
                } else if id == STORE {
                    95
                } else {
                    82
                },
                30,
                WS_TABSTOP,
            );
        }
        if let Err(e) = reload(window, Some(0)) {
            DestroyWindow(window);
            return Err(e);
        }
    }
    if let Some(r) = area {
        SendDlgItemMessageW(window, LIST, LB_SETCURSEL, usize::MAX, 0);
        fill(
            window,
            &json!({"Name":format!("{} × {}",r.right-r.left,r.bottom-r.top),"FixedRegion":true,"X":r.left,"Y":r.top,"Width":r.right-r.left,"Height":r.bottom-r.top}),
            -1,
        );
    }
    crate::ui_theme::modernize_dialog(window);
    ShowWindow(window, SW_SHOW);
    SetForegroundWindow(window);
    Ok(())
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != WM_COMMAND {
        return DefWindowProcW(window, msg, w, l);
    }
    let result = (|| -> Result<(), String> {
        match (w & 0xffff) as i32 {
            LIST if (w >> 16) == LBN_SELCHANGE as usize => {
                if let Some(i) = selected(window) {
                    if let Some(row) = list()?.get(i) {
                        fill(window, row, i as isize);
                    }
                }
            }
            NEW => {
                SendDlgItemMessageW(window, LIST, LB_SETCURSEL, usize::MAX, 0);
                fill(window, &json!({"FixedRegion":false}), -1);
            }
            STORE => {
                save(window)?;
            }
            DELETE => {
                if let Some(i) = selected(window) {
                    let mut rows = list()?;
                    if i < rows.len()
                        && MessageBoxW(
                            window,
                            wide("删除选中的截图预设？").as_ptr(),
                            wide("TapSnap").as_ptr(),
                            MB_YESNO | MB_ICONQUESTION,
                        ) == IDYES
                    {
                        rows.remove(i);
                        floating::update_settings(|data| {
                            data.insert("Presets".into(), Value::Array(rows));
                        })?;
                        reload(window, Some(i.saturating_sub(1)))?;
                    }
                }
            }
            USE => {
                let preset = save(window)?;
                DestroyWindow(window);
                overlay::open_preset(preset)?;
            }
            _ => {}
        }
        Ok(())
    })();
    if let Err(e) = result {
        report(window, &e);
    }
    0
}

pub(super) unsafe fn app_name(window: HWND) -> String {
    let mut pid = 0;
    GetWindowThreadProcessId(window, &mut pid);
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return String::new();
    }
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
    CloseHandle(handle);
    if ok {
        Path::new(&String::from_utf16_lossy(&buf[..len as usize]))
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    }
}

fn safe_prefix(s: &str) -> String {
    let safe: String = s
        .chars()
        .take(40)
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    safe.trim_matches([' ', '.', '-']).to_string()
}

pub(super) unsafe fn confirm(
    frame: &Frame,
    owner: HWND,
    preset: Option<&Preset>,
    source: &str,
) -> Result<bool, String> {
    let root = floating::config().map_err(|e| e.to_string())?;
    let copy = root["CopyAfterConfirm"].as_bool().unwrap_or(true);
    let save = preset
        .and_then(|p| p.auto_save)
        .unwrap_or_else(|| root["SaveAfterConfirm"].as_bool().unwrap_or(false));
    if !copy && !save {
        return Err("当前确认设置已关闭保存和复制，请点工具栏的“复制”或“保存”。".into());
    }
    if save {
        save_configured(frame, preset, source, &root)?;
    }
    if copy {
        crate::capture::copy_image(frame, owner)?;
    }
    Ok(true)
}

pub(super) unsafe fn save_configured(
    frame: &Frame,
    preset: Option<&Preset>,
    source: &str,
    root: &Value,
) -> Result<(), String> {
    let ext = preset
        .and_then(|p| p.format.as_deref())
        .or_else(|| root["SaveFormat"].as_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    if !FORMATS.iter().any(|&s| !s.is_empty() && s == ext) {
        return Err("预设图片格式无效。".into());
    }
    let folder = root["OutputFolder"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|s| PathBuf::from(s).join("Pictures").join("TapSnap"))
        })
        .ok_or("无法定位图片目录。")?;
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut now = mem::zeroed();
    GetLocalTime(&mut now);
    let time = format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    );
    let mode = root["FileNamingMode"].as_str().unwrap_or("");
    let prefix = safe_prefix(root["FileNamePrefix"].as_str().unwrap_or("TapSnap"));
    let prefix = if prefix.is_empty() {
        "TapSnap"
    } else {
        &prefix
    };
    let source = safe_prefix(source);
    let base = match mode {
        "TimestampOnly" => time,
        "SourceAppTimestamp" if !source.is_empty() => format!("{source}_{time}"),
        "SourceAppTimestamp" => time,
        _ => format!("TapSnap_{time}"),
    };
    let mut seq = 0u64;
    if mode == "CustomPrefixSequence" {
        let needle = format!("{prefix}-");
        for f in fs::read_dir(&folder).map_err(|e| e.to_string())?.flatten() {
            let path = f.path();
            if !path
                .extension()
                .and_then(|p| p.to_str())
                .is_some_and(|p| p.eq_ignore_ascii_case(&ext))
            {
                continue;
            }
            if let Some(v) = path
                .file_stem()
                .and_then(|p| p.to_str())
                .and_then(|s| s.strip_prefix(&needle))
                .and_then(|n| n.parse::<u64>().ok())
            {
                seq = seq.max(v);
            }
        }
    }
    let mut attempt = 1u64;
    loop {
        let stem = if mode == "CustomPrefixSequence" {
            let n = seq.checked_add(attempt).ok_or("截图序号已用尽。")?;
            format!("{prefix}-{n:03}")
        } else if attempt == 1 {
            base.clone()
        } else {
            format!("{base}_{attempt}")
        };
        let target = folder.join(format!("{stem}.{ext}"));
        match fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
        {
            Ok(file) => {
                drop(file);
                if let Err(e) = crate::capture::save_image_to_path(frame, &target) {
                    let _ = fs::remove_file(&target);
                    return Err(e);
                }
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                attempt = attempt.checked_add(1).ok_or("截图命名冲突。")?
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
