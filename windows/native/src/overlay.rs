use std::{cell::RefCell, mem, ptr};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT},
        WindowsAndMessaging::*,
    },
};

use super::{report, wide};
use crate::capture::{copy_image, save_image, snapshot};
use crate::pixels::{Frame, Rect};

const CLASS: &str = "TapSnap.Native.Selection";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool { Select, Arrow, Line, Pen, Box, Ellipse, Text, Blackout }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Tool(Tool), Undo, Redo, Copy, Save, Pin, Ocr, LongShot(bool), Record, Privacy, TextAt(i32,i32), Cancel,
}

const BUTTONS: &[(Action, &str)] = &[
    (Action::Tool(Tool::Select), "选区"), (Action::Tool(Tool::Arrow), "箭头"),
    (Action::Tool(Tool::Pen), "画笔"), (Action::Tool(Tool::Line), "直线"),
    (Action::Tool(Tool::Text), "文字"), (Action::Tool(Tool::Box), "方框"), (Action::Tool(Tool::Ellipse), "椭圆"), (Action::Tool(Tool::Blackout), "遮盖"),
    (Action::Undo, "撤销"), (Action::Copy, "复制"), (Action::Save, "保存"),
    (Action::Pin, "贴图"), (Action::Ocr, "识字"), (Action::Privacy, "手机/邮箱打码"), (Action::LongShot(false), "长截图"),
    (Action::LongShot(true), "横长截"), (Action::Record, "录屏"), (Action::Cancel, "取消"),
];

#[derive(Clone, Copy)]
pub(super) enum Mode { Capture, Pin, Ocr, LongShot, Record, QuickCapture, Privacy }

impl Mode {
    fn confirm(self) -> Action {
        match self {
            Self::Capture | Self::QuickCapture => Action::Copy, Self::Pin => Action::Pin,
            Self::Ocr => Action::Ocr, Self::LongShot => Action::LongShot(false),
            Self::Record => Action::Record, Self::Privacy => Action::Privacy,
        }
    }
}

struct Mark {
    tool: Tool,
    points: Vec<POINT>,
    text: String,
}

struct Session {
    screen: Frame,
    // All geometry below is in physical pixels relative to the virtual screen.
    region: Option<RECT>,
    anchor: Option<POINT>,
    adjusting: Option<(POINT, RECT, u8)>,
    work_area: RECT,
    dpi: u32,
    tool: Tool,
    marks: Vec<Mark>,
    drawing: Option<Mark>,
    undone: Vec<Mark>,
    busy: bool,
    edit: Option<(HWND, POINT)>,
    mode: Mode,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn with_session<T>(act: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSION.with(|s| s.borrow_mut().as_mut().map(act))
}

pub(super) unsafe fn register() -> Result<(), String> {
    let name = wide(CLASS);
    let info = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(window_proc),
        hInstance: GetModuleHandleW(ptr::null()),
        hCursor: LoadCursorW(ptr::null_mut(), IDC_CROSS),
        lpszClassName: name.as_ptr(),
        ..mem::zeroed()
    };
    if RegisterClassW(&info) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

pub(super) unsafe fn open(mode: Mode) -> Result<(), String> {
    let name = wide(CLASS);
    let current = FindWindowW(name.as_ptr(), ptr::null());
    if !current.is_null() {
        SetForegroundWindow(current);
        return Ok(());
    }
    let screen = snapshot()?;
    let (x, y, width, height) = (screen.x, screen.y, screen.width as i32, screen.height as i32);
    let mut cursor: POINT = mem::zeroed();
    GetCursorPos(&mut cursor);
    let work_area = monitor_area(cursor, x, y, width, height);
    let s = Session { screen, region: None, anchor: None, adjusting: None, work_area, dpi: 96,
        marks: Vec::new(), undone: Vec::new(), drawing: None, tool: Tool::Select, busy: false, edit: None, mode };
    SESSION.with(|cell| cell.replace(Some(s)));
    let window = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, name.as_ptr(),
        wide("TapSnap 截图").as_ptr(), WS_POPUP, x, y, width, height, ptr::null_mut(),
        ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
    if window.is_null() {
        let error = std::io::Error::last_os_error().to_string();
        SESSION.with(|cell| cell.replace(None));
        return Err(error);
    }
    with_session(|s| s.dpi = GetDpiForWindow(window).max(96));
    ShowWindow(window, SW_SHOW);
    SetForegroundWindow(window);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(window);
    Ok(())
}

unsafe fn monitor_area(point: POINT, x: i32, y: i32, width: i32, height: i32) -> RECT {
    let mut info: MONITORINFO = mem::zeroed();
    info.cbSize = mem::size_of::<MONITORINFO>() as u32;
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    if GetMonitorInfoW(monitor, &mut info) != 0 {
        return RECT { left: info.rcWork.left - x, top: info.rcWork.top - y,
            right: info.rcWork.right - x, bottom: info.rcWork.bottom - y };
    }
    RECT { left: 0, top: 0, right: width, bottom: height }
}

fn bounds(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }
}

fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.y >= r.top && p.x < r.right && p.y < r.bottom
}

fn clamp_point(p: POINT, r: RECT) -> POINT {
    POINT { x: p.x.clamp(r.left, r.right - 1), y: p.y.clamp(r.top, r.bottom - 1) }
}

fn toolbar(s: &Session, region: RECT) -> Vec<(RECT, Action, &'static str)> {
    let scale = |v: i32| v * s.dpi as i32 / 96;
    let area = s.work_area;
    let available = (area.right-area.left).max(1);
    let height = scale(32).max(1);
    let mut next_x = 0;
    let mut row = 0;
    let mut widest = 0;
    let mut buttons = Vec::with_capacity(BUTTONS.len());
    for &(action, label) in BUTTONS {
        let units: i32 = label.chars().map(|ch| if ch.is_ascii() { 1 } else { 2 }).sum();
        let width = scale((units * 7 + 12).max(46)).clamp(1,available);
        if next_x > 0 && next_x + width > available {
            row += 1;
            next_x = 0;
        }
        buttons.push((RECT { left:next_x, top:row*height, right:next_x+width, bottom:(row+1)*height },action,label));
        next_x += width;
        widest = widest.max(next_x);
    }
    let left = region.left.clamp(area.left,area.right-widest);
    let below = region.bottom + scale(5);
    let total_height = (row+1)*height;
    let top = if below + total_height <= area.bottom {
        below.max(area.top)
    } else {
        (region.top - scale(5) - total_height).clamp(area.top,(area.bottom-total_height).max(area.top))
    };
    for (bounds,_,_) in &mut buttons {
        bounds.left += left; bounds.right += left;
        bounds.top += top; bounds.bottom += top;
    }
    buttons
}

unsafe fn down(s: &mut Session, p: POINT) -> Option<Action> {
    if let Some(r) = s.region {
        if let Some((_, action, _)) = toolbar(s, r).into_iter().find(|(b, _, _)| inside(*b, p)) {
            return Some(action);
        }
        if s.tool == Tool::Select {
            let grip = (5 * s.dpi / 96) as i32;
            let around = RECT { left:r.left-grip, top:r.top-grip, right:r.right+grip, bottom:r.bottom+grip };
            if inside(around, p) {
                let mut edges = 0;
                if (p.x-r.left).abs() <= grip { edges |= 1; }
                else if (p.x-r.right).abs() <= grip { edges |= 2; }
                if (p.y-r.top).abs() <= grip { edges |= 4; }
                else if (p.y-r.bottom).abs() <= grip { edges |= 8; }
                s.adjusting = Some((p, r, edges));
                return None;
            }
        }
        if inside(r, p) {
            if s.tool == Tool::Text { return Some(Action::TextAt(p.x,p.y)); }
            s.drawing = Some(Mark { tool: s.tool, points: vec![p], text: String::new() });
            return None;
        }
    }
    s.region = None;
    s.marks.clear();
    s.undone.clear();
    s.drawing = None;
    s.anchor = Some(p);
    None
}

