use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem, ptr,
    rc::Rc,
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT,
        },
        WindowsAndMessaging::*,
    },
};

use super::{annotation_style::Style, report, wide};
use crate::capture::{copy_image, save_image, snapshot};
use crate::pixels::{Frame, Rect};

#[path = "draft.rs"]
mod draft;
#[path = "image_output.rs"]
mod image_output;
#[path = "selection_commands.rs"]
pub(super) mod selection_commands;
#[path = "selection_hover.rs"]
mod selection_hover;
const CLASS: &str = "TapSnap.Native.Selection";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Arrow,
    Line,
    Pen,
    Box,
    Ellipse,
    Text,
    Number,
    Highlight,
    Mosaic,
    Eraser,
    Polygon,
    Spotlight,
    Magnifier,
    PathTag,
    Watermark,
    Blackout,
}

impl Tool {
    fn setting_name(self) -> &'static str {
        match self {
            Self::Select => "Crop",
            Self::Arrow => "Arrow",
            Self::Box => "Rectangle",
            Self::Line => "Line",
            Self::Pen => "Pen",
            Self::Text => "Text",
            Self::Ellipse => "Ellipse",
            Self::Number => "Number",
            Self::Highlight => "Highlight",
            Self::Mosaic => "Mosaic",
            Self::Polygon => "Polygon",
            Self::Spotlight => "Spotlight",
            Self::Magnifier => "Magnifier",
            Self::Watermark => "Watermark",
            Self::PathTag => "PathTag",
            Self::Eraser => "Eraser",
            Self::Blackout => "Privacy",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Tool(Tool),
    More,
    Color,
    Size,
    SavePreset,
    WindowEditor,
    Fit,
    Zoom(bool),
    Print,
    Confirm,
    Undo,
    Redo,
    Copy,
    Save,
    ResizeExport,
    Combine,
    Pin,
    Ocr,
    QuickOcr,
    Translation,
    Barcodes,
    Table,
    Formula,
    LongShot(bool),
    Record,
    AiPrivacy(bool),
    Privacy,
    TextAt(i32, i32),
    Cancel,
}

const BUTTONS: &[(Action, &str)] = &[
    (Action::Tool(Tool::Arrow), "箭头"),
    (Action::Tool(Tool::Box), "矩形"),
    (Action::Tool(Tool::Ellipse), "椭圆"),
    (Action::Tool(Tool::Line), "直线"),
    (Action::Tool(Tool::Pen), "画笔"),
    (Action::Tool(Tool::Highlight), "荧光笔"),
    (Action::Tool(Tool::Text), "文字"),
    (Action::Tool(Tool::Mosaic), "马赛克"),
    (Action::Privacy, "隐私打码"),
    (Action::Undo, "撤销"),
    (Action::Pin, "贴图"),
    (Action::LongShot(false), "长截图"),
    (Action::LongShot(true), "横向长截"),
    (Action::Record, "录屏"),
    (Action::Ocr, "识字"),
    (Action::Translation, "翻译"),
    (Action::Copy, "复制"),
    (Action::Save, "保存"),
    (Action::More, "更多"),
    (Action::Cancel, "取消"),
    (Action::Confirm, "确认"),
];

fn action_icon(action: Action) -> crate::ui_d2d::ToolbarIcon {
    use crate::ui_d2d::ToolbarIcon;
    match action {
        Action::Tool(Tool::Select) => ToolbarIcon::Crop,
        Action::Tool(Tool::Arrow) => ToolbarIcon::Arrow,
        Action::Tool(Tool::Box) => ToolbarIcon::Box,
        Action::Tool(Tool::Ellipse) => ToolbarIcon::Ellipse,
        Action::Tool(Tool::Line) => ToolbarIcon::Line,
        Action::Tool(Tool::Pen) => ToolbarIcon::Pen,
        Action::Tool(Tool::Highlight) => ToolbarIcon::Highlight,
        Action::Tool(Tool::Text) => ToolbarIcon::Text,
        Action::Tool(Tool::Number) => ToolbarIcon::Number,
        Action::Tool(Tool::Polygon) => ToolbarIcon::Polygon,
        Action::Tool(Tool::Mosaic) => ToolbarIcon::Mosaic,
        Action::Tool(Tool::Blackout) => ToolbarIcon::Blackout,
        Action::Tool(Tool::Spotlight) => ToolbarIcon::Spotlight,
        Action::Tool(Tool::Eraser) => ToolbarIcon::Eraser,
        Action::Tool(Tool::Magnifier) => ToolbarIcon::Magnifier,
        Action::Tool(Tool::Watermark) => ToolbarIcon::Watermark,
        Action::Tool(Tool::PathTag) => ToolbarIcon::PathTag,
        Action::Undo => ToolbarIcon::Undo,
        Action::Redo => ToolbarIcon::Redo,
        Action::Copy => ToolbarIcon::Copy,
        Action::Save => ToolbarIcon::Save,
        Action::Print => ToolbarIcon::Print,
        Action::Pin => ToolbarIcon::Pin,
        Action::Ocr | Action::QuickOcr => ToolbarIcon::Ocr,
        Action::Translation => ToolbarIcon::Translate,
        Action::Barcodes => ToolbarIcon::Barcode,
        Action::Table => ToolbarIcon::Table,
        Action::Formula => ToolbarIcon::Formula,
        Action::Privacy | Action::AiPrivacy(_) => ToolbarIcon::Shield,
        Action::LongShot(false) => ToolbarIcon::LongShotV,
        Action::LongShot(true) => ToolbarIcon::LongShotH,
        Action::Record => ToolbarIcon::Record,
        Action::WindowEditor => ToolbarIcon::Edit,
        Action::Cancel => ToolbarIcon::Cancel,
        Action::Confirm => ToolbarIcon::Confirm,
        _ => ToolbarIcon::More,
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Capture,
    Pin,
    Ocr,
    QuickOcr,
    Translation,
    LongShot,
    Record,
    QuickCapture,
    Privacy,
    Window,
    Repeat,
    Monitor,
    MonitorOcr,
}

impl Mode {
    fn confirm(self) -> Action {
        match self {
            Self::Capture | Self::QuickCapture | Self::Window | Self::Repeat | Self::Monitor => {
                Action::Confirm
            }
            Self::Pin => Action::Pin,
            Self::Ocr | Self::MonitorOcr => Action::Ocr,
            Self::QuickOcr => Action::QuickOcr,
            Self::Translation => Action::Translation,
            Self::LongShot => Action::LongShot(false),
            Self::Record => Action::Record,
            Self::Privacy => Action::Privacy,
        }
    }
}

enum Edit {
    Pop(usize),
    Insert(usize, Mark),
}

#[derive(Clone)]
struct Mark {
    tool: Tool,
    points: Vec<POINT>,
    text: String,
    style: Style,
}

struct RenderCache {
    screen_dc: HDC,
    screen_bmp: HBITMAP,
    screen_old: HGDIOBJ,
    screen_ptr: usize,
    screen_size: (u32, u32),
    back_dc: HDC,
    back_bmp: HBITMAP,
    back_old: HGDIOBJ,
    back_size: (i32, i32),
}

impl Default for RenderCache {
    fn default() -> Self {
        Self {
            screen_dc: ptr::null_mut(),
            screen_bmp: ptr::null_mut(),
            screen_old: ptr::null_mut(),
            screen_ptr: 0,
            screen_size: (0, 0),
            back_dc: ptr::null_mut(),
            back_bmp: ptr::null_mut(),
            back_old: ptr::null_mut(),
            back_size: (0, 0),
        }
    }
}

impl RenderCache {
    unsafe fn clear_screen(&mut self) {
        if !self.screen_dc.is_null() {
            if !self.screen_old.is_null() {
                SelectObject(self.screen_dc, self.screen_old);
                self.screen_old = ptr::null_mut();
            }
            if !self.screen_bmp.is_null() {
                DeleteObject(self.screen_bmp);
                self.screen_bmp = ptr::null_mut();
            }
            DeleteDC(self.screen_dc);
            self.screen_dc = ptr::null_mut();
        }
        self.screen_ptr = 0;
        self.screen_size = (0, 0);
    }

    unsafe fn clear_back(&mut self) {
        if !self.back_dc.is_null() {
            if !self.back_old.is_null() {
                SelectObject(self.back_dc, self.back_old);
                self.back_old = ptr::null_mut();
            }
            if !self.back_bmp.is_null() {
                DeleteObject(self.back_bmp);
                self.back_bmp = ptr::null_mut();
            }
            DeleteDC(self.back_dc);
            self.back_dc = ptr::null_mut();
        }
        self.back_size = (0, 0);
    }

    unsafe fn ensure_screen(&mut self, reference_dc: HDC, screen: &Rc<Frame>) -> HDC {
        let ptr_key = Rc::as_ptr(screen) as usize;
        let size = (screen.width, screen.height);
        if !self.screen_dc.is_null() && self.screen_ptr == ptr_key && self.screen_size == size {
            return self.screen_dc;
        }
        self.clear_screen();
        let (w, h) = (screen.width as i32, screen.height as i32);
        if w <= 0 || h <= 0 {
            return ptr::null_mut();
        }
        let dc = CreateCompatibleDC(reference_dc);
        if dc.is_null() {
            return ptr::null_mut();
        }
        let bmp = CreateCompatibleBitmap(reference_dc, w, h);
        if bmp.is_null() {
            DeleteDC(dc);
            return ptr::null_mut();
        }
        let old = SelectObject(dc, bmp);
        if old.is_null() {
            DeleteObject(bmp);
            DeleteDC(dc);
            return ptr::null_mut();
        }
        let info = dib_info(screen.width, screen.height);
        StretchDIBits(
            dc,
            0,
            0,
            w,
            h,
            0,
            0,
            w,
            h,
            screen.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        self.screen_dc = dc;
        self.screen_bmp = bmp;
        self.screen_old = old;
        self.screen_ptr = ptr_key;
        self.screen_size = size;
        dc
    }

    unsafe fn ensure_back(&mut self, reference_dc: HDC, w: i32, h: i32) -> HDC {
        if w <= 0 || h <= 0 {
            return ptr::null_mut();
        }
        if !self.back_dc.is_null() && self.back_size == (w, h) {
            return self.back_dc;
        }
        self.clear_back();
        let dc = CreateCompatibleDC(reference_dc);
        if dc.is_null() {
            return ptr::null_mut();
        }
        let bmp = CreateCompatibleBitmap(reference_dc, w, h);
        if bmp.is_null() {
            DeleteDC(dc);
            return ptr::null_mut();
        }
        let old = SelectObject(dc, bmp);
        if old.is_null() {
            DeleteObject(bmp);
            DeleteDC(dc);
            return ptr::null_mut();
        }
        self.back_dc = dc;
        self.back_bmp = bmp;
        self.back_old = old;
        self.back_size = (w, h);
        dc
    }
}

impl Drop for RenderCache {
    fn drop(&mut self) {
        unsafe {
            self.clear_back();
            self.clear_screen();
        }
    }
}

struct Session {
    commands: selection_commands::Preferences,
    assist: selection_hover::Assist,
    screen: Rc<Frame>,
    draft: draft::Ticket,
    // All geometry below is in physical pixels relative to the virtual screen.
    region: Option<RECT>,
    anchor: Option<POINT>,
    adjusting: Option<(POINT, RECT, u8)>,
    work_area: RECT,
    dpi: u32,
    tool: Tool,
    marks: Vec<Mark>,
    drawing: Option<Mark>,
    polygon: Vec<POINT>,
    hover: Option<POINT>,
    toolbar_hover: Option<Action>,
    border_style: u8,
    aurora_phase: f32,
    undo: Vec<Edit>,
    undone: Vec<Edit>,
    style: Style,
    busy: bool,
    edit: Option<(HWND, POINT)>,
    mode: Mode,
    preset: Option<super::presets::Preset>,
    source_name: String,
    from_desktop: bool,
    view: Option<super::editor_view::View>,
    render_cache: RenderCache,
}

thread_local! {
    static LAST_SELECTION: Cell<Option<Rect>> = const { Cell::new(None) };
    static SESSIONS: RefCell<HashMap<usize,Rc<RefCell<Session>>>> = RefCell::new(HashMap::new());
}

fn with_session<T>(window: HWND, act: impl FnOnce(&mut Session) -> T) -> Option<T> {
    let session = SESSIONS.with(|all| all.borrow().get(&(window as usize)).cloned())?;
    let mut state = session.try_borrow_mut().ok()?;
    let result = act(&mut state);
    Some(result)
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

pub(super) unsafe fn open(mode: Mode, foreground: HWND) -> Result<(), String> {
    open_with(mode, foreground, None, None)
}

pub(super) unsafe fn open_preset(preset: super::presets::Preset) -> Result<(), String> {
    open_with(Mode::Capture, GetForegroundWindow(), Some(preset), None)
}

pub(super) unsafe fn open_image(image: Frame) -> Result<(), String> {
    let width = i32::try_from(image.width).ok().filter(|n| *n > 0);
    let height = i32::try_from(image.height).ok().filter(|n| *n > 0);
    if width.is_none()
        || height.is_none()
        || Frame::byte_len(image.width, image.height) != Some(image.bgra.len())
    {
        return Err("图片尺寸无效。".into());
    }
    open_with(
        Mode::Capture,
        GetForegroundWindow(),
        None,
        Some((draft::Document::image(image), None)),
    )
}

pub(super) fn has_recent() -> bool {
    draft::available()
}

pub(super) unsafe fn open_recent() -> Result<(), String> {
    if let Some(window) = draft::active() {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
        return Ok(());
    }
    let (id, document) = draft::recent().ok_or("还没有可编辑的最近截图。")?;
    let automatic = crate::ocr::preferences()?["ScanAutomatically"] == true;
    open_with(
        Mode::Capture,
        GetForegroundWindow(),
        None,
        Some((document, Some(id))),
    )?;
    if automatic {
        if let Some(window) = draft::active() {
            with_session(window, |s| s.draft.protect());
        }
    }
    Ok(())
}

unsafe fn open_with(
    mode: Mode,
    foreground: HWND,
    preset: Option<super::presets::Preset>,
    image: Option<(draft::Document, Option<u64>)>,
) -> Result<(), String> {
    let name = wide(CLASS);
    let current = SESSIONS
        .with(|sessions| {
            sessions.borrow().iter().find_map(|(&id, s)| {
                s.try_borrow()
                    .ok()
                    .and_then(|s| s.view.is_none().then_some(id as HWND))
            })
        })
        .unwrap_or(ptr::null_mut());
    if !current.is_null() {
        SetForegroundWindow(current);
        if image.is_some() {
            return Err("请先完成或关闭当前图片编辑。".into());
        }
        return Ok(());
    }
    if matches!(mode, Mode::Window) && image.is_none() {
        let tray = FindWindowW(wide("TapSnap.Native.Tray").as_ptr(), ptr::null());
        let captured = crate::graphics_capture::window(foreground)?;
        let area = Rect {
            left: captured.x,
            top: captured.y,
            right: captured.x + captured.width as i32,
            bottom: captured.y + captured.height as i32,
        };
        let options = super::floating::config().map_err(|e| e.to_string())?;
        let settings = crate::ocr::preferences()?;
        let id = draft::begin();
        let reviewed = if settings["ScanAutomatically"] == true {
            crate::review::review(captured, settings, tray, false)?
        } else {
            Some(captured)
        };
        let Some(frame) = reviewed else {
            return Ok(());
        };
        let mut document = draft::Document::image(frame);
        document.source_name = Some(super::presets::app_name(foreground));
        let frame = &*document.screen;
        draft::save(id, document.clone());
        match options["AppSnapshotOutput"]
            .as_str()
            .unwrap_or("Copy")
            .to_ascii_lowercase()
            .as_str()
        {
            "pin" => crate::pin::show(frame)?,
            "edit" => open_with(Mode::Capture, foreground, None, Some((document, Some(id))))?,
            "save" => super::presets::save_configured(
                frame,
                None,
                &super::presets::app_name(foreground),
                &options,
            )?,
            _ => copy_image(frame, tray)?,
        }
        LAST_SELECTION.with(|last| last.set(Some(area)));
        return Ok(());
    }
    let editing = image.is_some();
    let (document, restored) = match image {
        Some(input) => input,
        None => (draft::Document::image(snapshot()?), None),
    };
    let screen = document.screen;
    let (x, y, width, height) = (
        screen.x,
        screen.y,
        screen.width as i32,
        screen.height as i32,
    );
    let mut cursor: POINT = mem::zeroed();
    GetCursorPos(&mut cursor);
    let work_area = monitor_area(cursor, x, y, width, height);
    let bounds = match mode {
        Mode::Monitor | Mode::MonitorOcr => {
            let mut info: MONITORINFO = mem::zeroed();
            info.cbSize = mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let b = info.rcMonitor;
            Some(Rect {
                left: b.left,
                top: b.top,
                right: b.right,
                bottom: b.bottom,
            })
        }
        Mode::Repeat => Some(
            LAST_SELECTION
                .with(Cell::get)
                .ok_or("本次运行还没有截过区域。")?,
        ),
        _ => preset.as_ref().and_then(|p| p.region).filter(|b| {
            let area = RECT {
                left: b.left,
                top: b.top,
                right: b.right,
                bottom: b.bottom,
            };
            let monitor = MonitorFromRect(&area, MONITOR_DEFAULTTONULL);
            if monitor.is_null()
                || b.left < x
                || b.top < y
                || i64::from(b.right) > i64::from(x) + i64::from(width)
                || i64::from(b.bottom) > i64::from(y) + i64::from(height)
            {
                return false;
            }
            if let Some(name) = preset.as_ref().and_then(|p| p.monitor.as_deref()) {
                let mut info: MONITORINFOEXW = mem::zeroed();
                info.monitorInfo.cbSize = mem::size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0 {
                    return false;
                }
                let len = info
                    .szDevice
                    .iter()
                    .position(|&u| u == 0)
                    .unwrap_or(info.szDevice.len());
                return name.eq_ignore_ascii_case(&String::from_utf16_lossy(&info.szDevice[..len]));
            }
            true
        }),
    };
    if bounds.is_none() && preset.as_ref().is_some_and(|p| p.region.is_some()) {
        report(
            ptr::null_mut(),
            "预设所在屏幕或区域已变动，请在当前屏幕重新框选。",
        );
    }
    let bounds = if editing {
        Some(Rect {
            left: x,
            top: y,
            right: x.checked_add(width).ok_or("图片坐标越界。")?,
            bottom: y.checked_add(height).ok_or("图片坐标越界。")?,
        })
    } else {
        bounds
    };
    let region = document.crop.or_else(|| {
        bounds.map(|b| RECT {
            left: (b.left - x).clamp(0, width),
            top: (b.top - y).clamp(0, height),
            right: (b.right - x).clamp(0, width),
            bottom: (b.bottom - y).clamp(0, height),
        })
    });
    if region.is_some_and(|r| r.right <= r.left || r.bottom <= r.top) {
        return Err("选区位于当前显示器范围之外。".into());
    }
    let title = preset
        .as_ref()
        .map(|p| format!("TapSnap 截图 · {}", p.name))
        .unwrap_or_else(|| "TapSnap 截图".into());
    let s = Session {
        commands: selection_commands::Preferences::read(
            &super::floating::config().unwrap_or_default(),
        ),
        assist: if editing {
            selection_hover::Assist::default()
        } else {
            selection_hover::Assist::capture(&screen, cursor)
        },
        screen,
        draft: draft::Ticket::new(document.captured_at),
        region,
        anchor: None,
        adjusting: None,
        work_area,
        dpi: 96,
        undo: (0..document.marks.len()).map(Edit::Pop).collect(),
        marks: document.marks,
        style: Style::default(),
        undone: Vec::new(),
        drawing: None,
        polygon: Vec::new(),
        hover: None,
        toolbar_hover: None,
        border_style: super::floating::config()
            .ok()
            .and_then(|v| v["SelectionBorderStyle"].as_u64())
            .unwrap_or(0) as u8,
        aurora_phase: 0.0,
        tool: Tool::Select,
        busy: false,
        edit: None,
        mode,
        preset,
        source_name: document
            .source_name
            .unwrap_or_else(|| super::presets::app_name(foreground)),
        from_desktop: !editing,
        view: editing.then(super::editor_view::View::new),
        render_cache: RenderCache::default(),
    };
    let mut pending = Some(s);
    let window = CreateWindowExW(
        if editing {
            0
        } else {
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW
        },
        name.as_ptr(),
        wide(if editing {
            "TapSnap 图片编辑 · 滚轮缩放 / 中键平移"
        } else {
            &title
        })
        .as_ptr(),
        if editing {
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN
        } else {
            WS_POPUP
        },
        if editing { CW_USEDEFAULT } else { x },
        if editing { CW_USEDEFAULT } else { y },
        if editing { 900 } else { width },
        if editing { 660 } else { height },
        ptr::null_mut(),
        ptr::null_mut(),
        GetModuleHandleW(ptr::null()),
        (&mut pending as *mut Option<Session>).cast(),
    );
    if window.is_null() {
        let error = std::io::Error::last_os_error().to_string();
        return Err(error);
    }
    if with_session(window, |s| !editing && s.border_style % 7 == 1) == Some(true) {
        SetTimer(window, 77, 45, None);
    }
    if editing {
        crate::ui_theme::style_window(
            window,
            crate::ui_theme::CornerStyle::Round,
            crate::ui_theme::Backdrop::None,
        );
    }
    with_session(window, |s| {
        s.dpi = GetDpiForWindow(window).max(96);
        if let Some(v) = s.view.as_mut() {
            let mut client: RECT = mem::zeroed();
            if GetClientRect(window, &mut client) != 0 && client.right > 0 && client.bottom > 0 {
                v.resize(client, s.screen.width, s.screen.height);
            }
        }
        if let Some(id) = restored {
            s.draft.id = draft::activate(id, window);
        }
    });
    ShowWindow(window, SW_SHOW);
    UpdateWindow(window);
    SetForegroundWindow(window);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(window);
    if matches!(mode, Mode::MonitorOcr) {
        action(window, Action::Ocr);
    }
    Ok(())
}

unsafe fn monitor_area(point: POINT, x: i32, y: i32, width: i32, height: i32) -> RECT {
    let mut info: MONITORINFO = mem::zeroed();
    info.cbSize = mem::size_of::<MONITORINFO>() as u32;
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    if GetMonitorInfoW(monitor, &mut info) != 0 {
        return RECT {
            left: info.rcWork.left - x,
            top: info.rcWork.top - y,
            right: info.rcWork.right - x,
            bottom: info.rcWork.bottom - y,
        };
    }
    RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    }
}

fn bounds(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}

fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.y >= r.top && p.x < r.right && p.y < r.bottom
}

fn clamp_point(p: POINT, r: RECT) -> POINT {
    POINT {
        x: p.x.clamp(r.left, r.right - 1),
        y: p.y.clamp(r.top, r.bottom - 1),
    }
}

fn reload_commands() {
    if let Ok(data) = super::floating::config() {
        SESSIONS.with(|sessions| {
            for (&hwnd, session) in sessions.borrow().iter() {
                if let Ok(mut state) = session.try_borrow_mut() {
                    state.commands = selection_commands::Preferences::read(&data);
                    unsafe {
                        InvalidateRect(hwnd as HWND, ptr::null(), 0);
                    }
                }
            }
        });
    }
}

fn custom_buttons(s: &Session) -> Option<&[(Action, &'static str)]> {
    if s.view.is_none()
        && s.preset.is_none()
        && matches!(s.mode, Mode::Capture | Mode::Repeat | Mode::Monitor)
    {
        s.commands.pinned.as_deref()
    } else {
        None
    }
}

fn toolbar(s: &Session, region: RECT) -> Vec<(RECT, Action, &'static str)> {
    let scale = |v: i32| v * s.dpi as i32 / 96;
    let area = s.view.map(|v| v.client).unwrap_or(s.work_area);
    let available = (area.right - area.left).max(1);
    let height = scale(32).max(1);
    let mut next_x = 0;
    let mut row = 0;
    let mut widest = 0;
    let button_width = |_label: &str| scale(32).clamp(1, available);
    let mut customized = Vec::new();
    let items = if let Some(chosen) = custom_buttons(s) {
        let fixed = [
            (Action::More, "更多"),
            (Action::Cancel, "取消"),
            (Action::Confirm, "确认"),
        ];
        let mut room = available
            - fixed
                .iter()
                .map(|(_, label)| button_width(label))
                .sum::<i32>();
        for &(a, label) in chosen {
            room -= button_width(label);
            if room < 0 {
                break;
            }
            customized.push((a, label));
        }
        customized.extend(fixed);
        customized.as_slice()
    } else {
        BUTTONS
    };
    let mut buttons = Vec::with_capacity(items.len());
    for &(action, label) in items {
        if s.view.is_some() && matches!(action, Action::Record | Action::LongShot(_)) {
            continue;
        }
        let width = button_width(label);
        if next_x > 0 && next_x + width > available {
            row += 1;
            next_x = 0;
        }
        buttons.push((
            RECT {
                left: next_x,
                top: row * height,
                right: next_x + width,
                bottom: (row + 1) * height,
            },
            action,
            label,
        ));
        next_x += width;
        widest = widest.max(next_x);
    }
    let left = if s.view.is_some() {
        0
    } else {
        region
            .left
            .clamp(area.left, (area.right - widest).max(area.left))
    };
    let below = region.bottom + scale(6);
    let total_height = (row + 1) * height;
    let top = if s.view.is_some() {
        0
    } else if below + total_height <= area.bottom {
        below.max(area.top)
    } else if region.top - scale(6) - total_height >= area.top {
        region.top - scale(6) - total_height
    } else {
        (region.bottom - scale(10) - total_height)
            .clamp(area.top, (area.bottom - total_height).max(area.top))
    };
    for (bounds, _, _) in &mut buttons {
        bounds.left += left;
        bounds.right += left;
        bounds.top += top;
        bounds.bottom += top;
    }
    buttons
}

unsafe fn down(s: &mut Session, client: POINT) -> Option<Action> {
    let p = s.view.map(|v| v.image(client)).unwrap_or(client);
    if let Some(r) = s.region {
        if let Some((_, action, _)) = toolbar(s, r)
            .into_iter()
            .find(|(b, _, _)| inside(*b, client))
        {
            return Some(action);
        }
        if s.tool == Tool::Select && GetKeyState(VK_SHIFT as i32) >= 0 {
            let grip = (5 * s.dpi / 96) as i32;
            let around = RECT {
                left: r.left - grip,
                top: r.top - grip,
                right: r.right + grip,
                bottom: r.bottom + grip,
            };
            if inside(around, p) {
                let mut edges = 0;
                if (p.x - r.left).abs() <= grip {
                    edges |= 1;
                } else if (p.x - r.right).abs() <= grip {
                    edges |= 2;
                }
                if (p.y - r.top).abs() <= grip {
                    edges |= 4;
                } else if (p.y - r.bottom).abs() <= grip {
                    edges |= 8;
                }
                s.adjusting = Some((p, r, edges));
                return None;
            }
        }
        if inside(r, p) && !(s.tool == Tool::Select && GetKeyState(VK_SHIFT as i32) < 0) {
            if matches!(s.tool, Tool::Text | Tool::Watermark) {
                return Some(Action::TextAt(p.x, p.y));
            }
            if s.tool == Tool::Polygon {
                if !s
                    .polygon
                    .last()
                    .is_some_and(|last| last.x == p.x && last.y == p.y)
                {
                    s.polygon.push(p);
                }
                s.hover = Some(p);
                return None;
            }
            if s.tool == Tool::Eraser {
                if let Some(i) = s.marks.iter().rposition(|m| hit(m, p)) {
                    let removed = s.marks.remove(i);
                    s.undo.push(Edit::Insert(i, removed));
                    s.undone.clear();
                }
                return None;
            }
            let text = if s.tool == Tool::Number {
                (s.marks.iter().filter(|m| m.tool == Tool::Number).count() + 1).to_string()
            } else {
                String::new()
            };
            s.drawing = Some(Mark {
                tool: s.tool,
                points: vec![p],
                text,
                style: s.style,
            });
            return None;
        }
    }
    if s.view.is_some()
        && (p.x < 0 || p.y < 0 || p.x >= s.screen.width as i32 || p.y >= s.screen.height as i32)
    {
        return None;
    }
    if s.view.is_none() && s.region.is_none() {
        s.assist.update(&s.screen, p);
        s.assist.pressed = s.assist.selected();
    } else {
        s.assist.pressed = None;
    }
    s.region = None;
    s.polygon.clear();
    s.hover = None;
    if s.view.is_none() {
        s.marks.clear();
        s.undone.clear();
        s.undo.clear();
    }
    s.drawing = None;
    s.anchor = Some(p);
    None
}

fn moved(s: &mut Session, p: POINT) {
    if let Some(anchor) = s.anchor {
        s.assist.point = Some(p);
        if (anchor.x - p.x).abs() >= 4 || (anchor.y - p.y).abs() >= 4 {
            s.assist.pressed = None;
        }
        let end = POINT {
            x: p.x.clamp(0, s.screen.width as i32),
            y: p.y.clamp(0, s.screen.height as i32),
        };
        let mut r = bounds(anchor, end);
        if anchor.x != end.x && anchor.y != end.y {
            if r.right == s.screen.width as i32 - 1 {
                r.right += 1;
            }
            if r.bottom == s.screen.height as i32 - 1 {
                r.bottom += 1;
            }
        }
        s.region = Some(r);
    } else if let Some((start, mut r, edges)) = s.adjusting {
        let (dx, dy) = (p.x - start.x, p.y - start.y);
        let (w, h) = (s.screen.width as i32, s.screen.height as i32);
        if edges == 0 {
            let dx = dx.clamp(-r.left, w - r.right);
            let dy = dy.clamp(-r.top, h - r.bottom);
            r.left += dx;
            r.right += dx;
            r.top += dy;
            r.bottom += dy;
        } else {
            if edges & 1 != 0 {
                r.left = (r.left + dx).clamp(0, r.right - 1);
            }
            if edges & 2 != 0 {
                r.right = (r.right + dx).clamp(r.left + 1, w);
            }
            if edges & 4 != 0 {
                r.top = (r.top + dy).clamp(0, r.bottom - 1);
            }
            if edges & 8 != 0 {
                r.bottom = (r.bottom + dy).clamp(r.top + 1, h);
            }
        }
        s.region = Some(r);
    } else if let (Some(mark), Some(r)) = (&mut s.drawing, s.region) {
        let p = clamp_point(p, r);
        if mark.points.last().is_some_and(|v| v.x == p.x && v.y == p.y) {
            return;
        }
        if !matches!(mark.tool, Tool::Pen | Tool::Highlight | Tool::PathTag)
            && mark.points.len() > 1
        {
            mark.points.pop();
        }
        mark.points.push(p);
    }
}

unsafe fn up(s: &mut Session, p: POINT) {
    moved(s, p);
    if s.anchor.is_some() {
        if let Some(snapped) = s.assist.pressed.take() {
            s.region = Some(snapped);
        }
    }
    if s.anchor.take().is_some() || s.adjusting.take().is_some() {
        if s.region
            .is_some_and(|r| r.right <= r.left || r.bottom <= r.top)
        {
            s.region = None;
        }
        let end = POINT {
            x: s.screen.x + p.x,
            y: s.screen.y + p.y,
        };
        s.work_area = monitor_area(
            end,
            s.screen.x,
            s.screen.y,
            s.screen.width as i32,
            s.screen.height as i32,
        );
    }
    if let Some(mark) = s.drawing.take() {
        if mark.points.len() > 1 || matches!(mark.tool, Tool::Pen | Tool::Blackout | Tool::Number) {
            s.add(mark);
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

impl Session {
    fn finish_polygon(&mut self) {
        let points = mem::take(&mut self.polygon);
        self.hover = None;
        if points.len() >= 3 {
            self.add(Mark {
                tool: Tool::Polygon,
                points,
                style: self.style,
                text: String::new(),
            });
        }
    }
    fn add(&mut self, mark: Mark) {
        self.draft.added(&mark);
        self.undo.push(Edit::Pop(self.marks.len()));
        self.undone.clear();
        self.marks.push(mark);
    }

    fn apply(&mut self, edit: Edit) -> Edit {
        match edit {
            Edit::Pop(i) => Edit::Insert(i, self.marks.remove(i)),
            Edit::Insert(i, m) => {
                self.marks.insert(i, m);
                Edit::Pop(i)
            }
        }
    }
}

fn hit(mark: &Mark, p: POINT) -> bool {
    let first = mark.points[0];
    let end = *mark.points.last().unwrap_or(&first);
    let pad = mark.style.width + 5;
    if mark.tool == Tool::Number {
        return (p.x - first.x).abs() <= 14 && (p.y - first.y).abs() <= 14;
    }
    if matches!(mark.tool, Tool::Text | Tool::Watermark) {
        return inside(
            RECT {
                left: first.x,
                top: first.y,
                right: first.x + mark.text.chars().count() as i32 * mark.style.font_size,
                bottom: first.y + mark.style.font_size + 4,
            },
            p,
        );
    }
    if matches!(
        mark.tool,
        Tool::Pen | Tool::Line | Tool::Highlight | Tool::Arrow | Tool::PathTag | Tool::Polygon
    ) {
        return mark.points.windows(2).any(|v| {
            let dx = f64::from(v[1].x - v[0].x);
            let dy = f64::from(v[1].y - v[0].y);
            let sx = f64::from(p.x - v[0].x);
            let sy = f64::from(p.y - v[0].y);
            let t = ((dx * sx + dy * sy) / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
            (sx - t * dx).hypot(sy - t * dy) <= f64::from(pad)
        }) || (mark.points.len() == 1
            && (p.x - first.x).abs() <= pad
            && (p.y - first.y).abs() <= pad);
    }
    let b = bounds(first, end);
    inside(
        RECT {
            left: b.left - pad,
            top: b.top - pad,
            right: b.right + pad + 1,
            bottom: b.bottom + pad + 1,
        },
        p,
    )
}

unsafe fn options(window: HWND) {
    let choices = [
        (Action::Tool(Tool::Ellipse), "椭圆"),
        (Action::Tool(Tool::Mosaic), "马赛克"),
        (Action::Tool(Tool::Highlight), "荧光笔"),
        (Action::Tool(Tool::Number), "序号"),
        (Action::Tool(Tool::Eraser), "删除标注"),
        (Action::Tool(Tool::Polygon), "多边形，双击完成"),
        (Action::Tool(Tool::Spotlight), "聚光灯"),
        (Action::Tool(Tool::Magnifier), "放大镜"),
        (Action::Tool(Tool::Watermark), "文字水印"),
        (Action::Tool(Tool::PathTag), "路径标签"),
        (Action::Color, "标注颜色…"),
        (Action::Size, "粗细 / 大小…"),
        (Action::Redo, "重做"),
        (Action::SavePreset, "将选区保存为预设…"),
        (Action::WindowEditor, "在窗口编辑选区"),
        (Action::Fit, "使图片适应窗口"),
        (Action::Zoom(true), "放大画布"),
        (Action::Zoom(false), "缩小画布"),
        (Action::Print, "打印…"),
        (Action::ResizeExport, "按尺寸导出图片…"),
        (Action::Combine, "拼接两张图片…"),
        (Action::Barcodes, "二维码 / 条码"),
        (Action::Table, "表格识别（CSV）"),
        (Action::Formula, "公式识别（LaTeX）"),
        (Action::AiPrivacy(false), "AI 隐私补查（文本）…"),
        (Action::AiPrivacy(true), "AI 隐私补查（图片）…"),
        (Action::Translation, "截图翻译"),
    ];
    let Some((choices, labels)) = with_session(window, |s| {
        let editing = s.view.is_some();
        let visible = s
            .region
            .map(|r| {
                toolbar(s, r)
                    .into_iter()
                    .map(|(_, a, _)| a)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut rest = if custom_buttons(s).is_some() {
            s.commands.more(&visible)
        } else {
            Vec::new()
        };
        for entry in choices.into_iter().filter(|(a, _)| match a {
            Action::WindowEditor | Action::SavePreset => !editing,
            Action::Zoom(_) | Action::Fit | Action::ResizeExport | Action::Combine => editing,
            _ => true,
        }) {
            if !visible.contains(&entry.0) && !rest.iter().any(|item| item.0 == entry.0) {
                rest.push(entry);
            }
        }
        let labels: Vec<_> = rest
            .iter()
            .map(|&(a, title)| {
                let binding = match (editing, a) {
                    (false, Action::Privacy) => s.commands.hint(Action::Tool(Tool::Blackout)),
                    (false, Action::Tool(Tool::Blackout)) => None,
                    _ => s.commands.hint(a),
                };
                if let Some((mods, key)) = binding {
                    format!("{title}\t{}", super::shortcut_label(mods, key))
                } else {
                    title.to_owned()
                }
            })
            .collect();
        (rest, labels)
    }) else {
        return;
    };
    if let Some(i) = popup(window, &labels) {
        action(window, choices[i].0);
    }
}

unsafe fn popup(window: HWND, labels: &[String]) -> Option<usize> {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return None;
    }
    for (i, label) in labels.iter().enumerate() {
        AppendMenuW(menu, MF_STRING, i + 1, wide(label).as_ptr());
    }
    let mut point = mem::zeroed();
    GetCursorPos(&mut point);
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        window,
        ptr::null(),
    );
    DestroyMenu(menu);
    (id as usize).checked_sub(1).filter(|&i| i < labels.len())
}

unsafe fn change_style(window: HWND, selected: Action) {
    let Some((tool, mut style)) = with_session(window, |s| (s.tool, s.style)) else {
        return;
    };
    if matches!(tool, Tool::Select | Tool::Eraser | Tool::Blackout) {
        report(window, "先选择要调节的标注工具。");
        return;
    }
    if selected == Action::Color {
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        let mut colors = [0x00ffffff; 16];
        let mut chooser: CHOOSECOLORW = mem::zeroed();
        chooser.lStructSize = mem::size_of::<CHOOSECOLORW>() as u32;
        chooser.hwndOwner = window;
        chooser.rgbResult = style.color;
        chooser.lpCustColors = colors.as_mut_ptr();
        chooser.Flags = CC_FULLOPEN | CC_RGBINIT;
        if ChooseColorW(&mut chooser) == 0 {
            return;
        }
        style.color = chooser.rgbResult;
    } else {
        let sizes: &[i32] = if matches!(tool, Tool::Text | Tool::Watermark) {
            &[14, 18, 22, 28, 36, 48, 72]
        } else if tool == Tool::Mosaic {
            &[4, 8, 12, 16, 24, 32]
        } else {
            &[1, 2, 3, 5, 8, 12, 18, 24]
        };
        let labels: Vec<_> = sizes.iter().map(|size| format!("{size} px")).collect();
        let Some(i) = popup(window, &labels) else {
            return;
        };
        if matches!(tool, Tool::Text | Tool::Watermark) {
            style.font_size = sizes[i];
        } else if tool == Tool::Mosaic {
            style.block = sizes[i];
        } else {
            style.width = sizes[i];
        }
    }
    with_session(window, |s| s.style = style);
    if let Err(e) = style.save(tool.setting_name()) {
        report(window, &e);
    }
}

unsafe fn mosaic(dc: HDC, r: RECT, block: i32) {
    let (w, h) = (r.right - r.left + 1, r.bottom - r.top + 1);
    let (sw, sh) = ((w + block - 1) / block, (h + block - 1) / block);
    let small = CreateCompatibleDC(dc);
    if small.is_null() {
        return;
    }
    let bmp = CreateCompatibleBitmap(dc, sw, sh);
    if !bmp.is_null() {
        let old = SelectObject(small, bmp);
        SetStretchBltMode(small, COLORONCOLOR);
        if StretchBlt(small, 0, 0, sw, sh, dc, r.left, r.top, w, h, SRCCOPY) != 0 {
            let mode = SetStretchBltMode(dc, COLORONCOLOR);
            StretchBlt(dc, r.left, r.top, w, h, small, 0, 0, sw, sh, SRCCOPY);
            SetStretchBltMode(dc, mode);
        }
        SelectObject(small, old);
        DeleteObject(bmp);
    }
    DeleteDC(small);
}

pub(crate) unsafe fn draw_recording_ink(dc: HDC, tool: &str, points: &[POINT], text: &str) {
    if points.is_empty() {
        return;
    }
    let tool = match tool {
        "Arrow" => Tool::Arrow,
        "Ellipse" => Tool::Ellipse,
        "Text" => Tool::Text,
        "Pen" => Tool::Pen,
        "Line" => Tool::Line,
        _ => return,
    };
    let mut style = Style::load(tool.setting_name());
    style.color = 0xffffff;
    draw_mark(
        dc,
        &Mark {
            tool,
            points: points.to_vec(),
            text: text.into(),
            style,
        },
    );
}

fn vector_kind(tool: Tool) -> Option<crate::ui_d2d::VectorMarkKind> {
    use crate::ui_d2d::VectorMarkKind;
    match tool {
        Tool::Arrow => Some(VectorMarkKind::Arrow),
        Tool::Line => Some(VectorMarkKind::Line),
        Tool::Pen => Some(VectorMarkKind::Pen),
        Tool::Highlight => Some(VectorMarkKind::Highlight),
        Tool::Box => Some(VectorMarkKind::Box),
        Tool::Ellipse => Some(VectorMarkKind::Ellipse),
        Tool::Polygon => Some(VectorMarkKind::Polygon),
        Tool::Number => Some(VectorMarkKind::Number),
        Tool::Text => Some(VectorMarkKind::Text),
        Tool::Watermark => Some(VectorMarkKind::Watermark),
        Tool::PathTag => Some(VectorMarkKind::PathTag),
        Tool::Blackout
        | Tool::Select
        | Tool::Mosaic
        | Tool::Eraser
        | Tool::Spotlight
        | Tool::Magnifier => None,
    }
}

unsafe fn draw_mark_with_d2d(
    dc: HDC,
    canvas: RECT,
    offset_x: f32,
    offset_y: f32,
    mark: &Mark,
) {
    if let Some(kind) = vector_kind(mark.tool) {
        if crate::ui_d2d::draw_vector_mark(
            dc,
            canvas,
            offset_x,
            offset_y,
            kind,
            &mark.points,
            &mark.text,
            mark.style.color,
            mark.style.width,
            mark.style.font_size,
        ) {
            return;
        }
    }
    draw_mark(dc, mark);
}

unsafe fn draw_mark(dc: HDC, mark: &Mark) {
    let start = mark.points[0];
    let end = *mark.points.last().unwrap_or(&start);
    let r = bounds(start, end);
    if mark.tool == Tool::Magnifier {
        super::annotation_effects::magnify(dc, r, mark.style.color);
        return;
    }
    if mark.tool == Tool::Spotlight {
        super::annotation_effects::spotlight(dc, r);
        return;
    }
    if mark.tool == Tool::Mosaic {
        mosaic(dc, r, mark.style.block);
        return;
    }
    if mark.tool == Tool::Number {
        let size = (mark.style.font_size / 2 + 4).max(10);
        let area = RECT {
            left: start.x - size,
            top: start.y - size,
            right: start.x + size,
            bottom: start.y + size,
        };
        let bg = CreateSolidBrush(mark.style.color);
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let previous = SelectObject(dc, bg);
        Ellipse(dc, area.left, area.top, area.right, area.bottom);
        SelectObject(dc, previous);
        SelectObject(dc, pen);
        DeleteObject(bg);
        let color = SetTextColor(dc, 0xffffff);
        let mode = SetBkMode(dc, TRANSPARENT as i32);
        let mut label_rect = area;
        DrawTextW(
            dc,
            wide(&mark.text).as_ptr(),
            -1,
            &mut label_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SetBkMode(dc, mode);
        SetTextColor(dc, color);
        return;
    }
    if matches!(mark.tool, Tool::Text | Tool::Watermark) {
        let text: Vec<u16> = mark.text.encode_utf16().collect();
        let angle = if mark.tool == Tool::Watermark { 200 } else { 0 };
        let font = CreateFontW(
            -mark.style.font_size,
            0,
            angle,
            angle,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let previous = SelectObject(
            dc,
            if font.is_null() {
                GetStockObject(DEFAULT_GUI_FONT)
            } else {
                font
            },
        );
        let old_mode = SetBkMode(dc, TRANSPARENT as i32);
        let old_color = SetTextColor(dc, mark.style.color);
        TextOutW(dc, start.x, start.y, text.as_ptr(), text.len() as i32);
        SetTextColor(dc, old_color);
        SetBkMode(dc, old_mode);
        SelectObject(dc, previous);
        if !font.is_null() {
            DeleteObject(font);
        }
        return;
    }
    if mark.tool == Tool::Blackout {
        let area = RECT {
            right: r.right + 1,
            bottom: r.bottom + 1,
            ..r
        };
        FillRect(dc, &area, GetStockObject(BLACK_BRUSH) as HBRUSH);
        return;
    }
    let highlighting = mark.tool == Tool::Highlight;
    let rop = if highlighting {
        Some(SetROP2(dc, R2_MASKPEN))
    } else {
        None
    };
    let (width, color) = if highlighting {
        (mark.style.width * 4, mark.style.color)
    } else {
        (mark.style.width, mark.style.color)
    };
    let pen = CreatePen(PS_SOLID, width, color);
    let old_pen = SelectObject(dc, pen);
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let line = |a: POINT, b: POINT| {
        MoveToEx(dc, a.x, a.y, ptr::null_mut());
        LineTo(dc, b.x, b.y);
    };
    match mark.tool {
        Tool::Arrow | Tool::PathTag => {
            for pair in mark.points.windows(2) {
                line(pair[0], pair[1]);
            }
            let start = mark
                .points
                .get(mark.points.len().saturating_sub(2))
                .copied()
                .unwrap_or(start);
            let angle = ((end.y - start.y) as f64).atan2((end.x - start.x) as f64);
            let length = ((end.x - start.x) as f64)
                .hypot((end.y - start.y) as f64)
                .min(16.0);
            for side in [-0.48, 0.48] {
                line(
                    end,
                    POINT {
                        x: end.x - (length * (angle + side).cos()).round() as i32,
                        y: end.y - (length * (angle + side).sin()).round() as i32,
                    },
                );
            }
        }
        Tool::Pen | Tool::Highlight => {
            if mark.points.len() == 1 {
                line(
                    start,
                    POINT {
                        x: start.x + 1,
                        y: start.y,
                    },
                );
            }
            for pair in mark.points.windows(2) {
                line(pair[0], pair[1]);
            }
        }
        Tool::Polygon => {
            if mark.points.len() >= 3 {
                Polygon(dc, mark.points.as_ptr(), mark.points.len() as i32);
            }
        }
        Tool::Line => line(start, end),
        Tool::Ellipse => {
            Ellipse(dc, r.left, r.top, r.right + 1, r.bottom + 1);
        }
        Tool::Box => {
            Rectangle(dc, r.left, r.top, r.right + 1, r.bottom + 1);
        }
        Tool::Blackout
        | Tool::Select
        | Tool::Text
        | Tool::Number
        | Tool::Mosaic
        | Tool::Eraser
        | Tool::Spotlight
        | Tool::Magnifier
        | Tool::Watermark => {}
    }
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen);
    if let Some(mode) = rop {
        SetROP2(dc, mode);
    }
}

unsafe fn button(dc: HDC, bounds: RECT, label: &str, active: bool) {
    let bg = CreateSolidBrush(if active { 0x00845d17 } else { 0x00372f29 });
    FillRect(dc, &bounds, bg);
    DeleteObject(bg);
    let mut area = bounds;
    let label = wide(label);
    DrawTextW(
        dc,
        label.as_ptr(),
        -1,
        &mut area,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn paint_double_buffered(paint_dc: HDC, client: RECT, dirty: RECT, s: &mut Session) {
    let cw = (client.right - client.left).max(0);
    let ch = (client.bottom - client.top).max(0);
    if cw == 0 || ch == 0 {
        return;
    }
    let screen_dc = s.render_cache.ensure_screen(paint_dc, &s.screen);
    let back_dc = s.render_cache.ensure_back(paint_dc, cw, ch);
    if back_dc.is_null() {
        paint(paint_dc, s, screen_dc, client);
        return;
    }
    paint(back_dc, s, screen_dc, client);
    let bx = dirty.left.clamp(client.left, client.right);
    let by = dirty.top.clamp(client.top, client.bottom);
    let br = dirty.right.clamp(bx, client.right);
    let bb = dirty.bottom.clamp(by, client.bottom);
    let (bw, bh) = if br > bx && bb > by {
        (br - bx, bb - by)
    } else {
        (cw, ch)
    };
    BitBlt(
        paint_dc,
        if br > bx && bb > by { bx } else { 0 },
        if br > bx && bb > by { by } else { 0 },
        bw,
        bh,
        back_dc,
        if br > bx && bb > by { bx } else { 0 },
        if br > bx && bb > by { by } else { 0 },
        SRCCOPY,
    );
}

unsafe fn paint(dc: HDC, s: &Session, cached_screen_dc: HDC, client: RECT) {
    let state = SaveDC(dc);
    if let Some(view) = s.view {
        let bg = CreateSolidBrush(0x00242424);
        FillRect(dc, &client, bg);
        DeleteObject(bg);
        view.prepare(dc);
    }
    let screen = &s.screen;
    let (w, h) = (screen.width as i32, screen.height as i32);
    if !cached_screen_dc.is_null() {
        BitBlt(dc, 0, 0, w, h, cached_screen_dc, 0, 0, SRCCOPY);
    } else {
        let info = dib_info(screen.width, screen.height);
        StretchDIBits(
            dc,
            0,
            0,
            w,
            h,
            0,
            0,
            w,
            h,
            screen.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, 0x00ffffff);
    let previous_font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    let canvas_rect = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let preview = if s.region.is_none() && s.anchor.is_none() {
        s.assist.selected()
    } else {
        None
    };
    if let Some(r) = s.region.or(preview) {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        for mark in s.marks.iter().chain(s.drawing.iter()) {
            if s.view.is_none() {
                draw_mark_with_d2d(dc, r, 0.0, 0.0, mark);
            } else {
                draw_mark(dc, mark);
            }
        }
        if !s.polygon.is_empty() {
            let pen = CreatePen(PS_SOLID, s.style.width, s.style.color);
            let old = SelectObject(dc, pen);
            MoveToEx(dc, s.polygon[0].x, s.polygon[0].y, ptr::null_mut());
            for &p in s.polygon.iter().skip(1).chain(s.hover.iter()) {
                LineTo(dc, p.x, p.y);
            }
            SelectObject(dc, old);
            DeleteObject(pen);
        }
        RestoreDC(dc, saved);
        let dim = SaveDC(dc);
        ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
        super::annotation_effects::shade(dc, 85);
        RestoreDC(dc, dim);
        let drawn_d2d = s.view.is_none()
            && crate::ui_d2d::draw_selection_border(
                dc,
                canvas_rect,
                r,
                s.dpi,
                preview.is_none() && s.anchor.is_none(),
                s.border_style,
                s.aurora_phase,
            );
        if !drawn_d2d {
            let border = CreateSolidBrush(0x00ff840a);
            let outer = RECT {
                left: r.left - 2,
                top: r.top - 2,
                right: r.right + 2,
                bottom: r.bottom + 2,
            };
            FrameRect(dc, &outer, GetStockObject(BLACK_BRUSH) as HBRUSH);
            let inner = RECT {
                left: r.left - 1,
                top: r.top - 1,
                right: r.right + 1,
                bottom: r.bottom + 1,
            };
            FrameRect(dc, &inner, border);
            DeleteObject(border);
        }
        s.assist.label(dc, r, s.work_area, s.dpi, preview.is_some());
    } else {
        let area = s.work_area;
        let scale = s.dpi as i32;
        let tip = RECT {
            left: area.left + 16,
            top: area.top + 16,
            right: area.left + 16 + 240 * scale / 96,
            bottom: area.top + 16 + 34 * scale / 96,
        };
        let hint = match s.mode {
            Mode::Capture | Mode::Window | Mode::Repeat | Mode::Monitor => {
                "拖动框选截图范围 · Esc 取消"
            }
            Mode::Pin => "框选贴图范围 · Enter 贴图",
            Mode::Ocr | Mode::MonitorOcr => "框选文字 · Enter 查看识别结果",
            Mode::QuickOcr => "框选文字 · 松手复制识别结果",
            Mode::Translation => "框选要翻译的文字 · 松手翻译",
            Mode::LongShot => "框选滚动区域 · Enter 长截图",
            Mode::Record => "框选录制区域 · Enter 录屏",
            Mode::QuickCapture => "框选截图范围 · 松手复制",
            Mode::Privacy => "框选截图范围 · Enter 隐私打码",
        };
        if !crate::ui_d2d::draw_pill(dc, canvas_rect, tip, hint, s.dpi, false) {
            button(dc, tip, hint, false);
        }
    }
    if s.region.is_none() || s.anchor.is_some() {
        s.assist.magnify(dc, screen, s.work_area, s.dpi);
    }
    SelectObject(dc, previous_font);
    RestoreDC(dc, state);
    if let Some(r) = s
        .region
        .filter(|_| s.anchor.is_none() && s.adjusting.is_none())
    {
        let client_bounds = s.view.map_or(canvas_rect, |v| v.client);
        let raw_items = toolbar(s, r);
        let d2d_items: Vec<(RECT, crate::ui_d2d::ToolbarIcon, &str, bool, bool)> = raw_items
            .iter()
            .map(|&(bounds, action, label)| {
                (
                    bounds,
                    action_icon(action),
                    label,
                    action == Action::Tool(s.tool),
                    s.toolbar_hover == Some(action),
                )
            })
            .collect();
        if !crate::ui_d2d::draw_capsule_toolbar(dc, client_bounds, &d2d_items, s.dpi) {
            let ui = SaveDC(dc);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            for (bounds, action, label) in raw_items {
                button(dc, bounds, label, action == Action::Tool(s.tool));
            }
            RestoreDC(dc, ui);
        }
    }
}

fn absolute_region(s: &Session) -> Result<Rect, String> {
    let r = s.region.ok_or("请先框选截图范围。")?;
    Ok(Rect {
        left: r.left + s.screen.x,
        top: r.top + s.screen.y,
        right: r.right + s.screen.x,
        bottom: r.bottom + s.screen.y,
    })
}

unsafe fn export(s: &Session, annotated: bool) -> Result<Frame, String> {
    let area = absolute_region(s)?;
    let r = s.region.unwrap();
    let mut frame = s.screen.crop(area).ok_or("无法裁切截图。")?;
    if !annotated || s.marks.is_empty() {
        return Ok(frame);
    }
    let dc = CreateCompatibleDC(ptr::null_mut());
    if dc.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let info = dib_info(frame.width, frame.height);
    let mut bits = ptr::null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bitmap.is_null() || bits.is_null() {
        let error = std::io::Error::last_os_error().to_string();
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        return Err(error);
    }
    let previous = SelectObject(dc, bitmap);
    if previous.is_null() {
        let error = std::io::Error::last_os_error().to_string();
        DeleteObject(bitmap);
        DeleteDC(dc);
        return Err(error);
    }
    // GDI leaves the high byte untouched on unpainted pixels, and clears it
    // for solid primitives. A sentinel distinguishes black ink on transparent black.
    for (dst, src) in std::slice::from_raw_parts_mut(bits.cast::<u8>(), frame.bgra.len())
        .chunks_exact_mut(4)
        .zip(frame.bgra.chunks_exact(4))
    {
        dst.copy_from_slice(&[src[0], src[1], src[2], 255]);
    }
    let export_canvas = RECT {
        left: 0,
        top: 0,
        right: frame.width as i32,
        bottom: frame.height as i32,
    };
    for mark in &s.marks {
        let drawn_d2d = vector_kind(mark.tool).is_some_and(|kind| {
            crate::ui_d2d::draw_vector_mark(
                dc,
                export_canvas,
                r.left as f32,
                r.top as f32,
                kind,
                &mark.points,
                &mark.text,
                mark.style.color,
                mark.style.width,
                mark.style.font_size,
            )
        });
        if !drawn_d2d {
            SetViewportOrgEx(dc, -r.left, -r.top, ptr::null_mut());
            draw_mark(dc, mark);
            SetViewportOrgEx(dc, 0, 0, ptr::null_mut());
        }
    }
    GdiFlush();
    let rendered = std::slice::from_raw_parts(bits.cast::<u8>(), frame.bgra.len());
    for (pixel, drawn) in frame.bgra.chunks_exact_mut(4).zip(rendered.chunks_exact(4)) {
        if drawn[3] != 255 || pixel[..3] != drawn[..3] {
            pixel.copy_from_slice(&[drawn[0], drawn[1], drawn[2], 255]);
        }
    }
    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    Ok(frame)
}

enum Output {
    Region(Rect),
    Image(Frame),
}

unsafe fn action(window: HWND, selected: Action) {
    with_session(window, |s| s.finish_polygon());
    match selected {
        Action::Fit | Action::Zoom(_) => {
            with_session(window, |s| {
                if let Some(v) = s.view.as_mut() {
                    if let Action::Zoom(zoom_in) = selected {
                        let center = POINT {
                            x: v.client.right / 2,
                            y: v.client.bottom / 2,
                        };
                        v.zoom(center, if zoom_in { 1.2 } else { 1. / 1.2 });
                    } else {
                        v.reset(s.screen.width, s.screen.height);
                    }
                }
            });
        }
        Action::WindowEditor => {
            if with_session(window, |s| s.view.is_some()) != Some(false) {
                return;
            }
            let automatic = match crate::ocr::preferences() {
                Ok(settings) => settings["ScanAutomatically"] == true,
                Err(error) => {
                    report(window, &error);
                    return;
                }
            };
            let result = with_session(window, |s| -> Result<(), String> {
                let r = s.region.ok_or("请先框选要编辑的区域。")?;
                s.screen = Rc::new(s.screen.crop(absolute_region(s)?).ok_or("无法裁切选区。")?);
                let shift = |mark: &mut Mark| mark.translate(-r.left, -r.top);
                s.marks.iter_mut().for_each(shift);
                for edit in s.undo.iter_mut().chain(s.undone.iter_mut()) {
                    if let Edit::Insert(_, m) = edit {
                        shift(m);
                    }
                }
                s.region = Some(RECT {
                    left: 0,
                    top: 0,
                    right: s.screen.width as i32,
                    bottom: s.screen.height as i32,
                });
                s.view = Some(super::editor_view::View::new());
                draft::prepare(s, window, automatic)
            });
            if let Some(Err(error)) = result {
                report(window, &error);
                return;
            }
            SetWindowLongPtrW(window, GWL_EXSTYLE, WS_EX_APPWINDOW as isize);
            SetWindowLongPtrW(
                window,
                GWL_STYLE,
                (WS_VISIBLE | WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN) as isize,
            );
            SetWindowTextW(
                window,
                wide("TapSnap 图片编辑 · 滚轮缩放 / 中键平移").as_ptr(),
            );
            let mut cursor: POINT = mem::zeroed();
            GetCursorPos(&mut cursor);
            let area = monitor_area(
                cursor,
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            );
            let margin = 16;
            SetWindowPos(
                window,
                HWND_NOTOPMOST,
                area.left + margin,
                area.top + margin,
                (area.right - area.left - 2 * margin).clamp(1, 900),
                (area.bottom - area.top - 2 * margin).clamp(1, 660),
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
        }
        Action::SavePreset => {
            if let Some(Ok(area)) = with_session(window, |s| absolute_region(s)) {
                let tray = FindWindowW(wide("TapSnap.Native.Tray").as_ptr(), ptr::null());
                match super::presets::show(tray, Some(area)) {
                    Ok(()) => {
                        DestroyWindow(window);
                        return;
                    }
                    Err(e) => report(window, &e),
                }
            }
        }
        Action::TextAt(x, y) => begin_text(window, POINT { x, y }),
        Action::Cancel => {
            finish_text(window, true);
            DestroyWindow(window);
        }
        Action::More => options(window),
        Action::Color | Action::Size => change_style(window, selected),
        Action::Tool(tool) => {
            let style = Style::load(tool.setting_name());
            with_session(window, |s| {
                s.tool = tool;
                s.style = style;
            });
        }
        Action::Undo => {
            with_session(window, |s| {
                if let Some(edit) = s.undo.pop() {
                    let next = s.apply(edit);
                    s.undone.push(next);
                }
            });
        }
        Action::Redo => {
            with_session(window, |s| {
                if let Some(edit) = s.undone.pop() {
                    let next = s.apply(edit);
                    s.undo.push(next);
                }
            });
        }
        _ => {
            let frame = with_session(window, |s| {
                if s.busy
                    || s.anchor.is_some()
                    || s.adjusting.is_some()
                    || s.drawing.is_some()
                    || s.region.is_none()
                {
                    return None;
                }
                s.busy = true;
                Some(match selected {
                    Action::Record => absolute_region(s).map(Output::Region),
                    _ => export(s, !matches!(selected, Action::LongShot(_))).map(Output::Image),
                })
            })
            .flatten();
            let Some(result) = frame else {
                return;
            };
            // File and OCR dialogs can pump more window messages.
            let hide = matches!(
                selected,
                Action::Pin
                    | Action::LongShot(_)
                    | Action::Record
                    | Action::Privacy
                    | Action::AiPrivacy(_)
            );
            if hide {
                ShowWindow(window, SW_HIDE);
            }
            let result = result.and_then(|output| {
                let output = match output {
                    Output::Image(frame)
                        if matches!(
                            selected,
                            Action::Confirm
                                | Action::ResizeExport
                                | Action::Print
                                | Action::Copy
                                | Action::Pin
                                | Action::Save
                                | Action::Ocr
                                | Action::QuickOcr
                                | Action::Barcodes
                                | Action::Table
                                | Action::Formula
                                | Action::Translation
                        ) =>
                    {
                        let settings = crate::ocr::preferences()?;
                        let automatic = settings["ScanAutomatically"] == true;
                        with_session(window, |s| draft::prepare(s, window, automatic))
                            .transpose()?;
                        let approved = if automatic {
                            crate::review::review(frame, settings, window, false)?
                        } else {
                            Some(frame)
                        };
                        let Some(approved) = approved else {
                            return Ok(false);
                        };
                        with_session(window, |s| draft::approved(s, &approved, automatic));
                        Output::Image(approved)
                    }
                    Output::Image(frame)
                        if matches!(selected, Action::Privacy | Action::AiPrivacy(_)) =>
                    {
                        with_session(window, |s| draft::prepare(s, window, true)).transpose()?;
                        Output::Image(frame)
                    }
                    other => other,
                };
                match (selected, output) {
                    (Action::Record, Output::Region(area)) => crate::recording::start(area, window),
                    (Action::ResizeExport | Action::Combine, Output::Image(frame)) => {
                        let format = with_session(window, |s| {
                            s.preset.as_ref().and_then(|p| p.format.clone())
                        })
                        .flatten();
                        image_output::show(window, frame, selected == Action::Combine, format)
                            .map(|()| false)
                    }
                    (Action::Print, Output::Image(frame)) => {
                        crate::capture::print_image(window, &frame)
                    }
                    (Action::Save, Output::Image(frame)) => save_image(&frame, window),
                    (Action::Confirm, Output::Image(frame)) => {
                        let (preset, source) =
                            with_session(window, |s| (s.preset.clone(), s.source_name.clone()))
                                .unwrap_or_default();
                        super::presets::confirm(&frame, window, preset.as_ref(), &source)
                    }
                    (Action::Copy, Output::Image(frame)) => {
                        copy_image(&frame, window).map(|()| true)
                    }
                    (Action::AiPrivacy(image), Output::Image(frame)) => {
                        match crate::privacy::ai::review(frame, window, image)? {
                            Some(masked) => {
                                with_session(window, |s| draft::approved(s, &masked, true));
                                crate::pin::show(&masked).map(|()| true)
                            }
                            None => Ok(false),
                        }
                    }
                    (Action::Privacy, Output::Image(frame)) => {
                        match crate::ocr::redact(frame, window)? {
                            Some(masked) => {
                                with_session(window, |s| draft::approved(s, &masked, true));
                                crate::pin::show(&masked).map(|()| true)
                            }
                            None => Ok(false),
                        }
                    }
                    (Action::Pin, Output::Image(frame)) => crate::pin::show(&frame).map(|()| true),
                    (Action::Translation, Output::Image(frame)) => {
                        super::quick_translate::show(frame).map(|()| true)
                    }
                    (
                        Action::QuickOcr
                        | Action::Ocr
                        | Action::Table
                        | Action::Barcodes
                        | Action::Formula,
                        Output::Image(frame),
                    ) => {
                        use super::text_reader::{start, Task};
                        let task = match selected {
                            Action::QuickOcr => Task::QuickText,
                            Action::Ocr => Task::Text,
                            Action::Table => Task::Table,
                            Action::Barcodes => Task::Barcode,
                            Action::Formula => Task::Formula,
                            _ => unreachable!(),
                        };
                        start(task, frame).map(|()| true)
                    }
                    (Action::LongShot(horizontal), Output::Image(frame)) => {
                        crate::longshot::start(&frame, horizontal).map(|()| true)
                    }
                    _ => unreachable!(),
                }
            });
            with_session(window, |s| s.busy = false);
            if matches!(result, Ok(true)) {
                if let Some(Some(Ok(r))) =
                    with_session(window, |s| s.from_desktop.then(|| absolute_region(s)))
                {
                    LAST_SELECTION.with(|last| last.set(Some(r)));
                }
                DestroyWindow(window);
                return;
            }
            if hide {
                ShowWindow(window, SW_SHOW);
                SetForegroundWindow(window);
            }
            if let Err(error) = result {
                report(window, &error);
            }
        }
    }
    InvalidateRect(window, ptr::null(), 0);
}

unsafe fn begin_text(window: HWND, p: POINT) {
    if with_session(window, |s| s.region.is_some()) != Some(true) {
        return;
    }
    let pos = with_session(window, |s| s.view.map(|v| v.device(p)).unwrap_or(p)).unwrap_or(p);
    let mut client = mem::zeroed();
    GetClientRect(window, &mut client);
    let width = (client.right - client.left).min(240).max(1);
    let left = pos.x.clamp(0, (client.right - width).max(0));
    let control = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32,
        left,
        pos.y,
        width,
        24,
        window,
        ptr::null_mut(),
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    );
    if control.is_null() {
        report(window, "无法创建文字输入框。");
        return;
    }
    SendMessageW(
        control,
        WM_SETFONT,
        GetStockObject(DEFAULT_GUI_FONT) as usize,
        1,
    );
    with_session(window, |s| s.edit = Some((control, p)));
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(control);
}

unsafe fn finish_text(window: HWND, commit: bool) {
    let Some(Some((edit, p))) = with_session(window, |s| s.edit.take()) else {
        return;
    };
    if commit {
        let mut text = vec![0u16; (GetWindowTextLengthW(edit) as usize).min(65_535) + 1];
        let length = GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32);
        if length > 0 {
            with_session(window, |s| {
                s.add(Mark {
                    tool: s.tool,
                    points: vec![p],
                    style: s.style,
                    text: String::from_utf16_lossy(&text[..length as usize]),
                });
            });
        }
    }
    DestroyWindow(edit);
    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(window);
    InvalidateRect(window, ptr::null(), 0);
}

pub(super) unsafe fn edit_key(message: &MSG) -> bool {
    if message.message != WM_KEYDOWN
        || (message.wParam != VK_RETURN as usize && message.wParam != VK_ESCAPE as usize)
    {
        return false;
    }
    let window = GetParent(message.hwnd);
    if with_session(window, |s| {
        s.edit.is_some_and(|(hwnd, _)| hwnd == message.hwnd)
    }) != Some(true)
    {
        return false;
    }
    // Plain Enter is reserved for IME composition in the text field.
    if message.wParam == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) >= 0 {
        return false;
    }
    finish_text(
        GetParent(message.hwnd),
        message.wParam == VK_RETURN as usize,
    );
    true
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let point = || {
        let mut p = POINT {
            x: l as i16 as i32,
            y: (l >> 16) as i16 as i32,
        };
        let mut client = mem::zeroed();
        GetClientRect(window, &mut client);
        if (client.right > i16::MAX as i32 || client.bottom > i16::MAX as i32)
            && GetCursorPos(&mut p) != 0
        {
            ScreenToClient(window, &mut p);
        }
        p
    };
    match msg {
        WM_NCCREATE => {
            let create = &*(l as *const CREATESTRUCTW);
            let Some(pending) = create.lpCreateParams.cast::<Option<Session>>().as_mut() else {
                return 0;
            };
            let Some(state) = pending.take() else {
                return 0;
            };
            SESSIONS.with(|map| {
                map.borrow_mut()
                    .insert(window as usize, Rc::new(RefCell::new(state)))
            });
            return DefWindowProcW(window, msg, w, l);
        }
        WM_ERASEBKGND => return 1,
        WM_TIMER if w == 77 => {
            let needs_redraw = with_session(window, |s| {
                s.aurora_phase = (s.aurora_phase + 0.14) % (std::f32::consts::TAU);
                s.region.is_some() || s.assist.selected().is_some()
            }) == Some(true);
            if needs_redraw {
                InvalidateRect(window, ptr::null(), 0);
            }
        }
        WM_PAINT => {
            let mut paint_state = mem::zeroed();
            let dc = BeginPaint(window, &mut paint_state);
            let mut client = mem::zeroed();
            GetClientRect(window, &mut client);
            with_session(window, |s| {
                paint_double_buffered(dc, client, paint_state.rcPaint, s);
            });
            EndPaint(window, &paint_state);
        }
        WM_DISPLAYCHANGE => {
            if with_session(window, |s| s.view.is_none()) == Some(true) {
                DestroyWindow(window);
            }
        }
        WM_SIZE => {
            let mut client = mem::zeroed();
            GetClientRect(window, &mut client);
            with_session(window, |s| {
                if let Some(v) = s.view.as_mut() {
                    v.resize(client, s.screen.width, s.screen.height);
                }
            });
            InvalidateRect(window, ptr::null(), 0);
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ScreenToClient(window, &mut p);
            let steps = ((w >> 16) as i16) as f64 / 120.;
            with_session(window, |s| {
                if let Some(v) = s.view.as_mut() {
                    v.zoom(p, 1.2f64.powf(steps));
                } else if s.region.is_none() && s.anchor.is_none() {
                    s.assist.update(&s.screen, p);
                    s.assist
                        .wheel((w >> 16) as i16, GetKeyState(VK_CONTROL as i32) < 0);
                }
            });
            InvalidateRect(window, ptr::null(), 0);
        }
        WM_MBUTTONDOWN => {
            if with_session(window, |s| {
                s.view.as_mut().map(|v| v.pan_begin(point())).is_some()
            }) == Some(true)
            {
                SetCapture(window);
            }
        }
        WM_MBUTTONUP => {
            if with_session(window, |s| {
                s.view.as_mut().is_some_and(|v| v.drag.take().is_some())
            }) == Some(true)
            {
                ReleaseCapture();
            }
        }
        WM_LBUTTONDOWN => {
            finish_text(window, true);
            let mut capture = false;
            let selected = with_session(window, |s| {
                if s.busy {
                    return None;
                }
                let act = down(s, point());
                capture = act.is_none()
                    && (s.anchor.is_some() || s.adjusting.is_some() || s.drawing.is_some());
                act
            })
            .flatten();
            if capture {
                SetCapture(window);
            }
            if let Some(a) = selected {
                action(window, a);
            } else {
                InvalidateRect(window, ptr::null(), 0);
            }
        }
        WM_MOUSEMOVE => {
            let mut dirty = None;
            let changed = with_session(window, |s| {
                let raw = point();
                if let Some(v) = s.view.as_mut().filter(|v| v.drag.is_some()) {
                    v.pan(raw);
                    return true;
                }
                let p = s.view.map(|v| v.image(raw)).unwrap_or(raw);
                if !s.polygon.is_empty() {
                    s.hover = s.region.map(|r| clamp_point(p, r));
                    return true;
                }
                if s.anchor.is_none() && s.adjusting.is_none() && s.drawing.is_none() {
                    if s.region.is_none() && s.view.is_none() {
                        let previous = s.assist.selected();
                        let old_lens = s.assist.lens_bounds(s.work_area, s.dpi);
                        s.assist.update(&s.screen, p);
                        s.work_area = monitor_area(
                            POINT {
                                x: p.x + s.screen.x,
                                y: p.y + s.screen.y,
                            },
                            s.screen.x,
                            s.screen.y,
                            s.screen.width as i32,
                            s.screen.height as i32,
                        );
                        let same = match (previous, s.assist.selected()) {
                            (Some(a), Some(b)) => {
                                a.left == b.left
                                    && a.top == b.top
                                    && a.right == b.right
                                    && a.bottom == b.bottom
                            }
                            (None, None) => true,
                            _ => false,
                        };
                        if same {
                            if let (Some(old), Some(new)) =
                                (old_lens, s.assist.lens_bounds(s.work_area, s.dpi))
                            {
                                dirty = Some(RECT {
                                    left: old.left.min(new.left),
                                    top: old.top.min(new.top),
                                    right: old.right.max(new.right),
                                    bottom: old.bottom.max(new.bottom),
                                });
                            } else {
                                return false;
                            }
                        }
                        return true;
                    }
                    if let Some(r) = s.region {
                        let hovered = toolbar(s, r)
                            .into_iter()
                            .find(|(b, _, _)| inside(*b, raw))
                            .map(|(_, a, _)| a);
                        if hovered != s.toolbar_hover {
                            s.toolbar_hover = hovered;
                            return true;
                        }
                    }
                    return false;
                }
                moved(s, p);
                true
            })
            .unwrap_or(false);
            if changed {
                InvalidateRect(window, dirty.as_ref().map_or(ptr::null(), |r| r), 0);
            }
        }
        WM_LBUTTONUP => {
            let changed = with_session(window, |s| {
                if s.anchor.is_none() && s.adjusting.is_none() && s.drawing.is_none() {
                    return false;
                }
                let p = point();
                up(s, s.view.map(|v| v.image(p)).unwrap_or(p));
                true
            })
            .unwrap_or(false);
            if changed {
                ReleaseCapture();
                let quick = with_session(window, |s| {
                    (s.region.is_some()
                        && matches!(
                            s.mode,
                            Mode::QuickCapture | Mode::QuickOcr | Mode::Translation
                        ))
                    .then(|| s.mode.confirm())
                })
                .flatten();
                if let Some(selected) = quick {
                    action(window, selected);
                    return 0;
                }
                InvalidateRect(window, ptr::null(), 0);
            }
        }
        WM_CAPTURECHANGED => {
            with_session(window, |s| {
                if let Some(v) = s.view.as_mut() {
                    v.drag = None;
                }
                if s.anchor.take().is_some() {
                    s.region = None;
                }
                s.adjusting = None;
                s.drawing = None;
            });
            InvalidateRect(window, ptr::null(), 0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
            if with_session(window, |s| s.busy).unwrap_or(true) {
                return 0;
            }
            if with_session(window, |s| !s.polygon.is_empty()) == Some(true)
                && (msg == WM_LBUTTONDBLCLK
                    || msg == WM_RBUTTONUP
                    || w as u16 == VK_RETURN
                    || w as u16 == VK_ESCAPE)
            {
                with_session(window, |s| {
                    if msg == WM_KEYDOWN && w as u16 == VK_ESCAPE {
                        s.polygon.clear();
                        s.hover = None;
                    } else {
                        s.finish_polygon();
                    }
                });
                InvalidateRect(window, ptr::null(), 0);
                return 0;
            }
            if msg == WM_KEYDOWN
                && l & (1 << 30) == 0
                && w == 9
                && super::shortcut_window::modifiers() == 0
            {
                let changed = with_session(window, |s| {
                    if s.anchor.is_some() || s.view.is_some() || matches!(s.mode, Mode::Translation)
                    {
                        return None;
                    }
                    let r = s.assist.tab(&s.screen, s.work_area, s.region)?;
                    s.region = Some(r);
                    Some(
                        matches!(s.mode, Mode::QuickCapture | Mode::QuickOcr)
                            .then(|| s.mode.confirm()),
                    )
                })
                .flatten();
                if let Some(quick) = changed {
                    if let Some(a) = quick {
                        action(window, a);
                    } else {
                        InvalidateRect(window, ptr::null(), 0);
                    }
                    return 0;
                }
            }
            if msg == WM_KEYDOWN
                && l & (1 << 30) == 0
                && ((w == VK_SHIFT as usize && super::shortcut_window::modifiers() == 4)
                    || (w == 0x43 && super::shortcut_window::modifiers() == 0))
            {
                let picker = with_session(window, |s| {
                    if s.region.is_some() || s.anchor.is_some() || s.view.is_some() {
                        return None;
                    }
                    if w == VK_SHIFT as usize {
                        s.assist.cycle_color();
                        Some(None)
                    } else {
                        s.assist.color(&s.screen).map(Some)
                    }
                })
                .flatten();
                if let Some(color) = picker {
                    if let Some(value) = color {
                        match crate::capture::copy_unicode(&value, window) {
                            Ok(()) => {
                                DestroyWindow(window);
                            }
                            Err(e) => report(window, &e),
                        }
                    } else {
                        InvalidateRect(window, ptr::null(), 0);
                    }
                    return 0;
                }
            }
            let a = match msg {
                WM_LBUTTONDBLCLK => with_session(window, |s| s.mode.confirm()),
                WM_RBUTTONUP => Some(Action::Cancel),
                _ => {
                    let mods = super::shortcut_window::modifiers();
                    match (mods, w as u16) {
                        (0, VK_ESCAPE) => Some(Action::Cancel),
                        (0, VK_RETURN) => with_session(window, |s| s.mode.confirm()),
                        _ => with_session(window, |s| {
                            let a = s.commands.action((mods, w as u32))?;
                            if s.view.is_some() {
                                return Some(a);
                            }
                            if matches!(a, Action::Zoom(_) | Action::Fit) {
                                return None;
                            }
                            Some(if s.region.is_some() {
                                selection_commands::in_selection(a)
                            } else {
                                a
                            })
                        })
                        .flatten(),
                    }
                }
            };
            if msg == WM_SYSKEYDOWN && a.is_none() {
                return DefWindowProcW(window, msg, w, l);
            }
            if let Some(a) = a {
                action(window, a);
            }
        }
        WM_CLOSE => {
            finish_text(window, true);
            DestroyWindow(window);
        }
        WM_NCDESTROY => {
            with_session(window, |s| draft::close(s, window));
            SESSIONS.with(|all| all.borrow_mut().remove(&(window as usize)));
            return DefWindowProcW(window, msg, w, l);
        }
        _ => return DefWindowProcW(window, msg, w, l),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn selection() -> Session {
        Session {
            commands: selection_commands::Preferences::read(&serde_json::Value::Null),
            assist: selection_hover::Assist::default(),
            screen: Rc::new(Frame {
                x: -100,
                y: -8,
                width: 8,
                height: 5,
                bgra: vec![255; 8 * 5 * 4],
            }),
            draft: draft::Ticket::new(std::time::SystemTime::now()),
            region: Some(RECT {
                left: 2,
                top: 1,
                right: 7,
                bottom: 4,
            }),
            work_area: RECT {
                left: 0,
                top: 0,
                right: 800,
                bottom: 600,
            },
            anchor: None,
            adjusting: None,
            dpi: 96,
            tool: Tool::Select,
            marks: Vec::new(),
            undo: Vec::new(),
            style: Style::default(),
            undone: Vec::new(),
            drawing: None,
            polygon: Vec::new(),
            hover: None,
            toolbar_hover: None,
            border_style: 0,
            aurora_phase: 0.0,
            busy: false,
            edit: None,
            mode: Mode::Capture,
            preset: None,
            source_name: String::new(),
            from_desktop: true,
            view: None,
            render_cache: RenderCache::default(),
        }
    }

    #[test]
    fn click_uses_snap_while_a_drag_preserves_the_users_rectangle() {
        let r = RECT {
            left: 0,
            top: 0,
            right: 8,
            bottom: 5,
        };
        let p = POINT { x: 2, y: 1 };
        let mut s = selection();
        s.region = None;
        s.assist.pressed = Some(r);
        s.anchor = Some(p);
        unsafe {
            up(&mut s, p);
        }
        let clicked = s.region.unwrap();
        assert_eq!((clicked.right, clicked.bottom), (8, 5));
        s.region = None;
        s.assist.pressed = Some(r);
        s.anchor = Some(p);
        unsafe {
            up(&mut s, POINT { x: 6, y: 3 });
        }
        let dragged = s.region.unwrap();
        assert_eq!(
            (dragged.left, dragged.top, dragged.right, dragged.bottom),
            (2, 1, 6, 3)
        );
    }

    #[test]
    fn drag_reaches_last_pixel_and_toolbar_stays_in_monitor() {
        let mut s = selection();
        s.anchor = Some(POINT { x: 7, y: 4 });
        moved(&mut s, POINT { x: 0, y: 0 });
        let r = s.region.unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 8, 5));
        s.work_area = RECT {
            left: 200,
            top: 100,
            right: 590,
            bottom: 400,
        };
        for (b, _, _) in toolbar(&s, r) {
            assert!(b.left >= 200 && b.top >= 100 && b.right <= 590 && b.bottom <= 400);
        }
    }

    #[test]
    fn annotated_transparent_images_keep_alpha_outside_the_mask() {
        let mut s = selection();
        for pixel in Rc::make_mut(&mut s.screen).bgra.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[0, 0, 0, 0]);
        }
        s.marks.push(Mark {
            tool: Tool::Blackout,
            points: vec![POINT { x: 3, y: 1 }, POINT { x: 5, y: 3 }],
            text: String::new(),
            style: Style::default(),
        });
        let output = unsafe { export(&s, true) }.unwrap();
        assert_eq!(&output.bgra[4..8], &[0, 0, 0, 255]);
        assert_eq!(&output.bgra[..4], &[0, 0, 0, 0]);
        assert_eq!(&output.bgra[output.bgra.len() - 4..], &[0, 0, 0, 0]);
    }

    #[test]
    fn manual_redaction_is_in_exported_pixels_and_never_in_raw_capture() {
        let mut s = selection();
        s.marks.push(Mark {
            tool: Tool::Blackout,
            points: vec![POINT { x: 3, y: 2 }, POINT { x: 4, y: 2 }],
            text: String::new(),
            style: Style::default(),
        });
        let annotated = unsafe { export(&s, true) }.unwrap();
        assert_eq!((annotated.x, annotated.y), (-98, -7));
        let index = (annotated.width as usize + 1) * 4;
        assert_eq!(
            &annotated.bgra[index..index + 8],
            &[0, 0, 0, 255, 0, 0, 0, 255]
        );
        let raw = unsafe { export(&s, false) }.unwrap();
        assert!(raw.bgra.iter().all(|&v| v == 255));
    }

    #[test]
    fn arrow_export_preserves_untouched_pixels_and_draws_red_shaft() {
        let mut s = selection();
        s.screen = Rc::new(Frame {
            x: 0,
            y: 0,
            width: 120,
            height: 80,
            bgra: vec![240, 240, 240, 255].repeat(120 * 80),
        });
        s.region = Some(RECT {
            left: 0,
            top: 0,
            right: 120,
            bottom: 80,
        });
        s.marks.push(Mark {
            tool: Tool::Arrow,
            points: vec![POINT { x: 10, y: 10 }, POINT { x: 110, y: 70 }],
            text: String::new(),
            style: Style::default(),
        });
        let output = unsafe { export(&s, true) }.unwrap();
        let corner = (4 * 120 + 4) * 4;
        assert_eq!(&output.bgra[corner..corner + 4], &[240, 240, 240, 255]);
        let mut red = false;
        for y in 37..=43 {
            for x in 56..=64 {
                let idx = (y * 120 + x) * 4;
                if output.bgra[idx + 2] > output.bgra[idx].saturating_add(60) {
                    red = true;
                }
            }
        }
        assert!(red, "expected red arrow shaft near center of exported frame");
        crate::ui_d2d::shutdown();
    }
}
