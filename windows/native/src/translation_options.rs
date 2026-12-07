use super::{report, wide};
use std::{mem, ptr};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

const NAMES: &[&str] = &[
    "Google", "Baidu", "DeepL", "Azure", "Tencent", "Youdao", "Local", "DeepSeek", "Qwen", "Custom",
];
const PROVIDER: i32 = 201;
const ENDPOINT: i32 = 202;
const MODEL: i32 = 203;
const TARGET: i32 = 204;
const APP_ID: i32 = 205;
const REGION: i32 = 206;
const KEY: i32 = 207;
const STORE: i32 = 208;
const CLOSE: i32 = 209;

pub(super) unsafe fn show(owner: HWND) -> Result<(), String> {
    let class = wide("TapSnap.Native.TranslationSettings");
    let current = FindWindowW(class.as_ptr(), ptr::null());
    if !current.is_null() {
        SetForegroundWindow(current);
        return Ok(());
    }
    let settings = crate::translation::read_options()?;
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
        wide("TapSnap · 翻译设置").as_ptr(),
        WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        578,
        367,
        owner,
        ptr::null_mut(),
        module,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let control = |class: &str, label: &str, id: i32, x, y, w, h, style: u32| {
        let c = CreateWindowExW(
            0,
            wide(class).as_ptr(),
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
    control("STATIC", "翻译服务", 0, 14, 18, 104, 22, 0);
    let pick = control(
        "COMBOBOX",
        "",
        PROVIDER,
        123,
        13,
        410,
        210,
        CBS_DROPDOWNLIST as u32 | WS_VSCROLL | WS_TABSTOP,
    );
    for p in NAMES {
        SendMessageW(pick, CB_ADDSTRING, 0, wide(p).as_ptr() as isize);
    }
    let selected = NAMES
        .iter()
        .position(|n| *n == settings.provider)
        .unwrap_or(0);
    SendMessageW(pick, CB_SETCURSEL, selected, 0);
    let values = [
        (ENDPOINT, "服务地址", settings.endpoint),
        (MODEL, "模型 ID", settings.model),
        (TARGET, "目标语言", settings.target),
        (APP_ID, "应用 / 账户 ID", settings.app_id),
        (REGION, "区域", settings.region),
        (KEY, "新密钥（选填）", String::new()),
    ];
    for (i, (id, label, value)) in values.into_iter().enumerate() {
        let y = 48 + i as i32 * 36;
        control("STATIC", label, 0, 14, y + 4, 106, 22, 0);
        control(
            "EDIT",
            &value,
            id,
            123,
            y,
            410,
            25,
            WS_BORDER
                | WS_TABSTOP
                | ES_AUTOHSCROLL as u32
                | if id == KEY { ES_PASSWORD as u32 } else { 0 },
        );
    }
    control("BUTTON", "保存", STORE, 350, 270, 86, 30, WS_TABSTOP);
    control("BUTTON", "关闭", CLOSE, 447, 270, 86, 30, WS_TABSTOP);
    enable_fields(window, NAMES[selected]);
    crate::ui_theme::modernize_dialog(window);
    ShowWindow(window, SW_SHOW);
    SetForegroundWindow(window);
    Ok(())
}

unsafe fn enable_fields(window: HWND, provider: &str) {
    let model = matches!(provider, "DeepSeek" | "Qwen" | "Local" | "Custom");
    for (id, on) in [
        (MODEL, model),
        (
            ENDPOINT,
            model || matches!(provider, "Azure" | "Google" | "DeepL"),
        ),
        (APP_ID, matches!(provider, "Baidu" | "Tencent" | "Youdao")),
        (REGION, matches!(provider, "Azure" | "Tencent")),
    ] {
        EnableWindow(GetDlgItem(window, id), i32::from(on));
    }
}

unsafe fn get(window: HWND, id: i32) -> String {
    let control = GetDlgItem(window, id);
    let mut text = vec![0u16; (GetWindowTextLengthW(control) as usize).min(16_384) + 1];
    let len = GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32);
    String::from_utf16_lossy(&text[..len.max(0) as usize])
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg != WM_COMMAND {
        return DefWindowProcW(window, msg, w, l);
    }
    let id = (w & 0xffff) as i32;
    if id == CLOSE {
        DestroyWindow(window);
    }
    if id == PROVIDER && w >> 16 == CBN_SELCHANGE as usize {
        let selected = SendDlgItemMessageW(window, PROVIDER, CB_GETCURSEL, 0, 0);
        let Some(provider) = NAMES.get(selected as usize) else {
            return 0;
        };
        SetDlgItemTextW(window, KEY, wide("").as_ptr());
        match crate::translation::read_provider_options(provider) {
            Ok(profile) => {
                for (id, text) in [
                    (ENDPOINT, profile.endpoint),
                    (MODEL, profile.model),
                    (APP_ID, profile.app_id),
                    (REGION, profile.region),
                ] {
                    SetDlgItemTextW(window, id, wide(&text).as_ptr());
                }
                enable_fields(window, provider);
                EnableWindow(GetDlgItem(window, STORE), 1);
            }
            Err(e) => {
                EnableWindow(GetDlgItem(window, STORE), 0);
                report(window, &e);
            }
        }
    }
    if id == STORE {
        let selected = SendDlgItemMessageW(window, PROVIDER, CB_GETCURSEL, 0, 0);
        let Some(provider) = NAMES.get(selected as usize) else {
            return 0;
        };
        let data = crate::translation::TranslationOptions {
            provider: (*provider).into(),
            endpoint: get(window, ENDPOINT),
            model: get(window, MODEL),
            target: get(window, TARGET),
            app_id: get(window, APP_ID),
            region: get(window, REGION),
        };
        let key = get(window, KEY);
        if let Err(error) =
            crate::translation::save_options(&data, (!key.is_empty()).then_some(&key))
        {
            report(window, &error);
        } else {
            SetDlgItemTextW(window, KEY, wide("").as_ptr());
            DestroyWindow(window);
        }
    }
    0
}