fn moved(s: &mut Session, p: POINT) {
    if let Some(anchor) = s.anchor {
        let end = POINT { x: p.x.clamp(0, s.screen.width as i32), y: p.y.clamp(0, s.screen.height as i32) };
        let mut r = bounds(anchor, end);
        if anchor.x != end.x && anchor.y != end.y {
            r.right = (r.right+1).min(s.screen.width as i32);
            r.bottom = (r.bottom+1).min(s.screen.height as i32);
        }
        s.region = Some(r);
    } else if let Some((start, mut r, edges)) = s.adjusting {
        let (dx, dy) = (p.x-start.x, p.y-start.y);
        let (w,h) = (s.screen.width as i32, s.screen.height as i32);
        if edges == 0 {
            let dx = dx.clamp(-r.left, w-r.right);
            let dy = dy.clamp(-r.top, h-r.bottom);
            r.left += dx; r.right += dx; r.top += dy; r.bottom += dy;
        } else {
            if edges & 1 != 0 { r.left = (r.left+dx).clamp(0, r.right-1); }
            if edges & 2 != 0 { r.right = (r.right+dx).clamp(r.left+1,w); }
            if edges & 4 != 0 { r.top = (r.top+dy).clamp(0,r.bottom-1); }
            if edges & 8 != 0 { r.bottom = (r.bottom+dy).clamp(r.top+1,h); }
        }
        s.region = Some(r);
    } else if let (Some(mark), Some(r)) = (&mut s.drawing, s.region) {
        let p = clamp_point(p, r);
        if mark.points.last().is_some_and(|v| v.x == p.x && v.y == p.y) { return; }
        if mark.tool != Tool::Pen && mark.points.len() > 1 { mark.points.pop(); }
        mark.points.push(p);
    }
}

unsafe fn up(s: &mut Session, p: POINT) {
    moved(s, p);
    if s.anchor.take().is_some() || s.adjusting.take().is_some() {
        if s.region.is_some_and(|r| r.right <= r.left || r.bottom <= r.top) {
            s.region = None;
        }
        let end = POINT { x: s.screen.x + p.x, y: s.screen.y + p.y };
        s.work_area = monitor_area(end, s.screen.x, s.screen.y, s.screen.width as i32, s.screen.height as i32);
    }
    if let Some(mark) = s.drawing.take() {
        if mark.points.len() > 1 || mark.tool == Tool::Pen || mark.tool == Tool::Blackout {
            s.undone.clear();
            s.marks.push(mark);
        }
    }
}

fn dib_info(w: u32, h: u32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { mem::zeroed() };
    info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w as i32;
    info.bmiHeader.biHeight = -(h as i32);
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    info
}

unsafe fn draw_mark(dc: HDC, mark: &Mark) {
    let start = mark.points[0];
    let end = *mark.points.last().unwrap_or(&start);
    let r = bounds(start, end);
    if mark.tool == Tool::Text {
        let text: Vec<u16> = mark.text.encode_utf16().collect();
        let previous = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = SetTextColor(dc, 0x003d45f5);
        TextOutW(dc, start.x, start.y, text.as_ptr(), text.len() as i32);
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
        SelectObject(dc, previous);
        return;
    }
    if mark.tool == Tool::Blackout {
        let area = RECT { right: r.right + 1, bottom: r.bottom + 1, ..r };
        FillRect(dc, &area, GetStockObject(BLACK_BRUSH) as HBRUSH);
        return;
    }
    let pen = CreatePen(PS_SOLID, 3, 0x003d45f5);
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let line = |a: POINT, b: POINT| {
        MoveToEx(dc, a.x, a.y, ptr::null_mut());
        LineTo(dc, b.x, b.y);
    };
    match mark.tool {
        Tool::Arrow => {
            line(start, end);
            let angle = ((end.y - start.y) as f64).atan2((end.x - start.x) as f64);
            let length = ((end.x - start.x) as f64).hypot((end.y - start.y) as f64).min(16.0);
            for side in [-0.48, 0.48] {
                line(end, POINT { x: end.x - (length * (angle + side).cos()).round() as i32,
                    y: end.y - (length * (angle + side).sin()).round() as i32 });
            }
        }
        Tool::Pen => {
            if mark.points.len() == 1 { line(start, POINT { x: start.x + 1, y: start.y }); }
            for pair in mark.points.windows(2) { line(pair[0], pair[1]); }
        }
        Tool::Line => line(start, end),
        Tool::Ellipse => { Ellipse(dc, r.left, r.top, r.right + 1, r.bottom + 1); }
        Tool::Box => { Rectangle(dc, r.left, r.top, r.right + 1, r.bottom + 1); }
        Tool::Blackout | Tool::Select | Tool::Text => {}
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen);
}

