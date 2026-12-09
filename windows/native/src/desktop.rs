use std::{mem, ptr};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
    },
    System::{
        DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
        LibraryLoader::GetModuleHandleW,
        Threading::CreateMutexW,
    },
    UI::{
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        Input::KeyboardAndMouse::{
            RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
        },
        Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        },
        WindowsAndMessaging::*,
    },
};

#[path = "annotation_effects.rs"]
mod annotation_effects;
#[path = "annotation_style.rs"]
mod annotation_style;
#[path = "editor_view.rs"]
mod editor_view;
#[path = "floating.rs"]
mod floating;
#[path = "general_menu.rs"]
mod general_menu;
#[path = "overlay.rs"]
mod overlay;
#[path = "presets.rs"]
mod presets;
#[path = "privacy_options.rs"]
mod privacy_options;
#[path = "quick_translate.rs"]
mod quick_translate;
#[path = "recognition_menu.rs"]
mod recognition_menu;
#[path = "settings_window.rs"]
mod settings_window;
#[path = "shortcut_window.rs"]
mod shortcut_window;
#[path = "text_reader.rs"]
mod text_reader;
#[path = "translation_options.rs"]
mod translation_options;
#[path = "window_shortcut.rs"]
mod window_shortcut;
pub(crate) use overlay::draw_recording_ink;
use overlay::Mode;

const TRAY_EVENT: u32 = WM_APP + 1;
const RETRY_TRAY: usize = 0x710;
const CAPTURE: usize = 1;
const HISTORY: usize = 6;
const PIN_CLIPBOARD: usize = 9;
const PRIVACY: usize = 18;
const RESTORE_PIN: usize = 19;
const TOGGLE_PINS: usize = 20;
const MONITOR: usize = 21;
const DELAY: usize = 22;
const PIN_GROUPS: usize = 23;
const TOOLBAR: usize = 24;
const PRESETS: usize = 25;
const TRANSLATION_SETTINGS: usize = 26;
const OPEN_IMAGE: usize = 27;
const EDIT_CLIPBOARD: usize = 28;
const EDIT_RECENT: usize = 29;
const BALL: usize = 13;
const GALLERY: usize = 15;
const QUIT: usize = 16;
const SETTINGS: usize = 17;
const SELECTION_TOOLBAR: usize = 30;
const SETTINGS_CENTER: usize = 31;
const SHIFT_CONTROL: u32 = MOD_SHIFT | MOD_CONTROL;

struct Command {
    key: &'static str,
    label: &'static str,
    default: (u32, u32),
    mode: Option<Mode>,
}

const COMMANDS: &[Command] = &[
    Command {
        key: "capture",
        label: "截图",
        default: (MOD_CONTROL, 0x31),
        mode: Some(Mode::Capture),
    },
    Command {
        key: "capturePin",
        label: "截图并贴图",
        default: (SHIFT_CONTROL, 0x32),
        mode: Some(Mode::Pin),
    },
    Command {
        key: "longShot",
        label: "长截图",
        default: (SHIFT_CONTROL, 0x4c),
        mode: Some(Mode::LongShot),
    },
    Command {
        key: "record",
        label: "屏幕录制",
        default: (SHIFT_CONTROL, 0x52),
        mode: Some(Mode::Record),
    },
    Command {
        key: "ocr",
        label: "文字识别",
        default: (SHIFT_CONTROL, 0x4f),
        mode: Some(Mode::Ocr),
    },
    Command {
        key: "history",
        label: "剪贴板历史",
        default: (SHIFT_CONTROL, 0x48),
        mode: None,
    },
    Command {
        key: "quickCapture",
        label: "极速截图",
        default: (0, 0),
        mode: Some(Mode::QuickCapture),
    },
    Command {
        key: "quickOcr",
        label: "极速取字",
        default: (0, 0),
        mode: Some(Mode::QuickOcr),
    },
    Command {
        key: "clipboardPin",
        label: "贴图（剪贴板）",
        default: (SHIFT_CONTROL, 0x56),
        mode: None,
    },
    Command {
        key: "appSnapshot",
        label: "截取活动窗口",
        default: (0, 0),
        mode: Some(Mode::Window),
    },
    Command {
        key: "repeatLastSelection",
        label: "重截上次区域",
        default: (0, 0),
        mode: Some(Mode::Repeat),
    },
    Command {
        key: "ocrFull",
        label: "全屏文字识别",
        default: (0, 0),
        mode: Some(Mode::MonitorOcr),
    },
    Command {
        key: "toolBall",
        label: "显示 / 隐藏悬浮球",
        default: (0, 0),
        mode: None,
    },
    Command {
        key: "quickTranslate",
        label: "截图秒译",
        default: (SHIFT_CONTROL, 0x54),
        mode: Some(Mode::Translation),
    },
    Command {
        key: "gallery",
        label: "侧边画廊",
        default: (SHIFT_CONTROL, 0x47),
        mode: None,
    },
];

