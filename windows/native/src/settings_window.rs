use super::{
    floating, overlay, presets, privacy_options, report, shortcut_label, shortcut_window,
    translation_options, wide, COMMANDS,
};
use crate::{
    ocr, ocr_installer, pin,
    privacy::{Mode as PrivacyMode, RULES as PRIVACY_RULES},
    rapid, settings,
    ui_controls::{paint_d2d, Align, ButtonTone, UiCanvas},
    ui_theme::{style_window, Backdrop, CornerStyle},
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    mem, ptr,
    rc::Rc,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, SetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM,
    },
    Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
        EndPaint, InvalidateRect, SelectObject, PAINTSTRUCT, SRCCOPY,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_BACK, VK_DELETE, VK_ESCAPE, VK_F1,
            VK_F24, VK_RETURN, VK_TAB,
        },
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "TapSnap.Rust.SettingsCenter";
const PROGRESS_TIMER: usize = 71;

const TABS: &[&str] = &[
    "常规与截图",
    "高精度 OCR",
    "长截图与录屏",
    "隐私与翻译",
    "快捷键与工具",
];

const SAVE_FORMATS: &[&str] = &["png", "jpg", "webp", "avif"];
const BORDER_STYLES: &[&str] = &[
    "经典蔚蓝",
    "极光流动",
    "液态玻璃",
    "琥珀鎏金",
    "翡翠青翠",
    "玫瑰绯红",
    "高对比",
];
const GALLERY_THEMES: &[&str] = &[
    "现代卡片",
    "扭绞麻绳",
    "徕卡伞绳",
    "双轨垂绳",
    "编织宽带",
    "暗房胶片",
    "日光白胶片",
];
const PIN_FRAMES: &[&str] = &[
    "极简无框",
    "磨砂画框",
    "自适应溢光",
    "暗夜悬浮",
    "暖白相纸",
    "霓虹强调",
];
const TRANSLATE_STYLES: &[&str] = &[
    "分块卡片",
    "语义胶囊",
    "聚光取词",
    "双语高亮",
    "灵动岛",
];
const LONGSHOT_OVERLAPS: &[&str] = &["宽松", "标准", "严格"];
const CLICK_STYLES: &[&str] = &[
    "双环水波",
    "单环极简",
    "光晕弥散",
    "脉冲实心",
    "十字准星",
    "四角对焦",
    "菱形星芒",
    "放射射线",
    "三圈涟漪",
    "霓虹双色",
    "圆角方框",
    "虚线光圈",
    "聚光微点",
    "星形火花",
];
const SCROLL_STYLES: &[&str] = &[
    "双折线箭头",
    "流光单箭",
    "三点轨迹",
    "胶囊滚轮",
    "极简方向条",
];
const OCR_ENGINES: &[&str] = &["自动", "高精度", "系统 OCR", "Tesseract"];
const OCR_LANGS: &[(&str, &str)] = &[
    ("", "自动"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("en-US", "英语"),
];

#[derive(Clone)]
enum HitAction {
    SelectTab(usize),
    ToggleGeneral(&'static str, bool),
    SetFormat(&'static str),
    CycleBorderStyle,
    CycleGalleryTheme,
    CyclePinFrame,
    CycleTranslateStyle,
    SetLongShotOverlap(u64),
    CycleClickStyle,
    CycleScrollStyle,
    ToggleRecBool(&'static str, bool),
    SetOcrEngine(u64),
    SetOcrLang(&'static str),
    SetOcrTier(&'static str),
    InstallOcrComponent,
    InstallOcrServer,
    ToggleRecord60Fps,
    OpenShortcuts,
    OpenToolbar,
    OpenPresets,
    OpenPinGroups,
    OpenPrivacyRules,
    OpenTranslation,
}

struct HitTarget {
    rect: D2D_RECT_F,
    action: HitAction,
    disabled: bool,
}

struct State {
    owner: HWND,
    tab: usize,
    hover_x: f32,
    hover_y: f32,
    hits: Vec<HitTarget>,
    general: Value,
    rec: Value,
}

impl State {
    fn reload(&mut self) {
        self.general = floating::config().unwrap_or_else(|_| json!({}));
        self.rec = ocr::preferences().unwrap_or_else(|_| json!({}));
    }

    fn is_hovered(&self, r: D2D_RECT_F) -> bool {
        self.hover_x >= r.left
            && self.hover_x <= r.right
            && self.hover_y >= r.top
            && self.hover_y <= r.bottom
    }

    fn general_bool(&self, key: &str, default: bool) -> bool {
        self.general[key].as_bool().unwrap_or(default)
    }

    fn rec_bool(&self, key: &str, default: bool) -> bool {
        self.rec[key].as_bool().unwrap_or(default)
    }
}

pub(super) unsafe fn show(owner: HWND) -> Result<(), String> {
    show_tab(owner, 0)
}

pub(super) unsafe fn show_tab(owner: HWND, tab: usize) -> Result<(), String> {
    let class = wide(CLASS);
    let existing = FindWindowW(class.as_ptr(), ptr::null());
    if !existing.is_null() {
        ShowWindow(existing, SW_RESTORE);
        SetForegroundWindow(existing);
        if crate::webview_host::has_host(existing) {
            push_web_state(existing);
            crate::webview_host::post_json(
                existing,
                &json!({ "type": "selectTab", "tab": tab.min(6) }),
            );
        } else {
            let raw = GetWindowLongPtrW(existing, GWLP_USERDATA) as *const RefCell<State>;
            if !raw.is_null() {
                if let Ok(mut s) = (*raw).try_borrow_mut() {
                    s.tab = tab.min(TABS.len() - 1);
                }
                InvalidateRect(existing, ptr::null(), 0);
            }
        }
        return Ok(());
    }
    let module = GetModuleHandleW(ptr::null());
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: module,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..mem::zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut state = State {
        owner,
        tab: tab.min(TABS.len() - 1),
        hover_x: -1.0,
        hover_y: -1.0,
        hits: Vec::new(),
        general: json!({}),
        rec: json!({}),
    };
    state.reload();
    let rc = Rc::new(RefCell::new(state));
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("TapSnap · 设置中心").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        920,
        650,
        ptr::null_mut(),
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let raw = Rc::into_raw(rc);
    SetLastError(0);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
    if GetLastError() != 0 {
        drop(Rc::from_raw(raw));
        DestroyWindow(hwnd);
        return Err("无法初始化设置中心".into());
    }
    style_window(hwnd, CornerStyle::Round, Backdrop::None);
    attach_webview(hwnd, tab.min(6));
    SetTimer(hwnd, PROGRESS_TIMER, 150, None);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    Ok(())
}

unsafe fn attach_webview(hwnd: HWND, initial_tab: usize) {
    let theme = if crate::ui_theme::is_dark_mode() {
        "dark"
    } else {
        "light"
    };
    let html = include_str!("ui_web/settings.html")
        .replace("__THEME__", theme)
        .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
    if crate::webview_host::attach(
        hwnd,
        html,
        Box::new(|win, raw| handle_web_message(win, raw)),
    ) {
        push_web_state(hwnd);
        if initial_tab > 0 {
            crate::webview_host::post_json(
                hwnd,
                &json!({ "type": "selectTab", "tab": initial_tab }),
            );
        }
    }
}

unsafe fn push_web_state(hwnd: HWND) {
    if !crate::webview_host::has_host(hwnd) {
        return;
    }
    let general = floating::config().unwrap_or_else(|_| json!({}));
    let rec = ocr::preferences().unwrap_or_else(|_| json!({}));
    let prog = ocr_installer::current_progress();
    let tr = crate::translation::read_options().unwrap_or(crate::translation::TranslationOptions {
        provider: "Google".into(),
        endpoint: String::new(),
        model: String::new(),
        target: "zh-Hans".into(),
        app_id: String::new(),
        region: String::new(),
    });

    let builtin_rules: Vec<Value> = PRIVACY_RULES
        .iter()
        .map(|(kind, label, _)| {
            json!({
                "key": format!("{kind:?}"),
                "label": label,
                "mode": kind.mode(&rec) as usize,
            })
        })
        .collect();
    let custom_rules: Vec<Value> = rec["CustomRules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            json!({
                "name": r["Name"].as_str().unwrap_or(""),
                "pattern": r["Pattern"].as_str().unwrap_or(""),
                "mode": PrivacyMode::read(&r["Mode"], PrivacyMode::Automatic) as usize,
            })
        })
        .collect();

    let global_shortcuts: Vec<Value> = COMMANDS
        .iter()
        .enumerate()
        .map(|(i, cmd)| {
            let (m, k) = settings::shortcut(cmd.key, cmd.default);
            json!({
                "index": i,
                "key": cmd.key,
                "label": cmd.label,
                "display": shortcut_label(m, k),
                "defaultDisplay": shortcut_label(cmd.default.0, cmd.default.1),
                "mods": m,
                "vk": k,
            })
        })
        .collect();
    let local_shortcuts: Vec<Value> = overlay::selection_commands::operations()
        .enumerate()
        .map(|(i, op)| {
            let (m, k) = op.binding(&general).unwrap_or((0, 0));
            json!({
                "index": i,
                "title": op.title,
                "display": shortcut_label(m, k),
                "defaultDisplay": shortcut_label(op.default.0, op.default.1),
                "mods": m,
                "vk": k,
            })
        })
        .collect();

    let preset_list = presets::list().unwrap_or_default();
    let pin_groups = pin::group_list_json().unwrap_or_else(|_| json!([]));
    let toolbar_state = overlay::selection_commands::toolbar_state_json(&general);

    crate::webview_host::post_json(
        hwnd,
        &json!({
            "type": "state",
            "general": general,
            "rec": rec,
            "ocr": {
                "installed": rapid::is_installed(),
                "hasServer": rapid::has_server_models(),
                "progress": {
                    "active": prog.active,
                    "label": prog.label,
                    "downloaded": prog.downloaded,
                    "total": prog.total.unwrap_or(0),
                }
            },
            "translation": {
                "provider": tr.provider,
                "endpoint": tr.endpoint,
                "model": tr.model,
                "target": tr.target,
                "appId": tr.app_id,
                "region": tr.region,
            },
            "privacy": {
                "builtinRules": builtin_rules,
                "internalDomains": rec["InternalDomains"].as_str().unwrap_or(""),
                "customRules": custom_rules,
                "aiEndpoint": rec["AiEndpoint"].as_str().unwrap_or(""),
                "aiModel": rec["AiModel"].as_str().unwrap_or(""),
            },
            "shortcuts": {
                "global": global_shortcuts,
                "local": local_shortcuts,
            },
            "toolbar": toolbar_state,
            "presets": preset_list,
            "pinGroups": pin_groups,
        }),
    );
}

unsafe fn bind_shortcut_from_web(
    tray: HWND,
    is_global: bool,
    index: usize,
    mods: u32,
    vk: u32,
) -> Result<String, String> {
    let config = floating::config().map_err(|e| e.to_string())?;
    let total_index = if is_global {
        if index >= COMMANDS.len() {
            return Err("无效的全局快捷键索引。".into());
        }
        index
    } else {
        if overlay::selection_commands::operations().nth(index).is_none() {
            return Err("无效的操作快捷键索引。".into());
        }
        COMMANDS.len() + index
    };
    if !is_global && mods == 0 && (vk == u32::from(VK_BACK) || vk == u32::from(VK_DELETE)) {
        if let Some(op) = overlay::selection_commands::operations().nth(index) {
            op.save((0, 0))?;
            return Ok("已清除该操作快捷键".into());
        }
    }
    if !is_global && mods == 0 && (vk == u32::from(VK_RETURN) || vk == u32::from(VK_TAB)) {
        return Err("回车和 Tab 用于确认和切换焦点，请换一个键位。".into());
    }
    if is_global && vk != 0 && mods == 0 && !(u32::from(VK_F1)..=u32::from(VK_F24)).contains(&vk) {
        return Err("全局快捷键请搭配 Ctrl / Alt / Shift / Win，或单独使用 F1–F24。".into());
    }
    if vk != 0
        && (COMMANDS
            .iter()
            .enumerate()
            .any(|(i, c)| i != total_index && settings::shortcut(c.key, c.default) == (mods, vk))
            || overlay::selection_commands::operations()
                .enumerate()
                .any(|(i, o)| COMMANDS.len() + i != total_index && o.binding(&config) == Some((mods, vk))))
    {
        return Err("此快捷键已由 TapSnap 的其他功能使用。".into());
    }
    if !is_global {
        let op = overlay::selection_commands::operations()
            .nth(index)
            .ok_or("无效的操作快捷键。")?;
        op.save((mods, vk))?;
        return Ok(if vk == 0 {
            "已清除快捷键".into()
        } else {
            format!("已更新为 {}", shortcut_label(mods, vk))
        });
    }
    let command = &COMMANDS[index];
    let original = settings::shortcut(command.key, command.default);
    if original == (mods, vk) {
        return Ok(format!("当前已为 {}", shortcut_label(mods, vk)));
    }
    let id = (index + 1) as i32;
    UnregisterHotKey(tray, id);
    let result = if vk != 0 && RegisterHotKey(tray, id, mods | MOD_NOREPEAT, vk) == 0 {
        Err("Windows 无法注册此快捷键（可能已被其他软件占用），请换一个组合。".to_string())
    } else {
        settings::set_shortcut(command.key, mods, vk)
    };
    if let Err(error) = result {
        UnregisterHotKey(tray, id);
        if original.1 != 0 {
            RegisterHotKey(tray, id, original.0 | MOD_NOREPEAT, original.1);
        }
        return Err(error);
    }
    Ok(if vk == 0 {
        format!("已清除「{}」快捷键", command.label)
    } else {
        format!("「{}」已绑定为 {}", command.label, shortcut_label(mods, vk))
    })
}

unsafe fn handle_web_message(hwnd: HWND, raw: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let owner = {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
        if ptr.is_null() {
            hwnd
        } else {
            (*ptr).try_borrow().map(|s| s.owner).unwrap_or(hwnd)
        }
    };
    let mut toast_msg: Option<String> = None;
    let res: Result<(), String> = match msg["type"].as_str().unwrap_or("") {
        "close" => {
            DestroyWindow(hwnd);
            return;
        }
        "setGeneral" => {
            if let Some(key) = msg["key"].as_str() {
                let val = msg["value"].clone();
                floating::update_settings(|m| {
                    m.insert(key.to_owned(), val);
                })
            } else {
                Ok(())
            }
        }
        "toggleGeneral" => {
            if let Some(key) = msg["key"].as_str() {
                let def = msg["def"].as_bool().unwrap_or(false);
                floating::update_settings(|m| {
                    let cur = m.get(key).and_then(Value::as_bool).unwrap_or(def);
                    m.insert(key.to_owned(), Value::from(!cur));
                })
            } else {
                Ok(())
            }
        }
        "setRec" => {
            if let Some(key) = msg["key"].as_str() {
                let val = msg["value"].clone();
                let r = update_recognition(|cfg| {
                    cfg[key] = val;
                });
                if key == "OcrModelTier" {
                    rapid::reset_worker();
                }
                r
            } else {
                Ok(())
            }
        }
        "toggleRec" => {
            if let Some(key) = msg["key"].as_str() {
                let def = msg["def"].as_bool().unwrap_or(false);
                update_recognition(|cfg| {
                    let cur = cfg[key].as_bool().unwrap_or(def);
                    cfg[key] = Value::from(!cur);
                })
            } else {
                Ok(())
            }
        }
        "installOcr" => ocr_installer::install_component_async(hwnd),
        "installServer" => ocr_installer::install_server_models_async(hwnd),
        "loadTranslationProvider" => {
            let provider = msg["provider"].as_str().unwrap_or("Google");
            match crate::translation::read_provider_options(provider) {
                Ok(p) => {
                    crate::webview_host::post_json(
                        hwnd,
                        &json!({
                            "type": "translationProvider",
                            "provider": p.provider,
                            "endpoint": p.endpoint,
                            "model": p.model,
                            "appId": p.app_id,
                            "region": p.region,
                        }),
                    );
                    return;
                }
                Err(e) => Err(e),
            }
        }
        "saveTranslation" => {
            let opts = crate::translation::TranslationOptions {
                provider: msg["provider"].as_str().unwrap_or("Google").to_owned(),
                endpoint: msg["endpoint"].as_str().unwrap_or("").to_owned(),
                model: msg["model"].as_str().unwrap_or("").to_owned(),
                target: msg["target"].as_str().unwrap_or("zh-Hans").to_owned(),
                app_id: msg["appId"].as_str().unwrap_or("").to_owned(),
                region: msg["region"].as_str().unwrap_or("").to_owned(),
            };
            let key = zeroize::Zeroizing::new(msg["key"].as_str().unwrap_or("").to_owned());
            let r = crate::translation::save_options(
                &opts,
                (!key.is_empty()).then_some(key.as_str()),
            );
            if r.is_ok() {
                toast_msg = Some("翻译引擎配置已保存".into());
            }
            r
        }
        "setPrivacyMode" => {
            let kind = msg["kind"].as_str().unwrap_or("");
            let mode = msg["mode"].as_u64().unwrap_or(0).min(2);
            if kind.is_empty() {
                Ok(())
            } else {
                update_recognition(|cfg| {
                    if !cfg["Modes"].is_object() {
                        cfg["Modes"] = json!({});
                    }
                    cfg["Modes"][kind] = json!(mode);
                })
            }
        }
        "saveInternalDomains" => {
            let domains = msg["domains"].as_str().unwrap_or("").to_owned();
            let r = update_recognition(|cfg| {
                cfg["InternalDomains"] = json!(domains);
            });
            if r.is_ok() {
                toast_msg = Some("内部域名列表已保存".into());
            }
            r
        }
        "saveCustomRule" => {
            let name = msg["name"].as_str().unwrap_or("").trim().to_owned();
            let pattern = msg["pattern"].as_str().unwrap_or("").to_owned();
            let mode = msg["mode"].as_u64().unwrap_or(0).min(2);
            let index = msg["index"].as_u64().map(|n| n as usize);
            if name.is_empty() || pattern.is_empty() {
                Err("请输入规则名称和正则表达式。".into())
            } else {
                let mut cfg = ocr::preferences().unwrap_or_else(|_| json!({}));
                if !cfg.is_object() {
                    cfg = json!({});
                }
                if !cfg["CustomRules"].is_array() {
                    cfg["CustomRules"] = json!([]);
                }
                if let Some(arr) = cfg["CustomRules"].as_array_mut() {
                    let rule = json!({ "Name": name, "Pattern": pattern, "Mode": mode });
                    if let Some(i) = index.filter(|&i| i < arr.len()) {
                        arr[i] = rule;
                    } else {
                        arr.push(rule);
                    }
                }
                let r = crate::privacy::validate_custom(&cfg).and_then(|_| {
                    let path = settings::directory()
                        .map_err(|e| e.to_string())?
                        .join("recognition.json");
                    settings::write_json(&path, &cfg).map_err(|e| e.to_string())
                });
                if r.is_ok() {
                    toast_msg = Some("自定义脱敏规则已保存".into());
                }
                r
            }
        }
        "deleteCustomRule" => {
            let index = msg["index"].as_u64().map(|n| n as usize);
            if let Some(i) = index {
                let r = update_recognition(|cfg| {
                    if let Some(arr) = cfg["CustomRules"].as_array_mut() {
                        if i < arr.len() {
                            arr.remove(i);
                        }
                    }
                });
                if r.is_ok() {
                    toast_msg = Some("已删除自定义规则".into());
                }
                r
            } else {
                Ok(())
            }
        }
        "savePrivacyAi" => {
            let endpoint = msg["endpoint"].as_str().unwrap_or("");
            let model = msg["model"].as_str().unwrap_or("");
            let clear = msg["clearKey"].as_bool().unwrap_or(false);
            let key = zeroize::Zeroizing::new(msg["key"].as_str().unwrap_or("").to_owned());
            let r = crate::privacy::ai::configure(
                endpoint,
                model,
                if !clear && !key.is_empty() {
                    Some(key.as_str())
                } else {
                    None
                },
                clear,
            );
            if r.is_ok() {
                toast_msg = Some(if clear {
                    "已移除 AI 补查密钥".into()
                } else {
                    "AI 隐私补查配置已保存".into()
                });
            }
            r
        }
        "bindShortcut" => {
            let is_global = msg["isGlobal"].as_bool().unwrap_or(true);
            let index = msg["index"].as_u64().unwrap_or(0) as usize;
            let mods = msg["mods"].as_u64().unwrap_or(0) as u32;
            let vk = msg["vk"].as_u64().unwrap_or(0) as u32;
            match bind_shortcut_from_web(owner, is_global, index, mods, vk) {
                Ok(m) => {
                    toast_msg = Some(m);
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
        "restoreShortcut" => {
            let is_global = msg["isGlobal"].as_bool().unwrap_or(true);
            let index = msg["index"].as_u64().unwrap_or(0) as usize;
            let default = if is_global {
                COMMANDS.get(index).map(|c| c.default)
            } else {
                overlay::selection_commands::operations()
                    .nth(index)
                    .map(|o| o.default)
            };
            if let Some((mods, vk)) = default {
                match bind_shortcut_from_web(owner, is_global, index, mods, vk) {
                    Ok(m) => {
                        toast_msg = Some(m);
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(())
            }
        }
        "savePreset" => {
            let index = msg["index"].as_u64().map(|n| n as usize);
            let r = presets::save_entry(index, &msg["preset"]).map(|_| ());
            if r.is_ok() {
                toast_msg = Some("截图预设已保存".into());
            }
            r
        }
        "deletePreset" => {
            if let Some(i) = msg["index"].as_u64().map(|n| n as usize) {
                let r = presets::delete_entry(i);
                if r.is_ok() {
                    toast_msg = Some("已删除截图预设".into());
                }
                r
            } else {
                Ok(())
            }
        }
        "usePreset" => {
            if let Some(i) = msg["index"].as_u64().map(|n| n as usize) {
                let preset_res = presets::list().and_then(|rows| {
                    rows.get(i)
                        .ok_or_else(|| "未找到该预设。".to_string())
                        .and_then(presets::from_value)
                });
                match preset_res {
                    Ok(preset) => {
                        DestroyWindow(hwnd);
                        if let Err(e) = overlay::open_preset(preset) {
                            report(owner, &e);
                        }
                        return;
                    }
                    Err(e) => Err(e),
                }
            } else {
                Ok(())
            }
        }
        "addPinGroup" => {
            let r = pin::add_group(msg["name"].as_str().unwrap_or(""));
            if r.is_ok() {
                toast_msg = Some("已新建贴图分组".into());
            }
            r
        }
        "renamePinGroup" => {
            let r = pin::rename_group(
                msg["oldName"].as_str().unwrap_or(""),
                msg["newName"].as_str().unwrap_or(""),
            );
            if r.is_ok() {
                toast_msg = Some("已重命名贴图分组".into());
            }
            r
        }
        "deletePinGroup" => {
            let r = pin::delete_group(msg["name"].as_str().unwrap_or(""));
            if r.is_ok() {
                toast_msg = Some("已删除分组（贴图已归入默认分组）".into());
            }
            r
        }
        "togglePinGroup" => {
            let r = pin::toggle_group_visibility(msg["name"].as_str().unwrap_or(""));
            if r.is_ok() {
                toast_msg = Some("已切换分组显示状态".into());
            }
            r
        }
        "restorePinGroupInteraction" => {
            let r = pin::restore_group_interaction(msg["name"].as_str().unwrap_or(""));
            if r.is_ok() {
                toast_msg = Some("已恢复该分组内贴图的鼠标操作".into());
            }
            r
        }
        "saveToolbar" => {
            let ids = msg["ids"].as_array().map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            });
            let r = overlay::selection_commands::save_toolbar_ids(ids);
            if r.is_ok() {
                toast_msg = Some("框选工具栏布局已保存".into());
            }
            r
        }
        "open" => match msg["target"].as_str().unwrap_or("") {
            "shortcuts" => {
                shortcut_window::show(owner);
                Ok(())
            }
            "toolbar" => overlay::selection_commands::configure_toolbar(owner),
            "presets" => presets::show(owner, None),
            "pinGroups" => pin::groups(owner),
            "privacy" => privacy_options::open(owner),
            "translation" => translation_options::show(owner),
            _ => Ok(()),
        },
        _ => Ok(()),
    };
    if let Err(err) = res {
        crate::webview_host::post_json(
            hwnd,
            &json!({ "type": "toast", "message": err, "error": true }),
        );
    } else if let Some(ok_msg) = toast_msg {
        crate::webview_host::post_json(
            hwnd,
            &json!({ "type": "toast", "message": ok_msg, "error": false }),
        );
    }
    push_web_state(hwnd);
}

fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

unsafe fn render_frame(hwnd: HWND, state: &mut State, dc: windows_sys::Win32::Graphics::Gdi::HDC, client: RECT) {
    let dpi = GetDpiForWindow(hwnd).max(96);
    state.hits.clear();
    let _ = paint_d2d(dc, client, dpi, |ui| {
        let w = client.right as f32;
        let h = client.bottom as f32;
        let p = ui.palette;

        // Background canvas + left sidebar
        ui.fill_rect(rect_f(0.0, 0.0, w, h), p.canvas);
        let side_w = ui.dp(196.0).min(w * 0.34);
        ui.fill_rect(rect_f(0.0, 0.0, side_w, h), p.sidebar);
        ui.draw_line(
            D2D_POINT_2F { x: side_w, y: 0.0 },
            D2D_POINT_2F { x: side_w, y: h },
            p.divider,
            1.0,
        );

        // Brand title + Rust Native badge in sidebar
        ui.draw_text(
            "TapSnap",
            rect_f(ui.dp(20.0), ui.dp(18.0), side_w - ui.dp(14.0), ui.dp(44.0)),
            18.0,
            2,
            Align::Left,
            p.text,
            false,
        );
        ui.draw_badge(
            rect_f(ui.dp(20.0), ui.dp(48.0), ui.dp(116.0), ui.dp(68.0)),
            "Rust Native",
            p.accent_soft,
            p.accent,
        );

        // Sidebar tabs
        let mut ty = ui.dp(86.0);
        let tab_h = ui.dp(36.0);
        for (idx, &title) in TABS.iter().enumerate() {
            let r = rect_f(ui.dp(12.0), ty, side_w - ui.dp(12.0), ty + tab_h);
            let active = state.tab == idx;
            let hovered = state.is_hovered(r);
            if active {
                ui.fill_rounded(r, ui.dp(8.0), p.accent_soft);
                // Subtle left accent indicator bar
                ui.fill_rounded(
                    rect_f(r.left + ui.dp(2.0), r.top + ui.dp(8.0), r.left + ui.dp(5.0), r.bottom - ui.dp(8.0)),
                    ui.dp(2.0),
                    p.accent,
                );
            } else if hovered {
                ui.fill_rounded(r, ui.dp(8.0), p.card_hover);
            }
            ui.draw_text(
                title,
                rect_f(r.left + ui.dp(14.0), r.top, r.right - ui.dp(8.0), r.bottom),
                13.0,
                if active { 1 } else { 0 },
                Align::Left,
                if active { p.accent } else { p.text },
                false,
            );
            state.hits.push(HitTarget {
                rect: r,
                action: HitAction::SelectTab(idx),
                disabled: false,
            });
            ty += tab_h + ui.dp(4.0);
        }

        // Right main pane
        let pad = ui.dp(24.0);
        let left = side_w + pad;
        let right = (w - pad).max(left + ui.dp(260.0));
        let mut y = ui.dp(22.0);

        ui.draw_text(
            TABS[state.tab],
            rect_f(left, y, right, y + ui.dp(30.0)),
            19.0,
            2,
            Align::Left,
            p.text,
            false,
        );
        y += ui.dp(40.0);

        match state.tab {
            0 => render_general_tab(ui, state, left, right, y),
            1 => render_ocr_tab(ui, state, left, right, y),
            2 => render_capture_media_tab(ui, state, left, right, y),
            3 => render_privacy_translation_tab(ui, state, left, right, y),
            _ => render_shortcuts_tab(ui, state, left, right, y),
        }
    });
}

unsafe fn draw_toggle_row(
    ui: &UiCanvas<'_>,
    state: &mut State,
    left: f32,
    right: f32,
    y: f32,
    title: &str,
    desc: &str,
    on: bool,
    action: HitAction,
    divider: bool,
) -> f32 {
    let row_h = ui.dp(46.0);
    let p = ui.palette;
    ui.draw_text(
        title,
        rect_f(left + ui.dp(16.0), y + ui.dp(5.0), right - ui.dp(72.0), y + ui.dp(25.0)),
        13.0,
        0,
        Align::Left,
        p.text,
        false,
    );
    ui.draw_text(
        desc,
        rect_f(left + ui.dp(16.0), y + ui.dp(24.0), right - ui.dp(72.0), y + ui.dp(42.0)),
        11.2,
        0,
        Align::Left,
        p.muted,
        false,
    );
    let cy = y + row_h * 0.5;
    let probe = rect_f(right - ui.dp(60.0), cy - ui.dp(14.0), right - ui.dp(14.0), cy + ui.dp(14.0));
    let hovered = state.is_hovered(probe);
    let toggle_rect = ui.draw_toggle(right - ui.dp(16.0), cy, on, hovered);
    state.hits.push(HitTarget {
        rect: rect_f(
            toggle_rect.left - ui.dp(6.0),
            toggle_rect.top - ui.dp(6.0),
            toggle_rect.right + ui.dp(6.0),
            toggle_rect.bottom + ui.dp(6.0),
        ),
        action,
        disabled: false,
    });
    if divider {
        ui.draw_line(
            D2D_POINT_2F {
                x: left + ui.dp(16.0),
                y: y + row_h,
            },
            D2D_POINT_2F {
                x: right - ui.dp(16.0),
                y: y + row_h,
            },
            p.divider,
            1.0,
        );
    }
    y + row_h
}

unsafe fn draw_segmented(
    ui: &UiCanvas<'_>,
    state: &mut State,
    r: D2D_RECT_F,
    labels: &[&str],
    selected: usize,
    make_action: impl Fn(usize) -> HitAction,
) {
    let p = ui.palette;
    let pad = ui.dp(3.0);
    ui.fill_rounded(r, ui.dp(8.0), p.sidebar);
    ui.stroke_rounded(r, ui.dp(8.0), p.card_border, 1.0);
    let n = labels.len().max(1) as f32;
    let inner_w = (r.right - r.left - pad * 2.0).max(1.0);
    let slot_w = inner_w / n;
    for (i, &label) in labels.iter().enumerate() {
        let item = rect_f(
            r.left + pad + i as f32 * slot_w,
            r.top + pad,
            r.left + pad + (i + 1) as f32 * slot_w,
            r.bottom - pad,
        );
        let active = i == selected;
        let hovered = state.is_hovered(item);
        if active {
            ui.fill_rounded(item, ui.dp(6.0), p.accent);
        } else if hovered {
            ui.fill_rounded(item, ui.dp(6.0), p.card_hover);
        }
        ui.draw_text(
            label,
            item,
            12.0,
            if active { 1 } else { 0 },
            Align::Center,
            if active {
                crate::ui_controls::rgba(255, 255, 255, 1.0)
            } else {
                p.text
            },
            false,
        );
        state.hits.push(HitTarget {
            rect: item,
            action: make_action(i),
            disabled: false,
        });
    }
}

unsafe fn render_general_tab(ui: &UiCanvas<'_>, state: &mut State, left: f32, right: f32, mut y: f32) {
    let rows: &[(&str, &str, &str, bool)] = &[
        ("CopyAfterConfirm", "确认截图后自动复制", "按下 Enter 或确认截图时自动写入剪贴板", true),
        ("SaveAfterConfirm", "确认截图后自动保存", "同时按默认命名规则保存到截图目录", false),
        ("AutoSnapSelection", "智能窗口吸附", "悬停时自动探测窗口与控件边界，单击即选", true),
        ("ShowMagnifier", "框选时显示像素放大镜", "精准取色（C 复制色值，Shift 切换格式）", true),
        ("ShowSelectionSize", "显示选区尺寸徽章", "在选区左上角实时显示物理像素宽高", true),
        ("PinLiveText", "贴图内直接划选文字", "鼠标移到贴图文字自动切换工字光标，拖选即复制", true),
        ("IncludePinsInScreenshots", "截图包含桌面贴图", "允许把已贴在屏幕上的参考图一并截入", false),
    ];
    let card_h = ui.dp(46.0) * rows.len() as f32;
    ui.draw_card(rect_f(left, y, right, y + card_h), 10.0);
    for (i, &(key, title, desc, def)) in rows.iter().enumerate() {
        let on = state.general_bool(key, def);
        y = draw_toggle_row(
            ui,
            state,
            left,
            right,
            y,
            title,
            desc,
            on,
            HitAction::ToggleGeneral(key, def),
            i + 1 < rows.len(),
        );
    }

    y += ui.dp(16.0);
    let fmt_card = rect_f(left, y, right, y + ui.dp(62.0));
    ui.draw_card(fmt_card, 10.0);
    ui.draw_text(
        "默认导出格式",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(150.0), y + ui.dp(62.0)),
        13.0,
        1,
        Align::Left,
        ui.palette.text,
        false,
    );
    let current = state.general["SaveFormat"].as_str().unwrap_or("png");
    let sel = SAVE_FORMATS
        .iter()
        .position(|f| f.eq_ignore_ascii_case(current))
        .unwrap_or(0);
    let seg_r = rect_f(
        (right - ui.dp(276.0)).max(left + ui.dp(150.0)),
        y + ui.dp(14.0),
        right - ui.dp(16.0),
        y + ui.dp(48.0),
    );
    let labels = ["PNG", "JPG", "WebP", "AVIF"];
    draw_segmented(ui, state, seg_r, &labels, sel, |idx| {
        HitAction::SetFormat(SAVE_FORMATS[idx])
    });

    y += ui.dp(74.0);
    let style_card = rect_f(left, y, right, y + ui.dp(56.0));
    ui.draw_card(style_card, 10.0);
    ui.draw_text(
        "选区边框风格（7 套）",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(220.0), y + ui.dp(56.0)),
        13.0,
        1,
        Align::Left,
        ui.palette.text,
        false,
    );
    let style_idx = (state.general["SelectionBorderStyle"].as_u64().unwrap_or(0) as usize)
        % BORDER_STYLES.len();
    let style_btn = rect_f(
        right - ui.dp(156.0),
        y + ui.dp(11.0),
        right - ui.dp(16.0),
        y + ui.dp(45.0),
    );
    ui.draw_button(
        style_btn,
        &format!("{} ▸", BORDER_STYLES[style_idx]),
        ButtonTone::Secondary,
        state.is_hovered(style_btn),
        false,
    );
    state.hits.push(HitTarget {
        rect: style_btn,
        action: HitAction::CycleBorderStyle,
        disabled: false,
    });
}

unsafe fn render_ocr_tab(ui: &UiCanvas<'_>, state: &mut State, left: f32, right: f32, mut y: f32) {
    let p = ui.palette;
    let installed = rapid::is_installed();
    let has_server = rapid::has_server_models();
    let server_active = state.rec["OcrModelTier"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("server"));
    let progress = ocr_installer::current_progress();

    // Status + One-Click Installer Hero Card
    let hero_h = if progress.active { ui.dp(156.0) } else { ui.dp(122.0) };
    ui.draw_card(rect_f(left, y, right, y + hero_h), 10.0);

    let (badge_text, badge_bg, badge_fg) = if installed {
        if has_server && server_active {
            ("PP-OCRv5 Server · 极致精度", p.success_soft, p.success)
        } else {
            ("PP-OCRv5 Mobile · 已就绪", p.success_soft, p.success)
        }
    } else {
        ("未安装高精度组件（回退系统 OCR）", p.warning_soft, p.warning)
    };
    ui.draw_text(
        "本地高精度文字识别组件",
        rect_f(left + ui.dp(16.0), y + ui.dp(14.0), left + ui.dp(240.0), y + ui.dp(36.0)),
        14.0,
        1,
        Align::Left,
        p.text,
        false,
    );
    ui.draw_badge(
        rect_f(right - ui.dp(220.0), y + ui.dp(14.0), right - ui.dp(16.0), y + ui.dp(36.0)),
        badge_text,
        badge_bg,
        badge_fg,
    );
    ui.draw_text(
        "内置 2× 小字超分、透明图铺底、视觉行聚类、词级坐标与空闲自动释放，基础安装包保持 ~2 MB。",
        rect_f(left + ui.dp(16.0), y + ui.dp(40.0), right - ui.dp(16.0), y + ui.dp(62.0)),
        11.5,
        0,
        Align::Left,
        p.muted,
        false,
    );

    let btn_y = y + ui.dp(72.0);
    let btn1 = rect_f(left + ui.dp(16.0), btn_y, left + ui.dp(208.0), btn_y + ui.dp(34.0));
    ui.draw_button(
        btn1,
        if installed {
            "更新 / 重装 OCR 组件"
        } else {
            "一键安装高精度 OCR 组件"
        },
        ButtonTone::Primary,
        state.is_hovered(btn1),
        progress.active,
    );
    state.hits.push(HitTarget {
        rect: btn1,
        action: HitAction::InstallOcrComponent,
        disabled: progress.active,
    });

    let btn2 = rect_f(left + ui.dp(220.0), btn_y, left + ui.dp(430.0), btn_y + ui.dp(34.0));
    let btn2_label = if has_server {
        if server_active {
            "当前已启用 Server 模型"
        } else {
            "切换至 PP-OCRv5 Server"
        }
    } else {
        "下载极致精度模型 (Server)"
    };
    let btn2_disabled = progress.active || !installed || (has_server && server_active);
    ui.draw_button(
        btn2,
        btn2_label,
        ButtonTone::Secondary,
        state.is_hovered(btn2),
        btn2_disabled,
    );
    state.hits.push(HitTarget {
        rect: btn2,
        action: if has_server {
            HitAction::SetOcrTier("server")
        } else {
            HitAction::InstallOcrServer
        },
        disabled: btn2_disabled,
    });

    if installed && has_server && server_active {
        let btn3 = rect_f(left + ui.dp(442.0), btn_y, right - ui.dp(16.0), btn_y + ui.dp(34.0));
        if btn3.right - btn3.left > ui.dp(70.0) {
            ui.draw_button(
                btn3,
                "切回 Mobile",
                ButtonTone::Subtle,
                state.is_hovered(btn3),
                false,
            );
            state.hits.push(HitTarget {
                rect: btn3,
                action: HitAction::SetOcrTier("mobile"),
                disabled: false,
            });
        }
    }

    if progress.active {
        let pct = progress
            .total
            .filter(|&t| t > 0)
            .map(|t| (progress.downloaded as f32 / t as f32).clamp(0.0, 1.0));
        let status_text = if let Some(t) = progress.total.filter(|&t| t > 0) {
            format!(
                "{}  ({:.1} / {:.1} MB · {:.0}%)",
                progress.label,
                progress.downloaded as f64 / 1_048_576.0,
                t as f64 / 1_048_576.0,
                pct.unwrap_or(0.0) * 100.0
            )
        } else {
            progress.label.clone()
        };
        ui.draw_text(
            &status_text,
            rect_f(left + ui.dp(16.0), y + ui.dp(114.0), right - ui.dp(16.0), y + ui.dp(132.0)),
            11.5,
            0,
            Align::Left,
            p.accent,
            false,
        );
        ui.draw_progress(
            rect_f(left + ui.dp(16.0), y + ui.dp(136.0), right - ui.dp(16.0), y + ui.dp(144.0)),
            pct,
        );
    }

    y += hero_h + ui.dp(14.0);

    // Engine + Language card
    let cfg_h = ui.dp(106.0);
    ui.draw_card(rect_f(left, y, right, y + cfg_h), 10.0);
    ui.draw_text(
        "识别引擎",
        rect_f(left + ui.dp(16.0), y + ui.dp(8.0), left + ui.dp(130.0), y + ui.dp(48.0)),
        13.0,
        0,
        Align::Left,
        p.text,
        false,
    );
    let eng_idx = (state.rec["OcrEngine"].as_u64().unwrap_or(0) as usize).min(OCR_ENGINES.len() - 1);
    draw_segmented(
        ui,
        state,
        rect_f(left + ui.dp(136.0), y + ui.dp(11.0), right - ui.dp(16.0), y + ui.dp(45.0)),
        OCR_ENGINES,
        eng_idx,
        |idx| HitAction::SetOcrEngine(idx as u64),
    );
    ui.draw_line(
        D2D_POINT_2F { x: left + ui.dp(16.0), y: y + ui.dp(53.0) },
        D2D_POINT_2F { x: right - ui.dp(16.0), y: y + ui.dp(53.0) },
        p.divider,
        1.0,
    );
    ui.draw_text(
        "系统语言偏好",
        rect_f(left + ui.dp(16.0), y + ui.dp(58.0), left + ui.dp(130.0), y + ui.dp(98.0)),
        13.0,
        0,
        Align::Left,
        p.text,
        false,
    );
    let lang_cur = state.rec["OcrLanguages"].as_str().unwrap_or("");
    let lang_idx = OCR_LANGS
        .iter()
        .position(|(code, _)| *code == lang_cur)
        .unwrap_or(0);
    let lang_labels: Vec<&str> = OCR_LANGS.iter().map(|(_, l)| *l).collect();
    draw_segmented(
        ui,
        state,
        rect_f(left + ui.dp(136.0), y + ui.dp(61.0), right - ui.dp(16.0), y + ui.dp(95.0)),
        &lang_labels,
        lang_idx,
        |idx| HitAction::SetOcrLang(OCR_LANGS[idx].0),
    );

    y += cfg_h + ui.dp(14.0);

    // OCR output toggles
    let toggles: &[(&str, &str, &str, bool)] = &[
        ("OcrAutoCopy", "识别后自动复制", "识别完成立即将文字写入剪贴板", true),
        ("OcrCollapseNewlines", "自动复制时合并换行", "适合将 PDF / 网页多行段落粘贴为连续文本", false),
    ];
    let th = ui.dp(46.0) * toggles.len() as f32;
    ui.draw_card(rect_f(left, y, right, y + th), 10.0);
    for (i, &(key, title, desc, def)) in toggles.iter().enumerate() {
        let on = state.rec_bool(key, def);
        y = draw_toggle_row(
            ui,
            state,
            left,
            right,
            y,
            title,
            desc,
            on,
            HitAction::ToggleRecBool(key, def),
            i + 1 < toggles.len(),
        );
    }
}

unsafe fn render_capture_media_tab(ui: &UiCanvas<'_>, state: &mut State, left: f32, right: f32, mut y: f32) {
    let rows: &[(&str, &str, &str, bool)] = &[
        ("RecordCursor", "录制鼠标指针", "在录屏视频和 GIF 中保留鼠标光标", true),
        ("RecordSystemAudio", "录制系统声音", "通过 WASAPI 环回采集电脑播放音频", false),
        ("RecordMicrophone", "录制麦克风", "同步采集麦克风解说音频", false),
        ("RecordCamera", "摄像头画中画", "录制时在画面角落叠加摄像头预览", false),
        ("RecordShowClicks", "显示鼠标点击波纹", "演示操作时高亮左右键点击反馈", false),
        ("RecordShowScrolls", "显示滚轮方向提示", "在画面中展示上下/横向滚动指示", false),
        ("RecordShowKeys", "显示按键胶囊", "录制教程时实时显示按下的快捷键", false),
    ];
    let fps60 = state.general["RecordFrameRate"].as_u64() == Some(60);
    let card_h = ui.dp(46.0) * (rows.len() + 1) as f32;
    ui.draw_card(rect_f(left, y, right, y + card_h), 10.0);
    y = draw_toggle_row(
        ui,
        state,
        left,
        right,
        y,
        "60 FPS 流畅录屏",
        "关闭时为 30 FPS，60 FPS 适合高帧率动画与 UI 演示",
        fps60,
        HitAction::ToggleRecord60Fps,
        true,
    );
    for (i, &(key, title, desc, def)) in rows.iter().enumerate() {
        let on = state.general_bool(key, def);
        y = draw_toggle_row(
            ui,
            state,
            left,
            right,
            y,
            title,
            desc,
            on,
            HitAction::ToggleGeneral(key, def),
            i + 1 < rows.len(),
        );
    }

    y += ui.dp(14.0);
    let ls_card = rect_f(left, y, right, y + ui.dp(58.0));
    ui.draw_card(ls_card, 10.0);
    ui.draw_text(
        "长截图拼接重叠精度",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(200.0), y + ui.dp(58.0)),
        13.0,
        1,
        Align::Left,
        ui.palette.text,
        false,
    );
    let overlap_sel = (state.general["LongShotOverlap"].as_u64().unwrap_or(1) as usize)
        .min(LONGSHOT_OVERLAPS.len() - 1);
    let ls_seg = rect_f(
        (right - ui.dp(240.0)).max(left + ui.dp(190.0)),
        y + ui.dp(12.0),
        right - ui.dp(16.0),
        y + ui.dp(46.0),
    );
    draw_segmented(ui, state, ls_seg, LONGSHOT_OVERLAPS, overlap_sel, |idx| {
        HitAction::SetLongShotOverlap(idx as u64)
    });

    y += ui.dp(68.0);
    let fx_card = rect_f(left, y, right, y + ui.dp(56.0));
    ui.draw_card(fx_card, 10.0);
    ui.draw_text(
        "鼠标动效预设（14 点击 + 5 滚轮）",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(240.0), y + ui.dp(56.0)),
        12.5,
        1,
        Align::Left,
        ui.palette.text,
        false,
    );
    let cs = (state.general["RecordClickStyle"].as_u64().unwrap_or(0) as usize) % CLICK_STYLES.len();
    let ss = (state.general["RecordScrollStyle"].as_u64().unwrap_or(0) as usize) % SCROLL_STYLES.len();
    let b_scroll = rect_f(right - ui.dp(124.0), y + ui.dp(11.0), right - ui.dp(14.0), y + ui.dp(45.0));
    let b_click = rect_f(b_scroll.left - ui.dp(124.0), y + ui.dp(11.0), b_scroll.left - ui.dp(8.0), y + ui.dp(45.0));
    ui.draw_button(
        b_click,
        &format!("{} ▸", CLICK_STYLES[cs]),
        ButtonTone::Secondary,
        state.is_hovered(b_click),
        false,
    );
    state.hits.push(HitTarget {
        rect: b_click,
        action: HitAction::CycleClickStyle,
        disabled: false,
    });
    ui.draw_button(
        b_scroll,
        &format!("{} ▸", SCROLL_STYLES[ss]),
        ButtonTone::Secondary,
        state.is_hovered(b_scroll),
        false,
    );
    state.hits.push(HitTarget {
        rect: b_scroll,
        action: HitAction::CycleScrollStyle,
        disabled: false,
    });
}

unsafe fn render_privacy_translation_tab(ui: &UiCanvas<'_>, state: &mut State, left: f32, right: f32, mut y: f32) {
    let p = ui.palette;
    let scan_auto = state.rec_bool("ScanAutomatically", false);
    ui.draw_card(rect_f(left, y, right, y + ui.dp(48.0)), 10.0);
    y = draw_toggle_row(
        ui,
        state,
        left,
        right,
        y,
        "输出前自动检查敏感信息",
        "复制、保存或贴图前自动扫描手机号、密钥、邮箱、人脸与二维码",
        scan_auto,
        HitAction::ToggleRecBool("ScanAutomatically", false),
        false,
    );

    y += ui.dp(16.0);
    let card_h = ui.dp(132.0);
    ui.draw_card(rect_f(left, y, right, y + card_h), 10.0);
    ui.draw_text(
        "高级配置面板",
        rect_f(left + ui.dp(16.0), y + ui.dp(14.0), right - ui.dp(16.0), y + ui.dp(36.0)),
        14.0,
        1,
        Align::Left,
        p.text,
        false,
    );
    ui.draw_text(
        "配置自定义隐私正则、内网域名白名单、AI 隐私补查接口，或设置截图翻译服务提供商与 API Key。",
        rect_f(left + ui.dp(16.0), y + ui.dp(38.0), right - ui.dp(16.0), y + ui.dp(70.0)),
        11.8,
        0,
        Align::Left,
        p.muted,
        true,
    );

    let b1 = rect_f(left + ui.dp(16.0), y + ui.dp(82.0), left + ui.dp(224.0), y + ui.dp(116.0));
    ui.draw_button(b1, "隐私规则与 AI 补查…", ButtonTone::Primary, state.is_hovered(b1), false);
    state.hits.push(HitTarget {
        rect: b1,
        action: HitAction::OpenPrivacyRules,
        disabled: false,
    });

    let b2 = rect_f(left + ui.dp(236.0), y + ui.dp(82.0), left + ui.dp(410.0), y + ui.dp(116.0));
    ui.draw_button(b2, "截图翻译设置…", ButtonTone::Secondary, state.is_hovered(b2), false);
    state.hits.push(HitTarget {
        rect: b2,
        action: HitAction::OpenTranslation,
        disabled: false,
    });

    y += ui.dp(142.0);
    let tr_card = rect_f(left, y, right, y + ui.dp(58.0));
    ui.draw_card(tr_card, 10.0);
    ui.draw_text(
        "截图秒译浮卡风格（5 套）",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(240.0), y + ui.dp(58.0)),
        13.0,
        1,
        Align::Left,
        p.text,
        false,
    );
    let tr_idx = (state.general["QuickTranslateStyle"].as_u64().unwrap_or(0) as usize)
        % TRANSLATE_STYLES.len();
    let tr_btn = rect_f(
        right - ui.dp(156.0),
        y + ui.dp(12.0),
        right - ui.dp(16.0),
        y + ui.dp(46.0),
    );
    ui.draw_button(
        tr_btn,
        &format!("{} ▸", TRANSLATE_STYLES[tr_idx]),
        ButtonTone::Secondary,
        state.is_hovered(tr_btn),
        false,
    );
    state.hits.push(HitTarget {
        rect: tr_btn,
        action: HitAction::CycleTranslateStyle,
        disabled: false,
    });
}

unsafe fn render_shortcuts_tab(ui: &UiCanvas<'_>, state: &mut State, left: f32, right: f32, mut y: f32) {
    let p = ui.palette;
    let items: &[(&str, &str, &str, HitAction)] = &[
        ("全局与编辑快捷键", "自定义截图、长截图、录屏、OCR 与标注工具快捷键", "编辑快捷键…", HitAction::OpenShortcuts),
        ("框选工具栏排序", "定制截图后浮动胶囊工具栏的常用按钮与顺序", "自定义工具栏…", HitAction::OpenToolbar),
        ("常用截图预设", "管理固定区域与常用窗口尺寸预设，一键复截", "管理预设…", HitAction::OpenPresets),
        ("桌面贴图分组", "按工作区或项目分组管理贴图，支持批量显隐", "管理贴图分组…", HitAction::OpenPinGroups),
    ];
    let row_h = ui.dp(62.0);
    ui.draw_card(rect_f(left, y, right, y + row_h * items.len() as f32), 10.0);
    for (i, (title, desc, btn_label, action)) in items.iter().enumerate() {
        ui.draw_text(
            title,
            rect_f(left + ui.dp(16.0), y + ui.dp(10.0), right - ui.dp(156.0), y + ui.dp(32.0)),
            13.5,
            1,
            Align::Left,
            p.text,
            false,
        );
        ui.draw_text(
            desc,
            rect_f(left + ui.dp(16.0), y + ui.dp(33.0), right - ui.dp(156.0), y + ui.dp(52.0)),
            11.5,
            0,
            Align::Left,
            p.muted,
            false,
        );
        let br = rect_f(
            right - ui.dp(142.0),
            y + ui.dp(14.0),
            right - ui.dp(16.0),
            y + ui.dp(48.0),
        );
        ui.draw_button(br, btn_label, ButtonTone::Secondary, state.is_hovered(br), false);
        state.hits.push(HitTarget {
            rect: br,
            action: action.clone(),
            disabled: false,
        });
        if i + 1 < items.len() {
            ui.draw_line(
                D2D_POINT_2F { x: left + ui.dp(16.0), y: y + row_h },
                D2D_POINT_2F { x: right - ui.dp(16.0), y: y + row_h },
                p.divider,
                1.0,
            );
        }
        y += row_h;
    }

    y += ui.dp(14.0);
    let theme_h = ui.dp(56.0) * 2.0;
    ui.draw_card(rect_f(left, y, right, y + theme_h), 10.0);
    let gal_idx = (state.general["GalleryTheme"].as_u64().unwrap_or(0) as usize)
        % GALLERY_THEMES.len();
    ui.draw_text(
        "侧边画廊悬挂材质（7 套）",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(250.0), y + ui.dp(56.0)),
        13.0,
        1,
        Align::Left,
        p.text,
        false,
    );
    let gal_btn = rect_f(
        right - ui.dp(156.0),
        y + ui.dp(11.0),
        right - ui.dp(16.0),
        y + ui.dp(45.0),
    );
    ui.draw_button(
        gal_btn,
        &format!("{} ▸", GALLERY_THEMES[gal_idx]),
        ButtonTone::Secondary,
        state.is_hovered(gal_btn),
        false,
    );
    state.hits.push(HitTarget {
        rect: gal_btn,
        action: HitAction::CycleGalleryTheme,
        disabled: false,
    });

    y += ui.dp(56.0);
    ui.draw_line(
        D2D_POINT_2F { x: left + ui.dp(16.0), y },
        D2D_POINT_2F { x: right - ui.dp(16.0), y },
        p.divider,
        1.0,
    );
    let pin_idx =
        (state.general["PinFrameStyle"].as_u64().unwrap_or(0) as usize) % PIN_FRAMES.len();
    ui.draw_text(
        "桌面贴图画框质感（6 套）",
        rect_f(left + ui.dp(16.0), y, left + ui.dp(250.0), y + ui.dp(56.0)),
        13.0,
        1,
        Align::Left,
        p.text,
        false,
    );
    let pin_btn = rect_f(
        right - ui.dp(156.0),
        y + ui.dp(11.0),
        right - ui.dp(16.0),
        y + ui.dp(45.0),
    );
    ui.draw_button(
        pin_btn,
        &format!("{} ▸", PIN_FRAMES[pin_idx]),
        ButtonTone::Secondary,
        state.is_hovered(pin_btn),
        false,
    );
    state.hits.push(HitTarget {
        rect: pin_btn,
        action: HitAction::CyclePinFrame,
        disabled: false,
    });
}