unsafe fn button(dc: HDC, bounds: RECT, label: &str, active: bool) {
    let bg = CreateSolidBrush(if active { 0x00845d17 } else { 0x00372f29 });
    FillRect(dc, &bounds, bg);
    DeleteObject(bg);
    let mut area = bounds;
    let label = wide(label);
    DrawTextW(dc, label.as_ptr(), -1, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
}

unsafe fn paint(dc: HDC, s: &Session) {
    let screen = &s.screen;
    let info = dib_info(screen.width, screen.height);
    let (w, h) = (screen.width as i32, screen.height as i32);
    StretchDIBits(dc, 0, 0, w, h, 0, 0, w, h, screen.bgra.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, 0x00ffffff);
    let previous_font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    if let Some(r) = s.region {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        for mark in s.marks.iter().chain(s.drawing.iter()) { draw_mark(dc, mark); }
        RestoreDC(dc, saved);
        let border = CreateSolidBrush(0x00ffe300);
        let outer = RECT { left: r.left - 2, top: r.top - 2, right: r.right + 2, bottom: r.bottom + 2 };
        FrameRect(dc, &outer, GetStockObject(BLACK_BRUSH) as HBRUSH);
        let inner = RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 };
        FrameRect(dc, &inner, border);
        DeleteObject(border);
        if s.anchor.is_none() && s.adjusting.is_none() {
            for (bounds, action, label) in toolbar(s, r) {
                button(dc, bounds, label, action == Action::Tool(s.tool));
            }
        }
    } else {
        let area = s.work_area;
        let scale = s.dpi as i32;
        let tip = RECT { left: area.left + 16, top: area.top + 16,
            right: area.left + 16 + 222 * scale / 96, bottom: area.top + 16 + 32 * scale / 96 };
        let hint = match s.mode {
            Mode::Capture => "拖动框选截图范围 · Esc 取消", Mode::Pin => "框选贴图范围 · Enter 贴图",
            Mode::Ocr => "框选文字 · Enter 复制识别结果", Mode::LongShot => "框选滚动区域 · Enter 长截图",
            Mode::Record => "框选录制区域 · Enter 录屏", Mode::QuickCapture => "框选截图范围 · 松手复制",
            Mode::Privacy => "框选截图范围 · Enter 手机/邮箱打码",
        };
        button(dc, tip, hint, false);
    }
    SelectObject(dc, previous_font);
}

fn absolute_region(s: &Session) -> Result<Rect, String> {
    let r = s.region.ok_or("请先框选截图范围。")?;
    Ok(Rect { left: r.left + s.screen.x, top: r.top + s.screen.y,
        right: r.right + s.screen.x, bottom: r.bottom + s.screen.y })
}

unsafe fn export(s: &Session, annotated: bool) -> Result<Frame, String> {
    let area = absolute_region(s)?;
    let r = s.region.unwrap();
    let mut frame = s.screen.crop(area).ok_or("无法裁切截图。")?;
    if !annotated || s.marks.is_empty() { return Ok(frame); }
    let dc = CreateCompatibleDC(ptr::null_mut());
    if dc.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
    let info = dib_info(frame.width, frame.height);
    let mut bits = ptr::null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bitmap.is_null() {
        let error = std::io::Error::last_os_error().to_string();
        DeleteDC(dc);
        return Err(error);
    }
    let previous = SelectObject(dc, bitmap);
    ptr::copy_nonoverlapping(frame.bgra.as_ptr(), bits.cast::<u8>(), frame.bgra.len());
    SetViewportOrgEx(dc, -r.left, -r.top, ptr::null_mut());
    for mark in &s.marks { draw_mark(dc, mark); }
    GdiFlush();
    ptr::copy_nonoverlapping(bits.cast::<u8>(), frame.bgra.as_mut_ptr(), frame.bgra.len());
    // GDI primitives may zero the unused byte in a 32-bit BI_RGB bitmap.
    for pixel in frame.bgra.chunks_exact_mut(4) { pixel[3] = 255; }
    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    Ok(frame)
}

enum Output { Region(Rect), Image(Frame) }

