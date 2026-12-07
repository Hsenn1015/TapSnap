use std::{
    cell::RefCell,
    collections::HashMap,
    mem::size_of,
    ptr,
};
use windows_sys::{
    w,
    Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        Graphics::{
            Dwm::{
                DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_SYSTEMBACKDROP_TYPE,
                DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
            },
            Gdi::{
                CreateFontW, CLEARTYPE_QUALITY, DEFAULT_CHARSET, FW_NORMAL, FW_SEMIBOLD, HFONT,
            },
        },
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{EnumChildWindows, SendMessageW, WM_SETFONT},
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum CornerStyle {
    Default,
    Round,
    RoundSmall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Backdrop {
    None,
    Mica,
    Acrylic,
}

/// Returns `true` when Windows Apps theme is set to Dark Mode.
pub fn is_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    status == 0 && value == 0
}

pub fn dip_to_px(dip: i32, dpi: u32) -> i32 {
    ((i64::from(dip) * i64::from(dpi.max(96)) + 48) / 96) as i32
}

/// Applies modern Windows 11 DWM visual attributes (rounded corners, system dark titlebar,
/// subtle hairline border, and optional Mica/Acrylic backdrop). Gracefully ignored on Windows 10.
pub unsafe fn style_window(hwnd: HWND, corners: CornerStyle, backdrop: Backdrop) {
    if hwnd.is_null() {
        return;
    }
    let dark: BOOL = if is_dark_mode() { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
        (&dark as *const BOOL).cast(),
        size_of::<BOOL>() as u32,
    );

    let pref: u32 = match corners {
        CornerStyle::Default => 0,    // DWMWCP_DEFAULT
        CornerStyle::Round => 2,      // DWMWCP_ROUND
        CornerStyle::RoundSmall => 3, // DWMWCP_ROUNDSMALL
    };
    if pref != 0 {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&pref as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    }

    let backdrop_val: u32 = match backdrop {
        Backdrop::None => 0,
        Backdrop::Mica => 2,    // DWMSBT_MAINWINDOW
        Backdrop::Acrylic => 3, // DWMSBT_TRANSIENTWINDOW
    };
    if backdrop_val != 0 {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            (&backdrop_val as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    }
}

/// Applies a crisp translucent hairline border color on Windows 11 floating/pin windows.
pub unsafe fn set_border_color(hwnd: HWND, colorref: u32) {
    if hwnd.is_null() {
        return;
    }
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR as u32,
        (&colorref as *const u32).cast(),
        size_of::<u32>() as u32,
    );
}

/// Returns a cached ClearType `Microsoft YaHei UI` font scaled for `(dpi, size_dip, bold)`.
/// Avoids creating/leaking GDI font handles across windows and replaces Win95 `DEFAULT_GUI_FONT`.
pub unsafe fn ui_font(dpi: u32, size_dip: i32, bold: bool) -> HFONT {
    thread_local! {
        static FONTS: RefCell<HashMap<(u32, i32, bool), isize>> = RefCell::new(HashMap::new());
    }
    let key = (dpi.max(96), size_dip, bold);
    FONTS.with(|cache| {
        let mut map = cache.borrow_mut();
        if let Some(&handle) = map.get(&key) {
            return handle as HFONT;
        }
        let height = -dip_to_px(size_dip, key.0).max(10);
        let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL } as i32;
        let font = CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Microsoft YaHei UI"),
        );
        if !font.is_null() {
            map.insert(key, font as isize);
        }
        font
    })
}

/// Upgrades a native Win32 dialog/window and all of its child controls to modern DPI-scaled
/// `Microsoft YaHei UI` typography and Windows 11 rounded corners + dark titlebar.
pub unsafe fn modernize_dialog(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    style_window(hwnd, CornerStyle::Round, Backdrop::None);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let font = ui_font(dpi, 13, false);
    if font.is_null() {
        return;
    }
    SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    unsafe extern "system" fn apply_child(child: HWND, param: LPARAM) -> BOOL {
        SendMessageW(child, WM_SETFONT, param as usize, 1);
        1
    }
    EnumChildWindows(hwnd, Some(apply_child), font as isize);
}
