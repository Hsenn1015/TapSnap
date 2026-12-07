use crate::capture::{copy_image, copy_unicode, read_image, save_image, save_image_to_path};
use crate::pixels::Frame;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::fs;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[path = "pin_groups.rs"]
mod group_editor;
#[path = "pin_store.rs"]
mod store;

pub fn groups(owner: HWND) -> Result<(), String> {
    group_editor::show(owner)
}

const READ_IMAGE_TEXT: usize = 11;

struct Pin {
    frame: RefCell<Rc<Frame>>,
    id: String,
    source_text: Option<String>,
    double_click_close: bool,
}

thread_local! { static OPEN: RefCell<Vec<(String, HWND)>> = const { RefCell::new(Vec::new()) }; }

pub fn restore_session() {
    let Ok(data) = store::read() else { return };
    let mut budget = store::MAX_BYTES;
    for row in data["Open"].as_array().unwrap().iter().take(40) {
        if row["ContentBytes"].as_u64().unwrap_or(0) > budget {
            continue;
        }
        let Ok(path) = store::image_path(row["Id"].as_str().unwrap()) else {
            continue;
        };
        if let Ok(frame) = read_image(&path) {
            let bytes = frame.bgra.len() as u64;
            if bytes <= budget && open_saved(frame, row, &data).is_ok() {
                budget -= bytes;
            }
        }
    }
}

pub fn restore_closed() -> Result<(), String> {
    let mut data = store::read()?;
    if data["Open"].as_array().unwrap().len() >= 40 {
        return Err("已打开 40 张贴图，请先关闭一张".into());
    }
    let mut restored = None;
    for (index, row) in data["Closed"].as_array().unwrap().iter().enumerate() {
        let path = store::image_path(row["Id"].as_str().ok_or("贴图编号无效")?)?;
        if let Ok(frame) = read_image(&path) {
            restored = Some((index, row.clone(), frame));
            break;
        }
    }
    let (index, mut row, frame) = restored.ok_or("暂无可恢复的贴图")?;
    row["ClickThrough"] = json!(false);
    row["ContentBytes"] = json!(frame.bgra.len());
    data["AllHidden"] = json!(false);
    if let Some(hidden) = data["HiddenGroups"].as_array_mut() {
        hidden.retain(|g| g != &row["Group"]);
    }
    let window = open_saved(frame, &row, &data)?;
    data["Closed"].as_array_mut().unwrap().remove(index);
    data["Open"].as_array_mut().unwrap().push(row);
    if let Err(error) = store::commit(&mut data) {
        unsafe {
            DestroyWindow(window);
        }
        return Err(error);
    }
    refresh_visibility(&data);
    Ok(())
}