unsafe fn action(window: HWND, selected: Action) {
    match selected {
        Action::TextAt(x,y) => begin_text(window,POINT{x,y}),
        Action::Cancel => { DestroyWindow(window); }
        Action::Tool(tool) => { with_session(|s| s.tool = tool); }
        Action::Undo => { with_session(|s| { if let Some(last) = s.marks.pop() { s.undone.push(last); } }); }
        Action::Redo => { with_session(|s| { if let Some(next) = s.undone.pop() { s.marks.push(next); } }); }
        _ => {
            let frame = with_session(|s| {
                if s.busy || s.anchor.is_some() || s.adjusting.is_some() || s.drawing.is_some() || s.region.is_none() { return None; }
                s.busy = true;
                Some(match selected {
                    Action::Record => absolute_region(s).map(Output::Region),
                    _ => export(s, !matches!(selected, Action::LongShot(_))).map(Output::Image),
                })
            }).flatten();
            let Some(result) = frame else { return; };
            // File and OCR dialogs can pump more window messages.
            let hide = matches!(selected, Action::Pin | Action::LongShot(_) | Action::Record | Action::Privacy);
            if hide { ShowWindow(window, SW_HIDE); }
            let result = result.and_then(|output| match (selected, output) {
                (Action::Record, Output::Region(area)) => crate::recording::start(area, window),
                (Action::Save, Output::Image(frame)) => save_image(&frame, window),
                (Action::Copy, Output::Image(frame)) => copy_image(&frame, window).map(|()| true),
                (Action::Privacy, Output::Image(frame)) => crate::ocr::redact(&frame).and_then(|masked| crate::pin::show(&masked)).map(|()| true),
                (Action::Pin, Output::Image(frame)) => crate::pin::show(&frame).map(|()| true),
                (Action::Ocr, Output::Image(frame)) => crate::ocr::copy_text(&frame, window).map(|()| true),
                (Action::LongShot(horizontal), Output::Image(frame)) => crate::longshot::start(&frame, horizontal).map(|()| true),
                _ => unreachable!(),
            });
            with_session(|s| s.busy = false);
            if matches!(result, Ok(true)) { DestroyWindow(window); return; }
            if hide { ShowWindow(window, SW_SHOW); SetForegroundWindow(window); }
            if let Err(error) = result { report(window, &error); }
        }
    }
    InvalidateRect(window, ptr::null(), 0);
}

unsafe fn begin_text(window: HWND, p: POINT) {
    let Some(Some(r)) = with_session(|s| s.region) else { return; };
    let width = (r.right-r.left).min(240).max(1);
    let left = p.x.min(r.right-width);
    let control = CreateWindowExW(0, wide("EDIT").as_ptr(), ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32, left, p.y,
        width, 24, window, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
    if control.is_null() { report(window,"无法创建文字输入框。"); return; }
    SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
    with_session(|s| s.edit = Some((control,p)));
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(control);
}

unsafe fn finish_text(window: HWND, commit: bool) {
    let Some(Some((edit, p))) = with_session(|s| s.edit.take()) else { return; };
    if commit {
        let mut text = vec![0u16; GetWindowTextLengthW(edit) as usize+1];
        let length = GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32);
        if length > 0 {
            with_session(|s| {
                s.undone.clear();
                s.marks.push(Mark { tool: Tool::Text, points: vec![p], text: String::from_utf16_lossy(&text[..length as usize]) });
            });
        }
    }
    DestroyWindow(edit);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(window);
    InvalidateRect(window, ptr::null(), 0);
}

