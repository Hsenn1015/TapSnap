use serde_json::{json, Value};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

pub(super) const FIRST: usize = 200;
pub(super) const LAST: usize = 216;
const LANGUAGES: &[&str] = &["", "zh-Hans", "zh-Hant", "en-US"];

pub(super) unsafe fn append(menu: HMENU) {
    let submenu = CreatePopupMenu();
    if submenu.is_null() {
        return;
    }
    let cfg = crate::ocr::preferences().unwrap_or_default();
    let item = |id: usize, title: &str, selected: bool| {
        AppendMenuW(
            submenu,
            if selected { MF_CHECKED } else { MF_STRING },
            id,
            super::wide(title).as_ptr(),
        );
    };
    let installed = crate::rapid::is_installed();
    let has_server = crate::rapid::has_server_models();
    let server_active = cfg["OcrModelTier"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("server"));

    for (i, title) in [
        "自动选择引擎",
        if installed {
            "高精度 OCR（PP-OCRv5 · 已就绪）"
        } else {
            "高精度 OCR（未安装）"
        },
        "Windows 系统 OCR",
        "Tesseract",
    ]
    .iter()
    .enumerate()
    {
        item(
            FIRST + i,
            title,
            cfg["OcrEngine"].as_u64().unwrap_or(0) == i as u64,
        );
    }
    AppendMenuW(submenu, MF_SEPARATOR, 0, std::ptr::null());
    item(
        FIRST + 11,
        "标准精度模型（PP-OCRv5 Mobile · 快速）",
        !server_active || !has_server,
    );
    item(
        FIRST + 12,
        if has_server {
            "极致精度模型（PP-OCRv5 Server · 已就绪）"
        } else {
            "极致精度模型（PP-OCRv5 Server · 需下载）"
        },
        server_active && has_server,
    );
    AppendMenuW(
        submenu,
        MF_STRING,
        FIRST + 13,
        super::wide(if installed {
            "重新安装 / 更新高精度 OCR 组件…"
        } else {
            "一键安装高精度 OCR 组件…"
        })
        .as_ptr(),
    );
    if installed && !has_server {
        AppendMenuW(
            submenu,
            MF_STRING,
            FIRST + 14,
            super::wide("下载极致高精度模型（PP-OCRv5 Server）…").as_ptr(),
        );
    }
    AppendMenuW(submenu, MF_SEPARATOR, 0, std::ptr::null());
    for (i, title) in ["系统识别语言", "简体中文", "繁體中文", "英语"]
        .iter()
        .enumerate()
    {
        item(
            FIRST + 4 + i,
            title,
            cfg["OcrLanguages"].as_str().unwrap_or("") == LANGUAGES[i],
        );
    }
    AppendMenuW(submenu, MF_SEPARATOR, 0, std::ptr::null());
    for (i, (key, title, default)) in [
        ("OcrAutoCopy", "识别后自动复制", true),
        ("OcrCollapseNewlines", "自动复制时合并换行", false),
        ("ScanAutomatically", "输出前检查隐私", false),
    ]
    .iter()
    .enumerate()
    {
        item(
            FIRST + 8 + i,
            title,
            cfg[*key].as_bool().unwrap_or(*default),
        );
    }
    super::privacy_options::append(submenu, &cfg);
    AppendMenuW(
        menu,
        MF_POPUP,
        submenu as usize,
        super::wide("识别与隐私设置").as_ptr(),
    );
}

pub(super) fn apply(owner: HWND, id: usize) -> Result<(), String> {
    let mut cfg = crate::ocr::preferences()?;
    if cfg.is_null() {
        cfg = json!({});
    }
    if !cfg.is_object() {
        return Err("识别设置文件格式错误。".into());
    }
    match id - FIRST {
        mode @ 0..=3 => {
            cfg["OcrEngine"] = Value::from(mode);
            if mode == 1 && !crate::rapid::is_installed() {
                crate::ocr_installer::install_component_async(owner)?;
            }
        }
        lang @ 4..=7 => cfg["OcrLanguages"] = LANGUAGES[lang - 4].into(),
        n @ 8..=10 => {
            let (key, default) = [
                ("OcrAutoCopy", true),
                ("OcrCollapseNewlines", false),
                ("ScanAutomatically", false),
            ][n - 8];
            cfg[key] = (!cfg[key].as_bool().unwrap_or(default)).into();
        }
        11 => {
            cfg["OcrModelTier"] = Value::from("mobile");
            crate::rapid::reset_worker();
        }
        12 => {
            if crate::rapid::has_server_models() {
                cfg["OcrModelTier"] = Value::from("server");
                crate::rapid::reset_worker();
            } else {
                crate::ocr_installer::install_server_models_async(owner)?;
                return Ok(());
            }
        }
        13 => {
            crate::ocr_installer::install_component_async(owner)?;
            return Ok(());
        }
        14 => {
            crate::ocr_installer::install_server_models_async(owner)?;
            return Ok(());
        }
        _ => return Err("未知识别选项。".into()),
    }
    let path = crate::settings::directory()
        .map_err(|e| e.to_string())?
        .join("recognition.json");
    crate::settings::write_json(&path, &cfg).map_err(|e| e.to_string())
}