pub fn toggle_all() -> Result<(), String> {
    let mut data = store::read()?;
    data["AllHidden"] = json!(data["AllHidden"] != true);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

fn refresh_visibility(data: &Value) {
    let windows = OPEN.with_borrow(Clone::clone);
    for (id, window) in windows {
        if let Some(row) = data["Open"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["Id"] == id)
        {
            unsafe {
                ShowWindow(
                    window,
                    if store::hidden(data, row) {
                        SW_HIDE
                    } else {
                        SW_SHOWNOACTIVATE
                    },
                );
            }
        }
    }
}

fn dismiss(id: &str) {
    let window =
        OPEN.with_borrow(|list| list.iter().find(|(other, _)| other == id).map(|(_, w)| *w));
    if let Some(hwnd) = window {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}

fn open_saved(frame: Frame, row: &Value, data: &Value) -> Result<HWND, String> {
    let id = row["Id"].as_str().ok_or("无效的贴图编号")?.to_owned();
    let frame = oriented(frame, row);
    let pin = Pin {
        frame: RefCell::new(Rc::new(frame)),
        id,
        source_text: row["SourceText"].as_str().map(str::to_owned),
        double_click_close: data["Preferences"]["DoubleClickToClose"] != false,
    };
    let hwnd = create(pin, row, true, false)?;
    if !store::hidden(data, row) {
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    Ok(hwnd)
}

pub fn show(frame: &Frame) -> Result<(), String> {
    show_new(frame, None, true)
}

pub fn from_clipboard(owner: HWND) -> Result<(), String> {
    show_content(crate::history::current(owner)?)
}

pub(crate) fn show_content(content: crate::history::Content) -> Result<(), String> {
    use crate::history::Content;
    match content {
        Content::Image(mut frame) => {
            let mut point: POINT = unsafe { zeroed() };
            unsafe {
                GetCursorPos(&mut point);
            }
            frame.x = point.x;
            frame.y = point.y;
            show_new(&frame, None, false)
        }
        Content::Text(text) => show_new(&render_text(&text)?, Some(text), false),
    }
}

fn show_new(frame: &Frame, source_text: Option<String>, at_selection: bool) -> Result<(), String> {
    let bytes = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|count| count.checked_mul(4));
    if frame.width == 0
        || frame.height == 0
        || frame.width > i32::MAX as u32
        || frame.height > i32::MAX as u32
        || bytes != Some(frame.bgra.len())
    {
        return Err("贴图图像尺寸无效".into());
    }

    if frame.bgra.len() as u64 > store::MAX_BYTES {
        return Err("贴图超过 512 MB 上限".into());
    }
    let mut data = store::read()?;
    let id = store::new_id()?;
    let mut row = json!({"Id":id, "Group":"默认", "X":frame.x, "Y":frame.y,
        "Topmost":data["Preferences"]["DefaultTopmost"] != false,
        "Opacity":data["Preferences"]["DefaultOpacity"].as_f64().unwrap_or(1.0),
        "ClickThrough":false, "ContentBytes":frame.bgra.len(), "SourceText":source_text});
    let pin = Pin {
        frame: RefCell::new(Rc::new(frame.clone())),
        id: id.clone(),
        source_text,
        double_click_close: data["Preferences"]["DoubleClickToClose"] != false,
    };
    let hwnd = create(pin, &row, false, at_selection)?;
    unsafe {
        remember_bounds(hwnd, &mut row);
    }
    let path = store::image_path(&id)?;
    let save = (|| {
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        save_image_to_path(frame, &path)?;
        data["Open"].as_array_mut().unwrap().push(row.clone());
        store::commit(&mut data)
    })();
    if let Err(error) = save {
        unsafe {
            DestroyWindow(hwnd);
        }
        let _ = fs::remove_file(path);
        return Err(error);
    }
    if !store::hidden(&data, &row) {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
    Ok(())
}

fn create(pin: Pin, row: &Value, restoring: bool, at_selection: bool) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("TapSnap.Rust.Pin");
        let definition = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&definition) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "无法注册贴图窗口：{}",
                std::io::Error::last_os_error()
            ));
        }
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_LAYERED;
        if row["Topmost"] != false {
            ex |= WS_EX_TOPMOST;
        }
        if row["ClickThrough"] == true {
            ex |= WS_EX_TRANSPARENT;
        }
        let frame = Rc::clone(&pin.frame.borrow());
        let (x, y) = (
            row["X"].as_i64().unwrap_or(0) as i32,
            row["Y"].as_i64().unwrap_or(0) as i32,
        );
        let hwnd = CreateWindowExW(
            ex,
            class.as_ptr(),
            wide("TapSnap 贴图").as_ptr(),
            WS_POPUP,
            x,
            y,
            frame.width as i32,
            frame.height as i32,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(format!(
                "无法创建贴图窗口：{}",
                std::io::Error::last_os_error()
            ));
        }
        crate::ui_theme::style_window(
            hwnd,
            crate::ui_theme::CornerStyle::RoundSmall,
            crate::ui_theme::Backdrop::None,
        );
        crate::ui_theme::set_border_color(hwnd, 0x0046423d);
        let scale = dpi(hwnd);
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut screen: MONITORINFO = zeroed();
        screen.cbSize = size_of::<MONITORINFO>() as u32;
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let fits_desktop = x >= left
            && y >= top
            && i64::from(x) + i64::from(frame.width)
                <= i64::from(left) + i64::from(GetSystemMetrics(SM_CXVIRTUALSCREEN))
            && i64::from(y) + i64::from(frame.height)
                <= i64::from(top) + i64::from(GetSystemMetrics(SM_CYVIRTUALSCREEN));
        if !(at_selection && fits_desktop) && GetMonitorInfoW(monitor, &mut screen) != 0 {
            let area = screen.rcWork;
            let (w, h) = if restoring {
                (
                    (row["Width"].as_f64().unwrap_or(frame.width as f64 / scale) * scale)
                        .round()
                        .clamp(1.0, 32767.0) as i32,
                    (row["Height"]
                        .as_f64()
                        .unwrap_or(frame.height as f64 / scale)
                        * scale)
                        .round()
                        .clamp(1.0, 32767.0) as i32,
                )
            } else {
                let fit = (f64::from(area.right - area.left) / frame.width as f64)
                    .min(f64::from(area.bottom - area.top) / frame.height as f64)
                    .min(1.0);
                (
                    (frame.width as f64 * fit).round().max(1.0) as i32,
                    (frame.height as f64 * fit).round().max(1.0) as i32,
                )
            };
            let (px, py) = if restoring
                && !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_null()
            {
                (x, y)
            } else {
                (
                    x.clamp(area.left, (area.right - w).max(area.left)),
                    y.clamp(area.top, (area.bottom - h).max(area.top)),
                )
            };
            SetWindowPos(
                hwnd,
                null_mut(),
                px,
                py,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let opacity = row["Opacity"].as_f64().unwrap_or(1.0).clamp(0.15, 1.0);
        SetLayeredWindowAttributes(hwnd, 0, (255.0 * opacity).round() as u8, LWA_ALPHA);
        let id = pin.id.clone();
        let image = Rc::into_raw(Rc::new(pin));
        SetLastError(0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, image as isize);
        if GetLastError() != 0 {
            let error = std::io::Error::last_os_error();
            drop(Rc::from_raw(image));
            DestroyWindow(hwnd);
            return Err(format!("无法初始化贴图窗口：{error}"));
        }
        OPEN.with_borrow_mut(|list| list.push((id, hwnd)));
        Ok(hwnd)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Pin;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        OPEN.with_borrow_mut(|list| list.retain(|(_, w)| *w != hwnd));
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    // Menus and file dialogs run nested message loops that can close this pin.
    Rc::increment_strong_count(raw);
    let pin = Rc::from_raw(raw);
    let frame = Rc::clone(&pin.frame.borrow());
    match msg {
        WM_COMMAND if w & 0xffff == READ_IMAGE_TEXT => {
            report(hwnd, crate::desktop::read_image_text((*frame).clone()));
        }
        WM_PAINT => paint(hwnd, &frame),
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => return HTCAPTION as LRESULT,
        WM_NCRBUTTONUP | WM_CONTEXTMENU => menu(hwnd, l, &pin),
        WM_NCLBUTTONDBLCLK if pin.double_click_close => {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as i16) as f64;
            if GetKeyState(VK_CONTROL as i32) < 0 {
                let mut alpha = 255;
                if GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, null_mut()) != 0 {
                    let next = (f64::from(alpha) / 255.0 + 0.08 * delta / 120.0).clamp(0.15, 1.0);
                    SetLayeredWindowAttributes(hwnd, 0, (255.0 * next).round() as u8, LWA_ALPHA);
                }
            } else {
                zoom(hwnd, delta, &frame);
            }
            SetTimer(hwnd, 1, 200, None);
        }
        WM_EXITSIZEMOVE | WM_TIMER => {
            KillTimer(hwnd, 1);
            if let Ok(mut data) = store::read() {
                if msg == WM_EXITSIZEMOVE && data["Preferences"]["Snap"] != false {
                    let mut bounds: RECT = zeroed();
                    let mut mi: MONITORINFO = zeroed();
                    mi.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetWindowRect(hwnd, &mut bounds) != 0
                        && GetMonitorInfoW(
                            MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST),
                            &mut mi,
                        ) != 0
                    {
                        let (x, y) = snap(bounds, mi.rcMonitor);
                        SetWindowPos(
                            hwnd,
                            null_mut(),
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                }
                if let Some(row) = data["Open"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| r["Id"] == pin.id)
                {
                    remember_bounds(hwnd, row);
                    let _ = store::commit(&mut data);
                }
            }
        }
        WM_CLOSE => {
            let save = (|| {
                let mut data = store::read()?;
                let open = data["Open"].as_array_mut().unwrap();
                if let Some(i) = open.iter().position(|r| r["Id"] == pin.id) {
                    let mut row = open.remove(i);
                    remember_bounds(hwnd, &mut row);
                    data["Closed"].as_array_mut().unwrap().insert(0, row);
                    store::commit(&mut data)?;
                }
                Ok(())
            })();
            match save {
                Ok(()) => {
                    DestroyWindow(hwnd);
                }
                Err(e) => report(hwnd, Err(e)),
            }
        }
        WM_KEYDOWN if matches!(w as u16, VK_ESCAPE | VK_DELETE | VK_BACK) => {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        WM_KEYDOWN if w == b'C' as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
            if let Some(text) = pin.source_text.as_deref() {
                report(hwnd, copy_unicode(text, hwnd));
            } else {
                report(hwnd, copy_image(&frame, hwnd));
            }
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

fn snap(bounds: RECT, area: RECT) -> (i32, i32) {
    let (mut x, mut y) = (bounds.left, bounds.top);
    if (bounds.left - area.left).abs() < 16 {
        x = area.left;
    }
    if (bounds.top - area.top).abs() < 16 {
        y = area.top;
    }
    if (bounds.right - area.right).abs() < 16 {
        x = area.right - (bounds.right - bounds.left);
    }
    if (bounds.bottom - area.bottom).abs() < 16 {
        y = area.bottom - (bounds.bottom - bounds.top);
    }
    (x, y)
}

unsafe fn dpi(hwnd: HWND) -> f64 {
    GetDpiForWindow(hwnd).max(96) as f64 / 96.0
}

unsafe fn remember_bounds(hwnd: HWND, row: &mut Value) {
    let mut r: RECT = zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return;
    }
    let scale = dpi(hwnd);
    let mut alpha = 255;
    if GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, null_mut()) != 0 {
        row["Opacity"] = json!(f64::from(alpha) / 255.0);
    }
    row["X"] = json!(r.left);
    row["Y"] = json!(r.top);
    row["Width"] = json!((r.right - r.left) as f64 / scale);
    row["Height"] = json!((r.bottom - r.top) as f64 / scale);
}

unsafe fn paint(hwnd: HWND, frame: &Frame) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut area: RECT = zeroed();
    if !dc.is_null() && GetClientRect(hwnd, &mut area) != 0 {
        if !crate::ui_d2d::draw_bgra_frame(dc, area, frame.width, frame.height, &frame.bgra) {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = frame.width as i32;
            info.bmiHeader.biHeight = -(frame.height as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, null_mut());
            StretchDIBits(
                dc,
                0,
                0,
                area.right,
                area.bottom,
                0,
                0,
                frame.width as i32,
                frame.height as i32,
                frame.bgra.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    EndPaint(hwnd, &ps);
}

unsafe fn zoom(hwnd: HWND, delta: f64, frame: &Frame) {
    let mut bounds: RECT = zeroed();
    let mut cursor: POINT = zeroed();
    if GetWindowRect(hwnd, &mut bounds) == 0 || GetCursorPos(&mut cursor) == 0 {
        return;
    }
    let old_width = (bounds.right - bounds.left).max(1) as f64;
    let old_height = (bounds.bottom - bounds.top).max(1) as f64;
    let scale = ((old_width / frame.width as f64) * 1.12_f64.powf(delta / 120.0)).clamp(0.1, 8.0);
    let width = (frame.width as f64 * scale).round().max(1.0);
    let height = (frame.height as f64 * scale).round().max(1.0);
    let left = cursor.x as f64 - (cursor.x - bounds.left) as f64 * width / old_width;
    let top = cursor.y as f64 - (cursor.y - bounds.top) as f64 * height / old_height;
    SetWindowPos(
        hwnd,
        null_mut(),
        left.round() as i32,
        top.round() as i32,
        width as i32,
        height as i32,
        SWP_NOACTIVATE | SWP_NOZORDER,
    );
}

unsafe fn menu(hwnd: HWND, position: LPARAM, pin: &Pin) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    for (command, label) in [(1, "复制图片\tCtrl+C"), (2, "另存为"), (3, "关闭贴图\tEsc")]
    {
        AppendMenuW(menu, MF_STRING, command, wide(label).as_ptr());
    }
    if pin.source_text.is_some() {
        AppendMenuW(menu, MF_STRING, 4, wide("复制文字").as_ptr());
    }
    AppendMenuW(menu, MF_STRING, 5, wide("编辑标注").as_ptr());
    for (id, label) in [
        (6, "向右旋转"),
        (7, "向左旋转"),
        (8, "水平翻转"),
        (9, "垂直翻转"),
        (10, "置顶 / 取消置顶"),
    ] {
        AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
    }
    if pin.source_text.is_none() {
        AppendMenuW(menu, MF_STRING, 11, wide("识别文字").as_ptr());
    }
    AppendMenuW(
        menu,
        MF_STRING,
        12,
        wide("鼠标穿透（在贴图分组内恢复操作）").as_ptr(),
    );
    let groups = store::read()
        .map(|data| group_editor::names(&data))
        .unwrap_or_default();
    if !groups.is_empty() {
        let submenu = CreatePopupMenu();
        if !submenu.is_null() {
            for (i, group) in groups.iter().enumerate() {
                AppendMenuW(
                    submenu,
                    MF_STRING,
                    100 + i,
                    wide(&group.replace('&', "&&")).as_ptr(),
                );
            }
            AppendMenuW(
                menu,
                MF_POPUP,
                submenu as usize,
                wide("移动到分组").as_ptr(),
            );
        }
    }
    let (x, y) = if position == -1 {
        let mut bounds: RECT = zeroed();
        GetWindowRect(hwnd, &mut bounds);
        (
            bounds.left + (bounds.right - bounds.left) / 2,
            bounds.top + (bounds.bottom - bounds.top) / 2,
        )
    } else {
        ((position as i16) as i32, ((position >> 16) as i16) as i32)
    };
    let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
    DestroyMenu(menu);
    if IsWindow(hwnd) != 0 {
        let frame = Rc::clone(&pin.frame.borrow());
        match command {
            1 => report(hwnd, copy_image(&frame, hwnd)),
            2 => report(hwnd, save_image(&frame, hwnd).map(|_| ())),
            3 => {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            4 => {
                if let Some(s) = pin.source_text.as_deref() {
                    report(hwnd, copy_unicode(s, hwnd));
                }
            }
            5 => report(hwnd, crate::desktop::edit_image((*frame).clone())),
            6..=10 | 12 => report(hwnd, change_view(hwnd, pin, command)),
            11 => {
                SendMessageW(hwnd, WM_COMMAND, READ_IMAGE_TEXT, 0);
            }
            i if i >= 100 => {
                if let Some(group) = groups.get((i - 100) as usize) {
                    report(hwnd, group_editor::move_pin(&pin.id, group));
                }
            }
            _ => {}
        }
    }
}

unsafe fn change_view(hwnd: HWND, pin: &Pin, command: i32) -> Result<(), String> {
    let mut data = store::read()?;
    let row = data["Open"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["Id"] == pin.id)
        .ok_or("贴图已关闭")?;
    remember_bounds(hwnd, row);
    if command == 12 {
        row["ClickThrough"] = json!(true);
        store::commit(&mut data)?;
        let flags = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, flags | WS_EX_TRANSPARENT as isize);
        return Ok(());
    }
    if command == 10 {
        let topmost = row["Topmost"] == false;
        row["Topmost"] = json!(topmost);
        store::commit(&mut data)?;
        SetWindowPos(
            hwnd,
            if topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        return Ok(());
    }
    let rotate = matches!(command, 6 | 7);
    if rotate {
        let direction = if command == 6 { 1 } else { -1 };
        row["QuarterTurns"] = json!((row["QuarterTurns"].as_i64().unwrap_or(0).rem_euclid(4)
            + direction)
            .rem_euclid(4));
        let flip_x = row["FlipHorizontal"] == true;
        row["FlipHorizontal"] = json!(row["FlipVertical"] == true);
        row["FlipVertical"] = json!(flip_x);
        let width = row["Width"].clone();
        row["Width"] = row["Height"].clone();
        row["Height"] = width;
    } else {
        let key = if command == 8 {
            "FlipHorizontal"
        } else {
            "FlipVertical"
        };
        row[key] = json!(row[key] != true);
    }
    let image = oriented(read_image(&store::image_path(&pin.id)?)?, row);
    store::commit(&mut data)?;
    *pin.frame.borrow_mut() = Rc::new(image);
    if rotate {
        let mut r: RECT = zeroed();
        if GetWindowRect(hwnd, &mut r) != 0 {
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                r.bottom - r.top,
                r.right - r.left,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    InvalidateRect(hwnd, null(), 0);
    Ok(())
}

fn oriented(frame: Frame, row: &Value) -> Frame {
    let turns = row["QuarterTurns"].as_i64().unwrap_or(0).rem_euclid(4);
    let flip_x = row["FlipHorizontal"] == true;
    let flip_y = row["FlipVertical"] == true;
    if turns == 0 && !flip_x && !flip_y {
        return frame;
    }
    let (w, h) = (frame.width, frame.height);
    let (width, height) = if turns % 2 == 0 { (w, h) } else { (h, w) };
    let mut bgra = vec![0; frame.bgra.len()];
    for y in 0..h {
        for x in 0..w {
            let (mut px, mut py) = match turns {
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (y, w - 1 - x),
                _ => (x, y),
            };
            if flip_x {
                px = width - 1 - px;
            }
            if flip_y {
                py = height - 1 - py;
            }
            let src = (y as usize * w as usize + x as usize) * 4;
            let dst = (py as usize * width as usize + px as usize) * 4;
            bgra[dst..dst + 4].copy_from_slice(&frame.bgra[src..src + 4]);
        }
    }
    Frame {
        x: frame.x,
        y: frame.y,
        width,
        height,
        bgra,
    }
}

fn render_text(text: &str) -> Result<Frame, String> {
    unsafe {
        let mut units = wide(text);
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err("无法绘制文字贴图".into());
        }
        let font = CreateFontW(
            -20,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let old_font = if !font.is_null() {
            SelectObject(dc, font)
        } else {
            null_mut()
        };
        let result = (|| {
            let flags = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
            let mut bounds = RECT {
                left: 0,
                top: 0,
                right: 540,
                bottom: 0,
            };
            let count = (units.len() - 1) as i32;
            if DrawTextW(
                dc,
                units.as_mut_ptr(),
                count,
                &mut bounds,
                flags | DT_CALCRECT,
            ) == 0
            {
                return Err("剪贴板文字为空".into());
            }
            let (width, height) = (
                (bounds.right + 24).clamp(40, 1024),
                (bounds.bottom + 24).max(36),
            );
            if height > 32767 {
                return Err("文字过长，请选择一部分再贴图".into());
            }
            let mut format: BITMAPINFO = zeroed();
            format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            format.bmiHeader.biWidth = width;
            format.bmiHeader.biHeight = -height;
            format.bmiHeader.biPlanes = 1;
            format.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &format, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                return Err("无法分配文字贴图".into());
            }
            let old = SelectObject(dc, bitmap);
            let mut canvas = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(dc, &canvas, GetStockObject(WHITE_BRUSH) as HBRUSH);
            canvas.left = 12;
            canvas.top = 12;
            canvas.right -= 12;
            canvas.bottom -= 12;
            SetTextColor(dc, 0x00252525);
            SetBkMode(dc, TRANSPARENT as i32);
            DrawTextW(dc, units.as_mut_ptr(), count, &mut canvas, flags);
            GdiFlush();
            let mut bgra =
                std::slice::from_raw_parts(bits.cast::<u8>(), width as usize * height as usize * 4)
                    .to_vec();
            for pixel in bgra.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
            let mut pos: POINT = zeroed();
            GetCursorPos(&mut pos);
            Ok(Frame {
                x: pos.x,
                y: pos.y,
                width: width as u32,
                height: height as u32,
                bgra,
            })
        })();
        if !font.is_null() {
            SelectObject(dc, old_font);
            DeleteObject(font);
        }
        DeleteDC(dc);
        result
    }
}

unsafe fn report(hwnd: HWND, result: Result<(), String>) {
    if let Err(message) = result {
        MessageBoxW(
            hwnd,
            wide(&message).as_ptr(),
            wide("TapSnap").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snaps_in_physical_pixels_on_a_monitor_to_the_left() {
        let area = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 960,
        };
        let bounds = RECT {
            left: -1910,
            top: 20,
            right: -1710,
            bottom: 160,
        };
        assert_eq!(snap(bounds, area), (-1920, 20));
        let bounds = RECT {
            left: -216,
            top: 815,
            right: -10,
            bottom: 956,
        };
        assert_eq!(snap(bounds, area), (-206, 819));
    }

    #[test]
    fn restored_pin_applies_saved_rotation_then_flipping() {
        let frame = Frame {
            x: -9,
            y: 4,
            width: 3,
            height: 2,
            bgra: (0..6).flat_map(|b| [b, 0, 0, 255]).collect(),
        };
        let rotated = oriented(frame.clone(), &json!({"QuarterTurns":1}));
        assert_eq!((rotated.width, rotated.height), (2, 3));
        let blue = |f: &Frame| f.bgra.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>();
        assert_eq!(blue(&rotated), [3, 0, 4, 1, 5, 2]);
        let flipped = oriented(frame, &json!({"QuarterTurns":1,"FlipHorizontal":true}));
        assert_eq!(blue(&flipped), [0, 3, 1, 4, 2, 5]);
    }
}
