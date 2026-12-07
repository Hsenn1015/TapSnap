use super::overlay::selection_commands::{operations, Operation};
use super::{report, shortcut_label, wide, COMMANDS};
use std::{cell::Cell, mem, ptr};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const PICK: i32 = 20;
const CURRENT: i32 = 21;
const RECORD: i32 = 22;
const CLEAR: i32 = 23;
const RESTORE: i32 = 24;
thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static LISTENING: Cell<bool> = const { Cell::new(false) };
}

pub(super) unsafe fn show(tray: HWND) {
    let old = WINDOW.with(Cell::get);
    if !old.is_null() {
        SetForegroundWindow(old);
        return;
    }
    let class = wide("TapSnap.Native.Hotkeys");
    let instance = GetModuleHandleW(ptr::null());
    let info = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        ..mem::zeroed()
    };
    if RegisterClassW(&info) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        report(tray, &std::io::Error::last_os_error().to_string());
        return;
    }
    let window = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide("TapSnap · 快捷键设置").as_ptr(),
        WS_SYSMENU | WS_CAPTION | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        420,
        200,
        tray,
        ptr::null_mut(),
        instance,
        ptr::null(),
    );
    if window.is_null() {
        report(tray, "无法创建快捷键设置窗口。");
        return;
    }
    WINDOW.with(|cell| cell.set(window));
    let control = |kind: &str, label: &str, style: u32, id: i32, x, y, w, h| {
        let handle = CreateWindowExW(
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
            instance,
            ptr::null(),
        );
        SendMessageW(
            handle,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as usize,
            1,
        );
        handle
    };
    control("STATIC", "功能", 0, 0, 16, 19, 46, 22);
    let pick = control(
        "COMBOBOX",
        "",
        WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        PICK,
        68,
        14,
        315,
        245,
    );
    for command in COMMANDS {
        SendMessageW(pick, CB_ADDSTRING, 0, wide(command.label).as_ptr() as isize);
    }
    for operation in operations() {
        let label = format!("框选 / 编辑 · {}", operation.title);
        SendMessageW(pick, CB_ADDSTRING, 0, wide(&label).as_ptr() as isize);
    }
    SendMessageW(pick, CB_SETCURSEL, 0, 0);
    control("STATIC", "", 0, CURRENT, 16, 57, 372, 22);
    control("BUTTON", "录制快捷键", WS_TABSTOP, RECORD, 16, 101, 112, 29);
    control("BUTTON", "清除", WS_TABSTOP, CLEAR, 139, 101, 90, 29);
    control("BUTTON", "恢复默认", WS_TABSTOP, RESTORE, 240, 101, 111, 29);
    refresh(window);
    crate::ui_theme::modernize_dialog(window);
    ShowWindow(window, SW_SHOW);
    SetForegroundWindow(window);
    SetFocus(pick);
}

unsafe fn selected(window: HWND) -> Option<usize> {
    let index = SendDlgItemMessageW(window, PICK, CB_GETCURSEL, 0, 0);
    (index >= 0 && (index as usize) < COMMANDS.len() + operations().count())
        .then_some(index as usize)
}

fn local(index: usize) -> Option<Operation> {
    operations().nth(index.checked_sub(COMMANDS.len())?)
}

unsafe fn refresh(window: HWND) {
    LISTENING.with(|cell| cell.set(false));
    if let Some(i) = selected(window) {
        let (mods, key) = if let Some(op) = local(i) {
            op.binding(&super::floating::config().unwrap_or_default())
                .unwrap_or((0, 0))
        } else {
            let c = &COMMANDS[i];
            crate::settings::shortcut(c.key, c.default)
        };
        SetDlgItemTextW(
            window,
            CURRENT,
            wide(&format!("当前快捷键    {}", shortcut_label(mods, key))).as_ptr(),
        );
    }
}