fn shortcut_label(mods: u32, vk: u32) -> String {
    if vk == 0 {
        return "未设置".into();
    }
    let mut parts: Vec<String> = [(2, "Ctrl"), (1, "Alt"), (4, "Shift"), (8, "Win")]
        .into_iter()
        .filter(|&(flag, _)| mods & flag != 0)
        .map(|(_, name)| name.to_owned())
        .collect();
    let name = unsafe {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC_EX,
        };
        let scan = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX);
        let mut buffer = [0u16; 64];
        let extended = if scan & 0xff00 != 0 { 1 << 24 } else { 0 };
        let count = GetKeyNameTextW(
            (((scan & 255) << 16) | extended) as i32,
            buffer.as_mut_ptr(),
            buffer.len() as i32,
        );
        if count > 0 {
            String::from_utf16_lossy(&buffer[..count as usize])
        } else {
            format!("VK {vk:02X}")
        }
    };
    parts.push(name);
    parts.join("+")
}

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn report(window: HWND, message: &str) {
    unsafe {
        MessageBoxW(
            window,
            wide(message).as_ptr(),
            wide("TapSnap").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

unsafe fn tray(window: HWND, operation: u32) -> bool {
    let mut data: NOTIFYICONDATAW = mem::zeroed();
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_EVENT;
    data.hIcon = LoadIconW(GetModuleHandleW(ptr::null()), 1usize as *const u16);
    if data.hIcon.is_null() {
        data.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
    }
    let tip = wide("TapSnap · 双击截图，右键打开菜单");
    // Use a local buffer, as NOTIFYICONDATAW is packed on x86.
    let mut text = [0; 128];
    text[..tip.len()].copy_from_slice(&tip);
    data.szTip = text;
    Shell_NotifyIconW(operation, &data) != 0
}

unsafe fn choose_tray_action(window: HWND) {
    let foreground = GetForegroundWindow();
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (i, cmd) in COMMANDS.iter().enumerate() {
        let (mods, key) = crate::settings::shortcut(cmd.key, cmd.default);
        let label = if key == 0 {
            cmd.label.into()
        } else {
            format!("{}\t{}", cmd.label, shortcut_label(mods, key))
        };
        AppendMenuW(menu, MF_STRING, i + 1, wide(&label).as_ptr());
    }
    AppendMenuW(
        menu,
        MF_STRING,
        OPEN_IMAGE,
        wide("打开图片并编辑…").as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING,
        EDIT_CLIPBOARD,
        wide("编辑剪贴板图片").as_ptr(),
    );
    AppendMenuW(
        menu,
        if overlay::has_recent() {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        },
        EDIT_RECENT,
        wide("编辑最近截图").as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, PRESETS, wide("截图预设…").as_ptr());
    AppendMenuW(menu, MF_STRING, MONITOR, wide("全屏截图").as_ptr());
    AppendMenuW(menu, MF_STRING, DELAY, wide("延时截图（3 秒）").as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        RESTORE_PIN,
        wide("恢复上次关闭的贴图").as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, PIN_GROUPS, wide("贴图分组…").as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        TOGGLE_PINS,
        wide("显示 / 隐藏所有贴图").as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, PRIVACY, wide("隐私打码").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(
        menu,
        MF_STRING,
        SETTINGS_CENTER,
        wide("设置中心…").as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING,
        TOOLBAR,
        wide("显示 / 隐藏桌面工具栏").as_ptr(),
    );
    AppendMenuW(
        menu,
        MF_STRING,
        TRANSLATION_SETTINGS,
        wide("翻译设置…").as_ptr(),
    );
    general_menu::append(menu);
    recognition_menu::append(menu);
    AppendMenuW(
        menu,
        MF_STRING,
        SELECTION_TOOLBAR,
        wide("框选工具栏设置…").as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, SETTINGS, wide("快捷键设置").as_ptr());
    AppendMenuW(menu, MF_STRING, QUIT, wide("退出 TapSnap").as_ptr());
    let mut at: POINT = mem::zeroed();
    GetCursorPos(&mut at);
    SetForegroundWindow(window);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        at.x,
        at.y,
        0,
        window,
        ptr::null(),
    );
    DestroyMenu(menu);
    PostMessageW(window, WM_NULL, 0, 0);
    dispatch(window, command as usize, foreground);
}

pub(crate) fn read_image_text(frame: crate::pixels::Frame) -> Result<(), String> {
    let owner = unsafe { GetForegroundWindow() };
    if let Some(frame) = crate::ocr::review_before_output(frame, owner)? {
        unsafe { text_reader::start(text_reader::Task::Text, frame) }?;
    }
    Ok(())
}

pub(crate) fn edit_image(frame: crate::pixels::Frame) -> Result<(), String> {
    unsafe { overlay::open_image(frame) }
}

unsafe fn dispatch(window: HWND, id: usize, foreground: HWND) {
    match id {
        EDIT_RECENT => {
            if let Err(e) = overlay::open_recent() {
                report(window, &e);
            }
        }
        OPEN_IMAGE => {
            if let Err(e) = editor_view::open_file(window)
                .and_then(|frame| frame.map(edit_image).transpose().map(|_| ()))
            {
                report(window, &e);
            }
        }
        EDIT_CLIPBOARD => {
            let result = crate::history::current(window).and_then(|item| match item {
                crate::history::Content::Image(frame) => edit_image(frame),
                _ => Err("剪贴板中没有可编辑的图片。".into()),
            });
            if let Err(e) = result {
                report(window, &e);
            }
        }
        DELAY => {
            if SetTimer(window, DELAY, 3000, None) == 0 {
                report(window, "无法启动延时截图。");
            }
        }
        PRESETS => {
            let res = if crate::webview_host::is_available() {
                settings_window::show_tab(window, 6)
            } else {
                presets::show(window, None)
            };
            if let Err(e) = res {
                report(window, &e);
            }
        }
        TOOLBAR => floating::toggle(window, false),
        BALL => floating::toggle(window, true),
        HISTORY => crate::history::show(window),
        GALLERY => crate::history::gallery(window),
        PIN_CLIPBOARD => {
            if let Err(e) = crate::pin::from_clipboard(window) {
                report(window, &e);
            }
        }
        RESTORE_PIN => {
            if let Err(e) = crate::pin::restore_closed() {
                report(window, &e);
            }
        }
        PIN_GROUPS => {
            let res = if crate::webview_host::is_available() {
                settings_window::show_tab(window, 6)
            } else {
                crate::pin::groups(window)
            };
            if let Err(e) = res {
                report(window, &e);
            }
        }
        TOGGLE_PINS => {
            if let Err(e) = crate::pin::toggle_all() {
                report(window, &e);
            }
        }
        general_menu::FIRST..=general_menu::LAST => {
            if let Err(e) = general_menu::apply(window, id) {
                report(window, &e);
            }
        }
        privacy_options::FIRST..=privacy_options::LAST => {
            if let Err(e) = privacy_options::apply(window, id) {
                report(window, &e)
            }
        }
        recognition_menu::FIRST..=recognition_menu::LAST => {
            if let Err(e) = recognition_menu::apply(window, id) {
                report(window, &e);
            }
        }
        SETTINGS_CENTER => {
            if let Err(e) = settings_window::show(window) {
                report(window, &e);
            }
        }
        SETTINGS => {
            if crate::webview_host::is_available() {
                if let Err(e) = settings_window::show_tab(window, 5) {
                    report(window, &e);
                }
            } else {
                shortcut_window::show(window);
            }
        }
        SELECTION_TOOLBAR => {
            let res = if crate::webview_host::is_available() {
                settings_window::show_tab(window, 5)
            } else {
                overlay::selection_commands::configure_toolbar(window)
            };
            if let Err(error) = res {
                report(window, &error);
            }
        }
        TRANSLATION_SETTINGS => {
            let res = if crate::webview_host::is_available() {
                settings_window::show_tab(window, 3)
            } else {
                translation_options::show(window)
            };
            if let Err(e) = res {
                report(window, &e);
            }
        }
        QUIT => {
            if crate::recording::stop_if_active() {
                report(window, "请先完成当前录屏的保存或预览，再退出 TapSnap。");
            } else {
                DestroyWindow(window);
            }
        }
        _ => {
            let mode = if id == PRIVACY {
                Some(Mode::Privacy)
            } else if id == MONITOR {
                Some(Mode::Monitor)
            } else {
                id.checked_sub(1)
                    .and_then(|i| COMMANDS.get(i))
                    .and_then(|cmd| cmd.mode)
            };
            if let Some(mode) = mode {
                if matches!(mode, Mode::Record) && crate::recording::stop_if_active() {
                    return;
                }
                if let Err(error) = overlay::open(mode, foreground) {
                    report(window, &error);
                }
            }
        }
    }
}

unsafe extern "system" fn tray_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY => dispatch(window, w, GetForegroundWindow()),
        WM_TIMER if w == RETRY_TRAY => {
            if tray(window, NIM_ADD) {
                KillTimer(window, RETRY_TRAY);
            }
        }
        WM_TIMER if w == DELAY => {
            KillTimer(window, DELAY);
            dispatch(window, CAPTURE, GetForegroundWindow());
        }
        WM_CLIPBOARDUPDATE => crate::history::changed(window),
        TRAY_EVENT if l as u32 == WM_LBUTTONDBLCLK => {
            dispatch(window, CAPTURE, GetForegroundWindow())
        }
        TRAY_EVENT if l as u32 == WM_RBUTTONUP => choose_tray_action(window),
        WM_DESTROY => {
            window_shortcut::clear();
            tray(window, NIM_DELETE);
            RemoveClipboardFormatListener(window);
            for i in 1..=COMMANDS.len() {
                UnregisterHotKey(window, i as i32);
            }
            PostQuitMessage(0);
        }
        _ => {
            // Explorer broadcasts this when it rebuilds the notification area.
            if message >= 0xc000
                && message == RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())
            {
                if !tray(window, NIM_ADD) {
                    SetTimer(window, RETRY_TRAY, 3000, None);
                } else {
                    KillTimer(window, RETRY_TRAY);
                }
                return 0;
            }
            return DefWindowProcW(window, message, w, l);
        }
    }
    0
}