unsafe fn execute(hwnd: HWND, state: &mut State, action: HitAction) {
    let result: Result<(), String> = match action {
        HitAction::SelectTab(idx) => {
            state.tab = idx;
            Ok(())
        }
        HitAction::ToggleGeneral(key, def) => {
            let next = !state.general_bool(key, def);
            floating::update_settings(|m| {
                m.insert(key.to_owned(), Value::from(next));
            })
        }
        HitAction::SetFormat(fmt) => floating::update_settings(|m| {
            m.insert("SaveFormat".to_owned(), Value::from(fmt));
        }),
        HitAction::CycleBorderStyle => {
            let next = (state.general["SelectionBorderStyle"].as_u64().unwrap_or(0) + 1)
                % (BORDER_STYLES.len() as u64);
            floating::update_settings(|m| {
                m.insert("SelectionBorderStyle".to_owned(), Value::from(next));
            })
        }
        HitAction::CycleGalleryTheme => {
            let next = (state.general["GalleryTheme"].as_u64().unwrap_or(0) + 1)
                % (GALLERY_THEMES.len() as u64);
            floating::update_settings(|m| {
                m.insert("GalleryTheme".to_owned(), Value::from(next));
            })
        }
        HitAction::CyclePinFrame => {
            let next = (state.general["PinFrameStyle"].as_u64().unwrap_or(0) + 1)
                % (PIN_FRAMES.len() as u64);
            floating::update_settings(|m| {
                m.insert("PinFrameStyle".to_owned(), Value::from(next));
            })
        }
        HitAction::CycleTranslateStyle => {
            let next = (state.general["QuickTranslateStyle"].as_u64().unwrap_or(0) + 1)
                % (TRANSLATE_STYLES.len() as u64);
            floating::update_settings(|m| {
                m.insert("QuickTranslateStyle".to_owned(), Value::from(next));
            })
        }
        HitAction::SetLongShotOverlap(mode) => floating::update_settings(|m| {
            m.insert("LongShotOverlap".to_owned(), Value::from(mode));
        }),
        HitAction::CycleClickStyle => {
            let next = (state.general["RecordClickStyle"].as_u64().unwrap_or(0) + 1)
                % (CLICK_STYLES.len() as u64);
            floating::update_settings(|m| {
                m.insert("RecordClickStyle".to_owned(), Value::from(next));
            })
        }
        HitAction::CycleScrollStyle => {
            let next = (state.general["RecordScrollStyle"].as_u64().unwrap_or(0) + 1)
                % (SCROLL_STYLES.len() as u64);
            floating::update_settings(|m| {
                m.insert("RecordScrollStyle".to_owned(), Value::from(next));
            })
        }
        HitAction::ToggleRecord60Fps => {
            let next = if state.general["RecordFrameRate"].as_u64() == Some(60) {
                30
            } else {
                60
            };
            floating::update_settings(|m| {
                m.insert("RecordFrameRate".to_owned(), Value::from(next));
            })
        }
        HitAction::ToggleRecBool(key, def) => update_recognition(|cfg| {
            let next = !cfg[key].as_bool().unwrap_or(def);
            cfg[key] = Value::from(next);
        }),
        HitAction::SetOcrEngine(mode) => update_recognition(|cfg| {
            cfg["OcrEngine"] = Value::from(mode);
        }),
        HitAction::SetOcrLang(lang) => update_recognition(|cfg| {
            cfg["OcrLanguages"] = Value::from(lang);
        }),
        HitAction::SetOcrTier(tier) => {
            let r = update_recognition(|cfg| {
                cfg["OcrModelTier"] = Value::from(tier);
            });
            rapid::reset_worker();
            r
        }
        HitAction::InstallOcrComponent => ocr_installer::install_component_async(hwnd),
        HitAction::InstallOcrServer => ocr_installer::install_server_models_async(hwnd),
        HitAction::OpenShortcuts => {
            shortcut_window::show(state.owner);
            Ok(())
        }
        HitAction::OpenToolbar => overlay::selection_commands::configure_toolbar(state.owner),
        HitAction::OpenPresets => presets::show(state.owner, None),
        HitAction::OpenPinGroups => pin::groups(state.owner),
        HitAction::OpenPrivacyRules => privacy_options::open(state.owner),
        HitAction::OpenTranslation => translation_options::show(state.owner),
    };
    state.reload();
    if let Err(err) = result {
        report(hwnd, &err);
    }
    InvalidateRect(hwnd, ptr::null(), 0);
}