pub(super) unsafe fn edit_key(message: &MSG) -> bool {
    if message.message != WM_KEYDOWN || (message.wParam != VK_RETURN as usize && message.wParam != VK_ESCAPE as usize) {
        return false;
    }
    if with_session(|s| s.edit.is_some_and(|(hwnd,_)| hwnd == message.hwnd)) != Some(true) { return false; }
    // Plain Enter is reserved for IME composition in the text field.
    if message.wParam == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) >= 0 { return false; }
    finish_text(GetParent(message.hwnd), message.wParam == VK_RETURN as usize);
    true
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let point = || {
        let mut p = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
        let mut client = mem::zeroed();
        GetClientRect(window,&mut client);
        if (client.right > i16::MAX as i32 || client.bottom > i16::MAX as i32) && GetCursorPos(&mut p) != 0 {
            ScreenToClient(window,&mut p);
        }
        p
    };
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut paint_state = mem::zeroed();
            let dc = BeginPaint(window, &mut paint_state);
            with_session(|s| paint(dc, s));
            EndPaint(window, &paint_state);
        }
        WM_DISPLAYCHANGE => { DestroyWindow(window); }
        WM_LBUTTONDOWN => {
            finish_text(window,true);
            let mut capture = false;
            let selected = with_session(|s| {
                if s.busy { return None; }
                let act = down(s, point());
                capture = act.is_none();
                act
            }).flatten();
            if capture { SetCapture(window); }
            if let Some(a) = selected { action(window, a); }
            else { InvalidateRect(window, ptr::null(), 0); }
        }
        WM_MOUSEMOVE => {
            let changed = with_session(|s| {
                if s.anchor.is_none() && s.adjusting.is_none() && s.drawing.is_none() { return false; }
                moved(s, point()); true
            }).unwrap_or(false);
            if changed { InvalidateRect(window, ptr::null(), 0); }
        }
        WM_LBUTTONUP => {
            let changed = with_session(|s| {
                if s.anchor.is_none() && s.adjusting.is_none() && s.drawing.is_none() { return false; }
                up(s, point()); true
            }).unwrap_or(false);
            if changed {
                ReleaseCapture();
                if with_session(|s| matches!(s.mode,Mode::QuickCapture) && s.region.is_some()).unwrap_or(false) { action(window,Action::Copy); return 0; }
                InvalidateRect(window, ptr::null(), 0);
            }
        }
        WM_CAPTURECHANGED => {
            with_session(|s| {
                if s.anchor.take().is_some() { s.region = None; }
                s.adjusting = None;
                s.drawing = None;
            });
            InvalidateRect(window, ptr::null(), 0);
        }
        WM_KEYDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
            if with_session(|s| s.busy).unwrap_or(true) { return 0; }
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            let a = match msg {
                WM_LBUTTONDBLCLK => with_session(|s| s.mode.confirm()),
                WM_RBUTTONUP => Some(Action::Cancel),
                _ => match w as u16 {
                    VK_ESCAPE => Some(Action::Cancel),
                    VK_RETURN => with_session(|s| s.mode.confirm()),
                    0x43 if ctrl => Some(Action::Copy),
                    0x53 if ctrl => Some(Action::Save),
                    0x5a if ctrl && shift => Some(Action::Redo),
                    0x59 if ctrl => Some(Action::Redo),
                    0x5a if ctrl => Some(Action::Undo),
                    0x50 if shift => Some(Action::Pin),
                    0x41 if !ctrl && !shift => Some(Action::Tool(Tool::Arrow)),
                    0x50 if !ctrl && !shift => Some(Action::Tool(Tool::Pen)),
                    0x52 if !ctrl && !shift => Some(Action::Tool(Tool::Box)),
                    0x54 if !ctrl && !shift => Some(Action::Tool(Tool::Text)),
                    0x4c if !ctrl && !shift => Some(Action::Tool(Tool::Line)),
                    0x56 if !ctrl && !shift => Some(Action::Tool(Tool::Select)),
                    _ => None,
                },
            };
            if let Some(a) = a { action(window, a); }
        }
        WM_NCDESTROY => {
            SESSION.with(|cell| cell.replace(None));
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> Session {
        Session {
            screen: Frame { x: -100, y: -8, width: 8, height: 5, bgra: vec![255; 8*5*4] },
            region: Some(RECT { left: 2, top: 1, right: 7, bottom: 4 }),
            work_area: RECT { left: 0, top: 0, right: 800, bottom: 600 },
            anchor: None, adjusting: None, dpi: 96, tool: Tool::Select,
            marks: Vec::new(), undone: Vec::new(), drawing: None, busy: false, edit: None, mode: Mode::Capture,
        }
    }

    #[test]
    fn drag_reaches_last_pixel_and_toolbar_stays_in_monitor() {
        let mut s = selection();
        s.anchor = Some(POINT { x: 7, y: 4 });
        moved(&mut s, POINT { x: 0, y: 0 });
        let r = s.region.unwrap();
        assert_eq!((r.left,r.top,r.right,r.bottom),(0,0,8,5));
        s.work_area = RECT { left: 200, top: 100, right: 590, bottom: 400 };
        for (b,_,_) in toolbar(&s, r) {
            assert!(b.left >= 200 && b.top >= 100 && b.right <= 590 && b.bottom <= 400);
        }
    }

    #[test]
    fn manual_redaction_is_in_exported_pixels_and_never_in_raw_capture() {
        let mut s = selection();
        s.marks.push(Mark { tool: Tool::Blackout, points: vec![POINT {x:3,y:2}, POINT {x:4,y:2}], text:String::new() });
        let annotated = unsafe { export(&s,true) }.unwrap();
        assert_eq!((annotated.x, annotated.y),(-98,-7));
        let index = (annotated.width as usize+1)*4;
        assert_eq!(&annotated.bgra[index..index+8], &[0,0,0,255,0,0,0,255]);
        let raw = unsafe { export(&s,false) }.unwrap();
        assert!(raw.bgra.iter().all(|&v| v == 255));
    }
}
