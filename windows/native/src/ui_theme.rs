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
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
        },
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                EnumChildWindows, GetClassNameW, GetWindowLongPtrW, SendMessageW,
                SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_SETFONT, WS_BORDER,
                WS_EX_CLIENTEDGE,
            },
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
/// `Microsoft YaHei UI` typography, ComCtl32 Explorer/DarkMode themes, flat borders, and
/// Windows 11 rounded corners + dark titlebar.
pub unsafe fn modernize_dialog(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    style_window(hwnd, CornerStyle::Round, Backdrop::None);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let font = ui_font(dpi, 13, false);
    if !font.is_null() {
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }

    type SetWindowThemeFn = unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32;
    let set_theme: Option<SetWindowThemeFn> = {
        let ux = LoadLibraryW(w!("uxtheme.dll"));
        if !ux.is_null() {
            GetProcAddress(ux, b"SetWindowTheme\0".as_ptr()).map(|f| std::mem::transmute(f))
        } else {
            None
        }
    };

    struct Ctx {
        font: HFONT,
        dark: bool,
        margin: usize,
        set_theme: Option<SetWindowThemeFn>,
    }
    let pad = dip_to_px(10, dpi).clamp(4, 24) as usize;
    let mut ctx = Ctx {
        font,
        dark: is_dark_mode(),
        margin: (pad << 16) | pad,
        set_theme,
    };

    unsafe extern "system" fn apply_child(child: HWND, param: LPARAM) -> BOOL {
        let ctx = &*(param as *const Ctx);
        if !ctx.font.is_null() {
            SendMessageW(child, WM_SETFONT, ctx.font as usize, 1);
        }
        let mut cls = [0u16; 48];
        let len = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        let class_name = String::from_utf16_lossy(&cls[..len]);
        let is_edit = class_name.eq_ignore_ascii_case("Edit")
            || class_name.eq_ignore_ascii_case("RICHEDIT50W");
        let is_combo = class_name.eq_ignore_ascii_case("ComboBox");
        let is_list = class_name.eq_ignore_ascii_case("ListBox");

        // Strip legacy 1995 3D sunken client-edge bevels and replace with crisp flat borders.
        let ex = GetWindowLongPtrW(child, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_CLIENTEDGE) != 0 {
            SetWindowLongPtrW(child, GWL_EXSTYLE, (ex & !WS_EX_CLIENTEDGE) as isize);
            if is_edit || is_list {
                let st = GetWindowLongPtrW(child, GWL_STYLE) as u32;
                SetWindowLongPtrW(child, GWL_STYLE, (st | WS_BORDER) as isize);
            }
            SetWindowPos(
                child,
                ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        if is_edit {
            // EM_SETMARGINS (0x00D3), EC_LEFTMARGIN | EC_RIGHTMARGIN = 3
            SendMessageW(child, 0x00D3, 3, ctx.margin as isize);
        }
        if let Some(f) = ctx.set_theme {
            if is_combo {
                let theme = if ctx.dark {
                    w!("DarkMode_CFD")
                } else {
                    w!("CFD")
                };
                let _ = f(child, theme, ptr::null());
            } else if is_edit || is_list || class_name.eq_ignore_ascii_case("Button") {
                let theme = if ctx.dark {
                    w!("DarkMode_Explorer")
                } else {
                    w!("Explorer")
                };
                let _ = f(child, theme, ptr::null());
            }
        }
        1
    }
    EnumChildWindows(hwnd, Some(apply_child), (&mut ctx as *mut Ctx) as isize);
}
