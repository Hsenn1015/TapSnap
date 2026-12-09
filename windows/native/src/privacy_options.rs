use super::{report, wide};
use crate::privacy::{Mode, RULES};
use serde_json::{json, Value};
use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};
pub(super) const FIRST: usize = 310;
pub(super) const LAST: usize = FIRST + 48;
const LIST: i32 = 401;
const NAME: i32 = 402;
const REGEX: i32 = 403;
const MODE: i32 = 404;
const DOMAINS: i32 = 405;
const NEW: i32 = 406;
const SAVE: i32 = 407;
const DELETE: i32 = 408;
const DOMAIN_SAVE: i32 = 409;
const AI_URL: i32 = 410;
const AI_MODEL: i32 = 411;
const AI_KEY: i32 = 412;
const AI_SAVE: i32 = 413;
const AI_CLEAR: i32 = 414;
const MODES: [&str; 3] = ["自动遮盖", "待确认", "关闭"];
pub(super) unsafe fn append(parent: HMENU, cfg: &Value) {
    let rules = CreatePopupMenu();
    if rules.is_null() {
        return;
    }
    for (i, (kind, label, _)) in RULES.iter().enumerate() {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            continue;
        }
        for (j, name) in MODES.iter().enumerate() {
            AppendMenuW(
                menu,
                if kind.mode(cfg) as usize == j {
                    MF_CHECKED
                } else {
                    MF_STRING
                },
                FIRST + i * 3 + j,
                wide(name).as_ptr(),
            );
        }
        AppendMenuW(rules, MF_POPUP, menu as usize, wide(label).as_ptr());
    }
    AppendMenuW(
        parent,
        MF_POPUP,
        rules as usize,
        wide("内置隐私规则").as_ptr(),
    );
    AppendMenuW(
        parent,
        MF_STRING,
        LAST,
        wide("自定义规则、内部域名与 AI 服务…").as_ptr(),
    );
}
fn settings() -> Result<Value, String> {
    let cfg = crate::ocr::preferences()?;
    if cfg.is_null() {
        Ok(json!({}))
    } else if cfg.is_object() {
        Ok(cfg)
    } else {
        Err("识别设置文件格式错误。".into())
    }
}
fn store(cfg: &Value) -> Result<(), String> {
    let path = crate::settings::directory()
        .map_err(|e| e.to_string())?
        .join("recognition.json");
    crate::settings::write_json(&path, cfg).map_err(|e| e.to_string())
}
pub(super) unsafe fn open(owner: HWND) -> Result<(), String> {
    if crate::webview_host::is_available() {
        return super::settings_window::show_tab(owner, 4);
    }
    show(owner)
}
pub(super) unsafe fn apply(owner: HWND, id: usize) -> Result<(), String> {
    if id == LAST {
        return open(owner);
    }
    let index = id - FIRST;
    let mut cfg = settings()?;
    cfg["Modes"][format!("{:?}", RULES[index / 3].0)] = (index % 3).into();
    store(&cfg)
}
unsafe fn show(owner: HWND) -> Result<(), String> {
    let class = wide("TapSnap.Native.PrivacyOptions");
    let existing = FindWindowW(class.as_ptr(), ptr::null());
    if !existing.is_null() {
        SetForegroundWindow(existing);
        return Ok(());
    }
    let cfg = settings()?;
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
    let window = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide("TapSnap · 隐私补查设置").as_ptr(),
        WS_CAPTION | WS_SYSMENU,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        645,
        614,
        owner,
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let entry = WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32;
    for (kind, text, id, x, y, w, h, style) in [
        ("STATIC", "自定义规则", 0, 12, 12, 180, 22, 0),
        (
            "LISTBOX",
            "",
            LIST,
            12,
            40,
            186,
            206,
            WS_BORDER | WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY as u32,
        ),
        ("STATIC", "名称", 0, 212, 40, 72, 22, 0),
        ("EDIT", "", NAME, 292, 36, 316, 26, entry),
        ("STATIC", "正则表达式", 0, 212, 82, 76, 22, 0),
        ("EDIT", "", REGEX, 292, 77, 316, 26, entry),
        ("STATIC", "命中时", 0, 212, 124, 70, 22, 0),
        (
            "COMBOBOX",
            "",
            MODE,
            292,
            118,
            316,
            128,
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        ),
        ("BUTTON", "新建", NEW, 212, 163, 86, 30, WS_TABSTOP),
        ("BUTTON", "保存规则", SAVE, 308, 163, 107, 30, WS_TABSTOP),
        ("BUTTON", "删除规则", DELETE, 425, 163, 105, 30, WS_TABSTOP),
        (
            "STATIC",
            "内部域名（多个域名用空格或逗号分隔）",
            0,
            12,
            266,
            420,
            23,
            0,
        ),
        ("EDIT", "", DOMAINS, 12, 295, 597, 28, entry),
        (
            "BUTTON",
            "保存域名",
            DOMAIN_SAVE,
            354,
            343,
            124,
            30,
            WS_TABSTOP,
        ),
        ("STATIC", "AI 模型服务地址", 0, 12, 386, 157, 24, 0),
        ("EDIT", "", AI_URL, 175, 381, 433, 26, entry),
        ("STATIC", "模型名称", 0, 12, 422, 156, 24, 0),
        ("EDIT", "", AI_MODEL, 175, 418, 433, 26, entry),
        ("STATIC", "更新 API Key（选填）", 0, 12, 459, 157, 24, 0),
        (
            "EDIT",
            "",
            AI_KEY,
            175,
            454,
            433,
            26,
            entry | ES_PASSWORD as u32,
        ),
        (
            "BUTTON",
            "保存模型设置",
            AI_SAVE,
            175,
            505,
            130,
            30,
            WS_TABSTOP,
        ),
        (
            "BUTTON",
            "移除该服务密钥",
            AI_CLEAR,
            316,
            505,
            140,
            30,
            WS_TABSTOP,
        ),
        ("BUTTON", "关闭", IDCANCEL, 489, 505, 119, 30, WS_TABSTOP),
    ] {
        let c = CreateWindowExW(
            0,
            wide(kind).as_ptr(),
            wide(text).as_ptr(),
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
        if c.is_null() {
            DestroyWindow(window);
            return Err("无法创建隐私设置控件。".into());
        }
        SendMessageW(c, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
    }
    for name in MODES {
        SendMessageW(
            GetDlgItem(window, MODE),
            CB_ADDSTRING,
            0,
            wide(name).as_ptr() as isize,
        );
    }
    SetDlgItemTextW(
        window,
        DOMAINS,
        wide(cfg["InternalDomains"].as_str().unwrap_or("")).as_ptr(),
    );
    for (id, key) in [(AI_URL, "AiEndpoint"), (AI_MODEL, "AiModel")] {
        SetDlgItemTextW(window, id, wide(cfg[key].as_str().unwrap_or("")).as_ptr());
    }
    reload(window, &cfg, None);
    crate::ui_theme::modernize_dialog(window);
    ShowWindow(window, SW_SHOW);
    SetForegroundWindow(window);
    Ok(())
}
unsafe fn load_rule(h: HWND, r: &Value) {
    for (id, key) in [(NAME, "Name"), (REGEX, "Pattern")] {
        SetDlgItemTextW(h, id, wide(r[key].as_str().unwrap_or("")).as_ptr());
    }
    SendMessageW(
        GetDlgItem(h, MODE),
        CB_SETCURSEL,
        Mode::read(&r["Mode"], Mode::Automatic) as usize,
        0,
    );
}
unsafe fn reload(h: HWND, cfg: &Value, index: Option<usize>) {
    let list = GetDlgItem(h, LIST);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for r in cfg["CustomRules"].as_array().into_iter().flatten() {
        SendMessageW(
            list,
            LB_ADDSTRING,
            0,
            wide(r["Name"].as_str().unwrap_or("自定义规则")).as_ptr() as isize,
        );
    }
    if let Some(i) = index {
        SendMessageW(list, LB_SETCURSEL, i, 0);
        load_rule(h, &cfg["CustomRules"][i]);
    } else {
        load_rule(h, &Value::Null);
    }
}
unsafe fn value(h: HWND, id: i32) -> String {
    let c = GetDlgItem(h, id);
    let len = GetWindowTextLengthW(c);
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(c, buf.as_mut_ptr(), len + 1);
    String::from_utf16_lossy(&buf[..n as usize])
}
unsafe fn handle(h: HWND, id: i32) -> Result<(), String> {
    let mut cfg = settings()?;
    let sel = SendMessageW(GetDlgItem(h, LIST), LB_GETCURSEL, 0, 0);
    let pos = usize::try_from(sel).ok();
    match id {
        LIST => {
            if let Some(i) = pos {
                load_rule(h, &cfg["CustomRules"][i])
            }
        }
        NEW => {
            SendMessageW(GetDlgItem(h, LIST), LB_SETCURSEL, usize::MAX, 0);
            load_rule(h, &Value::Null);
        }
        AI_SAVE | AI_CLEAR => {
            if id == AI_CLEAR
                && MessageBoxW(
                    h,
                    wide("移除该模型服务保存的 API Key？").as_ptr(),
                    wide("TapSnap").as_ptr(),
                    MB_YESNO | MB_DEFBUTTON2,
                ) != IDYES
            {
                return Ok(());
            }
            let key = zeroize::Zeroizing::new(value(h, AI_KEY));
            crate::privacy::ai::configure(
                &value(h, AI_URL),
                &value(h, AI_MODEL),
                if id == AI_SAVE && !key.is_empty() {
                    Some(key.as_str())
                } else {
                    None
                },
                id == AI_CLEAR,
            )?;
            SetDlgItemTextW(h, AI_KEY, wide("").as_ptr());
        }
        DOMAIN_SAVE => {
            cfg["InternalDomains"] = value(h, DOMAINS).into();
            store(&cfg)?;
        }
        SAVE | DELETE => {
            if cfg["CustomRules"].is_null() {
                cfg["CustomRules"] = json!([])
            }
            let rules = cfg["CustomRules"]
                .as_array_mut()
                .ok_or("原有自定义规则格式不正确。")?;
            let selected = if id == DELETE {
                let Some(i) = pos.filter(|i| *i < rules.len()) else {
                    return Ok(());
                };
                if MessageBoxW(
                    h,
                    wide("删除选中的自定义隐私规则？").as_ptr(),
                    wide("TapSnap").as_ptr(),
                    MB_YESNO | MB_DEFBUTTON2,
                ) != IDYES
                {
                    return Ok(());
                }
                rules.remove(i);
                None
            } else {
                let name = value(h, NAME);
                let pattern = value(h, REGEX);
                if name.trim().is_empty() || pattern.is_empty() {
                    return Err("请输入规则名称和正则表达式。".into());
                }
                let mode = SendMessageW(GetDlgItem(h, MODE), CB_GETCURSEL, 0, 0) as usize;
                let rule = json!({"Name":name,"Pattern":pattern,"Mode":mode});
                let i = pos.unwrap_or(rules.len());
                if i < rules.len() {
                    rules[i] = rule
                } else {
                    rules.push(rule)
                }
                Some(i)
            };
            crate::privacy::validate_custom(&cfg)?;
            store(&cfg)?;
            reload(h, &cfg, selected);
        }
        IDCANCEL => {
            DestroyWindow(h);
        }
        _ => {}
    }
    Ok(())
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND {
        let id = w as u16 as i32;
        if id == LIST && (w >> 16) as u32 != LBN_SELCHANGE {
            return 0;
        }
        if matches!(
            id,
            LIST | NEW | SAVE | DELETE | DOMAIN_SAVE | AI_SAVE | AI_CLEAR | IDCANCEL
        ) {
            if let Err(e) = handle(h, id) {
                report(h, &e)
            }
        }
        return 0;
    }
    DefWindowProcW(h, msg, w, l)
}