pub fn run() -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let name = wide("Local\\TapSnap.Windows");
        let mutex = CreateMutexW(ptr::null(), 0, name.as_ptr());
        if mutex.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return Err("TapSnap 已在运行。".into());
        }
        let result = message_loop();
        CloseHandle(mutex);
        result
    }
}

unsafe fn message_loop() -> Result<(), String> {
    let instance = GetModuleHandleW(ptr::null());
    let class = wide("TapSnap.Native.Tray");
    let info = WNDCLASSW {
        lpfnWndProc: Some(tray_proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..mem::zeroed()
    };
    if RegisterClassW(&info) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    overlay::register()?;
    let window = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("TapSnap").as_ptr(),
        0,
        0,
        0,
        0,
        0,
        ptr::null_mut(),
        ptr::null_mut(),
        instance,
        ptr::null(),
    );
    if window.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let tray_ready = tray(window, NIM_ADD);
    if !tray_ready {
        SetTimer(window, RETRY_TRAY, 3000, None);
    }
    AddClipboardFormatListener(window);
    crate::pin::restore_session();
    floating::restore(window);
    let mut conflicts = Vec::new();
    let mut has_hotkey = false;
    for (i, cmd) in COMMANDS.iter().enumerate() {
        let (mods, key) = crate::settings::shortcut(cmd.key, cmd.default);
        if key != 0 {
            if RegisterHotKey(window, (i + 1) as i32, mods | MOD_NOREPEAT, key) == 0 {
                conflicts.push(format!("{} ({})", cmd.label, shortcut_label(mods, key)));
            } else {
                has_hotkey = true;
            }
        }
    }
    if !tray_ready && !has_hotkey {
        report(
            window,
            "通知区域暂不可用，Windows 也未注册任何快捷键。TapSnap 会等待通知区域恢复。",
        );
    } else if tray_ready && !conflicts.is_empty() {
        report(
            window,
            &format!(
                "快捷键已被占用：{}。可在通知区域菜单中更改快捷键。",
                conflicts.join("、")
            ),
        );
    }
    if let Ok(settings) = floating::config() {
        let _ = window_shortcut::change(
            window,
            settings["AppSnapshotTrigger"]
                .as_str()
                .unwrap_or("DoubleCtrl"),
        );
    }
    let mut message: MSG = mem::zeroed();
    loop {
        match GetMessageW(&mut message, ptr::null_mut(), 0, 0) {
            -1 => {
                crate::webview_host::shutdown();
                crate::ui_d2d::shutdown();
                crate::ui_controls::shutdown();
                return Err(std::io::Error::last_os_error().to_string());
            }
            0 => {
                crate::webview_host::shutdown();
                crate::ui_d2d::shutdown();
                crate::ui_controls::shutdown();
                return Ok(());
            }
            _ => {
                if shortcut_window::intercept(&message)
                    || crate::history::intercept(&message)
                    || text_reader::intercept(&message)
                    || overlay::edit_key(&message)
                {
                    continue;
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
