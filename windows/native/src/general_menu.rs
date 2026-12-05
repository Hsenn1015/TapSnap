use super::{floating, wide};
use serde_json::Value;
use std::{mem, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use windows_sys::{
    w,
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND},
        System::Registry::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub(super) const FIRST: usize = 600;
pub(super) const LAST: usize = FIRST + 19;
const FORMATS: &[&str] = &["png", "jpg", "webp", "avif", "heic", "tiff", "bmp", "gif"];
const OPTIONS: &[(&str, &str, bool)] = &[
    ("CopyAfterConfirm", "确认截图时复制", true),
    ("SaveAfterConfirm", "确认截图时保存到文件", false),
    ("AllowSelfCapture", "允许捕捉 TapSnap 窗口", false),
    ("IncludePinsInScreenshots", "截图时包含贴图", false),
    ("RecordCursor", "录制鼠标指针", true),
    ("RecordSystemAudio", "录制系统声音", false),
    ("RecordMicrophone", "录制麦克风", false),
    ("RecordCamera", "录制摄像头画中画", false),
];
const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const STARTUP: *const u16 = w!("TapSnap Rust Preview");

unsafe fn launch_at_login() -> bool {
    let mut bytes = 0;
    RegGetValueW(
        HKEY_CURRENT_USER,
        RUN,
        STARTUP,
        RRF_RT_REG_SZ,
        ptr::null_mut(),
        ptr::null_mut(),
        &mut bytes,
    ) == ERROR_SUCCESS
}

unsafe fn set_startup(enable: bool) -> Result<(), String> {
    let status = if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let value = wide(&format!("\"{}\"", exe.display()));
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            STARTUP,
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    } else {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, STARTUP)
    };
    if status != ERROR_SUCCESS && (enable || status != ERROR_FILE_NOT_FOUND) {
        return Err(std::io::Error::from_raw_os_error(status as i32).to_string());
    }
    Ok(())
}

unsafe fn menu_item(menu: HMENU, id: usize, label: &str, on: bool) {
    AppendMenuW(
        menu,
        if on { MF_CHECKED } else { MF_STRING },
        id,
        wide(label).as_ptr(),
    );
}

pub(super) unsafe fn append(parent: HMENU) {
    let config = floating::config().unwrap_or_default();
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (i, (key, title, default)) in OPTIONS.iter().enumerate() {
        if i == 4 {
            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        }
        menu_item(
            menu,
            FIRST + i,
            title,
            config[*key].as_bool().unwrap_or(*default),
        );
    }
    menu_item(
        menu,
        FIRST + 8,
        "60 FPS 录屏",
        config["RecordFrameRate"].as_u64() == Some(60),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    let format = CreatePopupMenu();
    if !format.is_null() {
        for (i, ext) in FORMATS.iter().enumerate() {
            menu_item(
                format,
                FIRST + 10 + i,
                &ext.to_ascii_uppercase(),
                config["SaveFormat"]
                    .as_str()
                    .unwrap_or("png")
                    .eq_ignore_ascii_case(ext),
            );
        }
        AppendMenuW(
            menu,
            MF_POPUP,
            format as usize,
            wide("默认图片格式").as_ptr(),
        );
    }
    menu_item(menu, FIRST + 18, "选择截图保存目录…", false);
    menu_item(
        menu,
        FIRST + 19,
        "登录 Windows 时启动预览版",
        launch_at_login(),
    );
    AppendMenuW(
        parent,
        MF_POPUP,
        menu as usize,
        wide("截图与录屏设置").as_ptr(),
    );
}

pub(super) unsafe fn apply(owner: HWND, id: usize) -> Result<(), String> {
    let (key, value): (&str, Value) = match id - FIRST {
        i if i < OPTIONS.len() => {
            let (key, _, default) = OPTIONS[i];
            let current = floating::config().map_err(|e| e.to_string())?;
            (key, (!current[key].as_bool().unwrap_or(default)).into())
        }
        8 => {
            let current = floating::config().map_err(|e| e.to_string())?;
            (
                "RecordFrameRate",
                if current["RecordFrameRate"] == 60 {
                    30
                } else {
                    60
                }
                .into(),
            )
        }
        i @ 10..=17 => ("SaveFormat", FORMATS[i - 10].into()),
        18 => {
            let mut display = vec![0u16; 260];
            let info = BROWSEINFOW {
                hwndOwner: owner,
                pszDisplayName: display.as_mut_ptr(),
                lpszTitle: w!("选择 TapSnap 截图保存目录"),
                ulFlags: BIF_RETURNONLYFSDIRS,
                ..mem::zeroed()
            };
            let folder = SHBrowseForFolderW(&info);
            if folder.is_null() {
                return Ok(());
            }
            let mut buf = vec![0u16; 32768];
            let ok = SHGetPathFromIDListEx(folder, buf.as_mut_ptr(), buf.len() as u32, 0);
            windows::Win32::System::Com::CoTaskMemFree(Some(folder.cast()));
            if ok == 0 {
                return Err("无法读取所选目录。".into());
            }
            let end = buf
                .iter()
                .position(|c| *c == 0)
                .ok_or("无法读取所选目录。")?;
            let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..end]));
            (
                "OutputFolder",
                path.to_str().ok_or("目录名称无法写入设置。")?.into(),
            )
        }
        19 => return set_startup(!launch_at_login()),
        _ => return Ok(()),
    };
    floating::update_settings(|settings| {
        settings.insert(key.into(), value);
    })
}