unsafe fn bind(window: HWND, mods: u32, key: u32) {
    let Some(index) = selected(window) else {
        return;
    };
    let config = match super::floating::config() {
        Ok(data) => data,
        Err(e) => {
            report(window, &e.to_string());
            refresh(window);
            return;
        }
    };
    if key != 0
        && (COMMANDS
            .iter()
            .enumerate()
            .any(|(i, c)| i != index && crate::settings::shortcut(c.key, c.default) == (mods, key))
            || operations().enumerate().any(|(i, o)| {
                COMMANDS.len() + i != index && o.binding(&config) == Some((mods, key))
            }))
    {
        refresh(window);
        report(window, "此快捷键已由 TapSnap 的其他功能使用。");
        return;
    }
    if let Some(op) = local(index) {
        if let Err(error) = op.save((mods, key)) {
            report(window, &error);
        }
        refresh(window);
        return;
    }
    let command = &COMMANDS[index];
    let original = crate::settings::shortcut(command.key, command.default);
    let id = (index + 1) as i32;
    if original == (mods, key) {
        refresh(window);
        return;
    }
    let tray = GetWindow(window, GW_OWNER);
    UnregisterHotKey(tray, id);
    let result = if key != 0 && RegisterHotKey(tray, id, mods | MOD_NOREPEAT, key) == 0 {
        Err("Windows 无法注册此快捷键。请选择其他组合。".to_string())
    } else {
        crate::settings::set_shortcut(command.key, mods, key)
    };
    if let Err(error) = result {
        UnregisterHotKey(tray, id);
        if original.1 != 0 {
            RegisterHotKey(tray, id, original.0 | MOD_NOREPEAT, original.1);
        }
        report(window, &error);
    }
    refresh(window);
}

pub(super) unsafe fn modifiers() -> u32 {
    let pressed = |vk| GetKeyState(i32::from(vk)) < 0;
    let mut mods = 0;
    if pressed(VK_CONTROL) {
        mods |= MOD_CONTROL;
    }
    if pressed(VK_SHIFT) {
        mods |= MOD_SHIFT;
    }
    if pressed(VK_MENU) {
        mods |= MOD_ALT;
    }
    if pressed(VK_LWIN) || pressed(VK_RWIN) {
        mods |= MOD_WIN;
    }
    mods
}

pub(super) unsafe fn intercept(msg: &MSG) -> bool {
    let window = WINDOW.with(Cell::get);
    if window.is_null() || (msg.hwnd != window && IsChild(window, msg.hwnd) == 0) {
        return false;
    }
    if LISTENING.with(Cell::get) && (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN) {
        let key = msg.wParam as u16;
        if key == VK_ESCAPE {
            refresh(window);
            return true;
        }
        if [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].contains(&key) {
            return true;
        }
        let mods = modifiers();
        let is_local = selected(window).and_then(local).is_some();
        if is_local && mods == 0 && [VK_BACK, VK_DELETE].contains(&key) {
            bind(window, 0, 0);
            return true;
        }
        if is_local && mods == 0 && [VK_RETURN, VK_TAB].contains(&key) {
            SetDlgItemTextW(
                window,
                CURRENT,
                wide("回车和 Tab 用于确认和切换焦点，请换一个键位。").as_ptr(),
            );
            return true;
        }
        if !is_local && mods == 0 && !(VK_F1..=VK_F24).contains(&key) {
            SetDlgItemTextW(
                window,
                CURRENT,
                wide("请同时按下修饰键，或使用 F1–F24。Esc 取消").as_ptr(),
            );
        } else {
            bind(window, mods, u32::from(key));
        }
        return true;
    }
    IsDialogMessageW(window, msg) != 0
}

unsafe extern "system" fn proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            match id {
                PICK if (w >> 16) == CBN_SELCHANGE as usize => refresh(window),
                RECORD => {
                    LISTENING.with(|cell| cell.set(true));
                    SetDlgItemTextW(
                        window,
                        CURRENT,
                        wide("按下新的快捷键组合，按 Esc 取消。").as_ptr(),
                    );
                    SetFocus(window);
                }
                CLEAR => bind(window, 0, 0),
                RESTORE => {
                    if let Some(i) = selected(window) {
                        let (mods, key) = local(i)
                            .map(|op| op.default)
                            .unwrap_or_else(|| COMMANDS[i].default);
                        bind(window, mods, key);
                    }
                }
                _ => {}
            }
        }
        WM_NCDESTROY => {
            WINDOW.with(|cell| cell.set(ptr::null_mut()));
            LISTENING.with(|cell| cell.set(false));
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}