fn update_recognition(edit: impl FnOnce(&mut Value)) -> Result<(), String> {
    let mut cfg = ocr::preferences()?;
    if !cfg.is_object() {
        cfg = json!({});
    }
    edit(&mut cfg);
    let path = settings::directory()
        .map_err(|e| e.to_string())?
        .join("recognition.json");
    settings::write_json(&path, &cfg).map_err(|e| e.to_string())
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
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
    let state_rc = Rc::from_raw(raw);
    match msg {
        WM_SIZE => {
            if crate::webview_host::has_host(hwnd) {
                crate::webview_host::resize(hwnd);
                return 0;
            }
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            if crate::webview_host::has_host(hwnd) {
                let mut ps: PAINTSTRUCT = mem::zeroed();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
                return 0;
            }
            let mut ps: PAINTSTRUCT = mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut client: RECT = mem::zeroed();
            GetClientRect(hwnd, &mut client);
            if !dc.is_null() && client.right > 0 && client.bottom > 0 {
                let mem_dc = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, client.right, client.bottom);
                if !mem_dc.is_null() && !bmp.is_null() {
                    let old = SelectObject(mem_dc, bmp);
                    if let Ok(mut s) = state_rc.try_borrow_mut() {
                        render_frame(hwnd, &mut s, mem_dc, client);
                    }
                    BitBlt(dc, 0, 0, client.right, client.bottom, mem_dc, 0, 0, SRCCOPY);
                    SelectObject(mem_dc, old);
                    DeleteObject(bmp);
                    DeleteDC(mem_dc);
                } else {
                    if !bmp.is_null() {
                        DeleteObject(bmp);
                    }
                    if !mem_dc.is_null() {
                        DeleteDC(mem_dc);
                    }
                    if let Ok(mut s) = state_rc.try_borrow_mut() {
                        render_frame(hwnd, &mut s, dc, client);
                    }
                }
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_MOUSEMOVE => {
            let x = (l as i16) as f32;
            let y = ((l >> 16) as i16) as f32;
            if let Ok(mut s) = state_rc.try_borrow_mut() {
                s.hover_x = x;
                s.hover_y = y;
            }
            InvalidateRect(hwnd, ptr::null(), 0);
            return 0;
        }
        WM_LBUTTONUP => {
            let x = (l as i16) as f32;
            let y = ((l >> 16) as i16) as f32;
            let hit = state_rc.try_borrow().ok().and_then(|s| {
                s.hits
                    .iter()
                    .rev()
                    .find(|t| {
                        !t.disabled
                            && x >= t.rect.left
                            && x <= t.rect.right
                            && y >= t.rect.top
                            && y <= t.rect.bottom
                    })
                    .map(|t| t.action.clone())
            });
            if let Some(action) = hit {
                if let Ok(mut s) = state_rc.try_borrow_mut() {
                    execute(hwnd, &mut s, action);
                }
            }
            return 0;
        }
        WM_TIMER if w == PROGRESS_TIMER => {
            if ocr_installer::current_progress().active {
                if crate::webview_host::has_host(hwnd) {
                    push_web_state(hwnd);
                } else {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            return 0;
        }
        WM_KEYDOWN if w == VK_ESCAPE as usize => {
            DestroyWindow(hwnd);
            return 0;
        }
        WM_DESTROY => {
            KillTimer(hwnd, PROGRESS_TIMER);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}
