use super::{gif_export, trim, video};
use crate::capture::{choose_output, copy_file};
use crate::pixels::{Frame, Rect};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Media::MediaFoundation::{
    IMFPMediaPlayer, MFPCreateMediaPlayer, MFP_OPTION_NONE,
};
use windows_sys::w;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const VIEW_W: i32 = 706;
const VIEW_H: i32 = 300;
const PREV: usize = 100;
const NEXT: usize = 101;
const SEEK: usize = 102;
const PLAY: usize = 103;
const RESET: usize = 104;
const SAVE: usize = 105;
const COPY: usize = 106;
const CANCEL: usize = 107;
const REFRESH_MASK: usize = 108;
const GIF_SAVE: usize = 109;
const GIF_COPY: usize = 110;
const ADD_MARK: usize = 111;
const KIND: usize = 112;
const TEXT_ID: usize = 203;
const TEXT_CHANGED: usize = 113;
const THEME: usize = 114;
const AUTO_ZOOM: usize = 115;
const ADD_ZOOM: usize = 116;
const SET_FOCUS: usize = 117;
const UNDO_ZOOM: usize = 118;
const EASING: usize = 119;
const ASPECT: usize = 120;
const SCRUB: usize = 121;
const MASK_FROM: usize = 201;

#[derive(Clone, Copy)]
enum TimelineDrag {
    MarkStart(usize),
    MarkEnd(usize),
    MarkMove(usize, f64),
    Scrub,
}
const MASK_TO: usize = 202;

struct Review {
    info: trim::Info,
    frame: Frame,
    anchor: Option<(i32, i32)>,
    mask: Option<Rect>,
    mask_time: (f64, f64),
    points: Vec<(i32, i32)>,
    ink: std::cell::RefCell<Option<std::sync::Arc<Frame>>>,
    text: String,
    displayed: f64,
    picking_focus: bool,
    focus: (f64, f64),
    kind: trim::Kind,
    marks: Vec<trim::Mark>,
    timeline_shots: Vec<super::zoom::Shot>,
    timeline_drag: Option<TimelineDrag>,
    scrub_target: Option<f64>,
    rendered: bool,
    command: usize,
    web_queue: std::collections::VecDeque<serde_json::Value>,
}

impl Review {
    fn draft(&self) -> Result<Option<trim::Mark>, String> {
        let Some(mut rect) = self.mask else {
            return Ok(None);
        };
        let ink = if let Some(tool) = self.kind.ink_tool() {
            // Keep line caps and glyph bearings at the edges inside the cached bitmap.
            rect.left = (rect.left - 16).max(0);
            rect.top = (rect.top - 16).max(0);
            rect.right = (rect.right + 16).min(self.info.width as i32);
            rect.bottom = (rect.bottom + 16).min(self.info.height as i32);
            if self.kind == trim::Kind::Text {
                if self.text.trim().is_empty() {
                    return Err("请输入标注文字。".into());
                }
                let (x, y) = self.points[0];
                rect.right = rect
                    .right
                    .max(x.saturating_add(192 * self.text.chars().count().min(4096) as i32))
                    .min(self.info.width as i32);
                rect.bottom = rect
                    .bottom
                    .max(y.saturating_add(220))
                    .min(self.info.height as i32);
            }
            let mut cache = self.ink.borrow_mut();
            if cache.is_none() {
                *cache = Some(std::sync::Arc::new(super::ink::raster(
                    tool,
                    rect,
                    &self.points,
                    &self.text,
                )?));
            }
            cache.clone()
        } else {
            None
        };
        Ok(Some(trim::Mark {
            rect,
            kind: self.kind,
            start: self.mask_time.0,
            end: self.mask_time.1,
            ink,
        }))
    }
    fn viewport(&self) -> Rect {
        let scale =
            (VIEW_W as f64 / self.info.width as f64).min(VIEW_H as f64 / self.info.height as f64);
        let width = (f64::from(self.info.width) * scale).round().max(1.0) as i32;
        let height = (f64::from(self.info.height) * scale).round().max(1.0) as i32;
        let left = 8 + (VIEW_W - width) / 2;
        let top = 8 + (VIEW_H - height) / 2;
        Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn image_point(&self, x: i32, y: i32) -> (i32, i32) {
        let view = self.viewport();
        let convert = |p: i32, lo: i32, hi: i32, count: u32| {
            ((i64::from(p.clamp(lo, hi)) - i64::from(lo)) * i64::from(count) / i64::from(hi - lo))
                as i32
        };
        (
            convert(x, view.left, view.right, self.info.width),
            convert(y, view.top, view.bottom, self.info.height),
        )
    }

    fn drag(&mut self, x: i32, y: i32) {
        if let Some((x0, y0)) = self.anchor {
            self.ink.get_mut().take();
            let (x, y) = self.image_point(x, y);
            let point = (
                x.min(self.info.width as i32 - 1),
                y.min(self.info.height as i32 - 1),
            );
            if self.kind == trim::Kind::Pen {
                if self.points.last() != Some(&point) {
                    self.points.push(point);
                }
            } else {
                self.points.truncate(1);
                self.points.push(point);
            }
            let mut rect = Rect {
                left: x0,
                top: y0,
                right: x0,
                bottom: y0,
            };
            for &(px, py) in &self.points {
                rect.left = rect.left.min(px);
                rect.right = rect.right.max(px);
                rect.top = rect.top.min(py);
                rect.bottom = rect.bottom.max(py);
            }
            if self.kind.ink_tool().is_some() {
                rect.right = (rect.right + 1).min(self.info.width as i32);
                rect.bottom = (rect.bottom + 1).min(self.info.height as i32);
            }
            self.mask = (rect.right > rect.left && rect.bottom > rect.top).then_some(rect);
        }
    }

    unsafe fn paint(&self, window: HWND) {
        let mut paint = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let background = RECT {
            left: 8,
            right: 8 + VIEW_W,
            top: 8,
            bottom: 8 + VIEW_H,
        };
        FillRect(dc, &background, GetStockObject(BLACK_BRUSH) as HBRUSH);
        let viewport = self.viewport();
        let mut bitmap: BITMAPINFO = std::mem::zeroed();
        bitmap.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: self.frame.width as i32,
            biHeight: -(self.frame.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let w = viewport.right - viewport.left;
        let h = viewport.bottom - viewport.top;
        SetStretchBltMode(dc, HALFTONE);
        let peeking_original = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
            windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_MENU as i32,
        ) < 0;
        let mut composed = std::borrow::Cow::Borrowed(&self.frame.bgra);
        if !self.rendered && !peeking_original {
            for mark in self
                .marks
                .iter()
                .chain(self.draft().ok().flatten().as_ref())
            {
                if !(mark.start <= self.displayed && self.displayed < mark.end)
                    && !(self.anchor.is_some() && self.kind == mark.kind)
                {
                    continue;
                }
                let project = |v: i32, n: u32, total: u32| {
                    (i64::from(v) * i64::from(n) / i64::from(total)) as i32
                };
                let r = mark.rect;
                let rect = Rect {
                    left: project(r.left, self.frame.width, self.info.width),
                    right: project(r.right, self.frame.width, self.info.width),
                    top: project(r.top, self.frame.height, self.info.height),
                    bottom: project(r.bottom, self.frame.height, self.info.height),
                };
                mark.paint(
                    rect,
                    composed.to_mut(),
                    self.frame.width,
                    self.frame.height,
                    true,
                );
            }
        }
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(window).max(96);
        let drawn = crate::ui_controls::paint_d2d(dc, background, dpi, |ui| {
            use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
            let stage = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: VIEW_W as f32,
                bottom: VIEW_H as f32,
            };
            ui.fill_rounded(stage, 8.0, crate::ui_controls::rgba(14, 16, 22, 1.0));
            let dst = D2D_RECT_F {
                left: (viewport.left - background.left) as f32,
                top: (viewport.top - background.top) as f32,
                right: (viewport.right - background.left) as f32,
                bottom: (viewport.bottom - background.top) as f32,
            };
            ui.draw_bgra(dst, self.frame.width, self.frame.height, &composed);
            // Multi-track interactive timeline strip: Track 1 = Zoom shots (blue), Track 2 = Marks (amber)
            if self.info.seconds > 0.05 {
                let bar_l = 14.0_f32;
                let bar_r = (VIEW_W as f32 - 14.0).max(bar_l + 40.0);
                let bar_w = bar_r - bar_l;
                // Track 1: Zoom shots
                let z_t = VIEW_H as f32 - 20.0;
                let z_b = z_t + 5.0;
                ui.fill_rounded(
                    D2D_RECT_F {
                        left: bar_l,
                        top: z_t,
                        right: bar_r,
                        bottom: z_b,
                    },
                    2.5,
                    crate::ui_controls::rgba(255, 255, 255, 0.14),
                );
                for shot in &self.timeline_shots {
                    let s0 = (shot.start / self.info.seconds).clamp(0.0, 1.0) as f32;
                    let s1 = (shot.end / self.info.seconds).clamp(f64::from(s0), 1.0) as f32;
                    ui.fill_rounded(
                        D2D_RECT_F {
                            left: bar_l + s0 * bar_w,
                            top: z_t,
                            right: (bar_l + s1 * bar_w).max(bar_l + s0 * bar_w + 4.0),
                            bottom: z_b,
                        },
                        2.5,
                        ui.palette.accent,
                    );
                }
                // Track 2: Timed annotations
                let bar_b = VIEW_H as f32 - 7.0;
                let bar_t = bar_b - 5.0;
                ui.fill_rounded(
                    D2D_RECT_F {
                        left: bar_l,
                        top: bar_t,
                        right: bar_r,
                        bottom: bar_b,
                    },
                    2.5,
                    crate::ui_controls::rgba(255, 255, 255, 0.22),
                );
                for mark in &self.marks {
                    let s0 = (mark.start / self.info.seconds).clamp(0.0, 1.0) as f32;
                    let s1 = (mark.end / self.info.seconds).clamp(f64::from(s0), 1.0) as f32;
                    ui.fill_rounded(
                        D2D_RECT_F {
                            left: bar_l + s0 * bar_w,
                            top: bar_t,
                            right: (bar_l + s1 * bar_w).max(bar_l + s0 * bar_w + 4.0),
                            bottom: bar_b,
                        },
                        2.5,
                        ui.palette.warning,
                    );
                }
                let head_x = bar_l
                    + ((self.displayed / self.info.seconds).clamp(0.0, 1.0) as f32) * bar_w;
                ui.fill_rounded(
                    D2D_RECT_F {
                        left: (head_x - 2.0).max(bar_l),
                        top: z_t - 3.0,
                        right: (head_x + 2.0).min(bar_r),
                        bottom: bar_b + 3.0,
                    },
                    2.0,
                    crate::ui_controls::rgba(255, 255, 255, 0.96),
                );
            }
            ui.stroke_rounded(
                D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: VIEW_W as f32 - 0.5,
                    bottom: VIEW_H as f32 - 0.5,
                },
                8.0,
                ui.palette.card_border,
                1.0,
            );
        });
        if !drawn {
            StretchDIBits(
                dc,
                viewport.left,
                viewport.top,
                w,
                h,
                0,
                0,
                self.frame.width as i32,
                self.frame.height as i32,
                composed.as_ptr().cast(),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
        EndPaint(window, &paint);
    }
}

unsafe extern "system" fn proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(lp as *const CREATESTRUCTW);
        SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let data = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Review;
    if data.is_null() {
        return DefWindowProcW(window, msg, wp, lp);
    }
    let state = &mut *data;
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_ERASEBKGND => {
            let mut client: RECT = std::mem::zeroed();
            GetClientRect(window, &mut client);
            crate::ui_controls::erase_canvas(wp as HDC, client);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            crate::ui_controls::handle_ctlcolor(msg, wp)
                .unwrap_or_else(|| DefWindowProcW(window, msg, wp, lp))
        }
        WM_SIZE if crate::webview_host::has_host(window) => {
            crate::webview_host::resize(window);
            0
        }
        WM_PAINT if crate::webview_host::has_host(window) => {
            let mut ps = std::mem::zeroed();
            BeginPaint(window, &mut ps);
            EndPaint(window, &ps);
            0
        }
        WM_PAINT => {
            state.paint(window);
            0
        }
        WM_LBUTTONDOWN => {
            // Interactive drag/resize on the bottom multi-track timeline strip
            if state.info.seconds > 0.05
                && x >= 22
                && x <= 8 + VIEW_W - 14
                && y >= 8 + VIEW_H - 24
                && y <= 8 + VIEW_H
            {
                let bar_w = f64::from((VIEW_W - 28).max(1));
                let t_click = ((f64::from(x - 22) / bar_w).clamp(0.0, 1.0)) * state.info.seconds;
                let edge_tol = (8.0 / bar_w) * state.info.seconds;
                let mut hit = None;
                // Check Track 2 (marks) for left/right edge resize or body move
                if y >= 8 + VIEW_H - 14 {
                    for (idx, m) in state.marks.iter().enumerate().rev() {
                        if (t_click - m.start).abs() <= edge_tol {
                            hit = Some(TimelineDrag::MarkStart(idx));
                            break;
                        } else if (t_click - m.end).abs() <= edge_tol {
                            hit = Some(TimelineDrag::MarkEnd(idx));
                            break;
                        } else if t_click >= m.start && t_click <= m.end {
                            hit = Some(TimelineDrag::MarkMove(idx, t_click - m.start));
                            break;
                        }
                    }
                }
                if let Some(drag) = hit {
                    state.timeline_drag = Some(drag);
                    SetCapture(window);
                    return 0;
                }
                state.timeline_drag = Some(TimelineDrag::Scrub);
                state.scrub_target = Some(t_click);
                state.command = SCRUB;
                SetCapture(window);
                return 0;
            }
            let r = state.viewport();
            if r.left <= x && x < r.right && r.top <= y && y < r.bottom {
                let point = state.image_point(x, y);
                if state.picking_focus {
                    state.focus = (
                        f64::from(point.0) / f64::from(state.info.width),
                        f64::from(point.1) / f64::from(state.info.height),
                    );
                    state.picking_focus = false;
                    state.command = SET_FOCUS;
                    return 0;
                }
                state.anchor = Some(point);
                state.points.clear();
                state.points.push(point);
                state.mask = None;
                SetCapture(window);
            }
            0
        }
        WM_MOUSEMOVE if state.timeline_drag.is_some() => {
            if let Some(drag) = state.timeline_drag {
                let bar_w = f64::from((VIEW_W - 28).max(1));
                let t = ((f64::from(x - 22) / bar_w).clamp(0.0, 1.0)) * state.info.seconds;
                let min_span = 0.1_f64.min(state.info.seconds * 0.5);
                match drag {
                    TimelineDrag::Scrub => {
                        state.scrub_target = Some(t);
                        state.command = SCRUB;
                    }
                    TimelineDrag::MarkStart(idx) => {
                        if let Some(m) = state.marks.get_mut(idx) {
                            m.start = t.clamp(0.0, (m.end - min_span).max(0.0));
                        }
                    }
                    TimelineDrag::MarkEnd(idx) => {
                        if let Some(m) = state.marks.get_mut(idx) {
                            m.end = t.clamp((m.start + min_span).min(state.info.seconds), state.info.seconds);
                        }
                    }
                    TimelineDrag::MarkMove(idx, offset) => {
                        if let Some(m) = state.marks.get_mut(idx) {
                            let span = (m.end - m.start).max(min_span);
                            let start = (t - offset).clamp(0.0, (state.info.seconds - span).max(0.0));
                            m.start = start;
                            m.end = (start + span).min(state.info.seconds);
                        }
                    }
                }
                InvalidateRect(window, null(), 0);
            }
            0
        }
        WM_LBUTTONUP if state.timeline_drag.is_some() => {
            state.timeline_drag = None;
            ReleaseCapture();
            InvalidateRect(window, null(), 0);
            0
        }
        WM_MOUSEMOVE if state.anchor.is_some() => {
            state.drag(x, y);
            InvalidateRect(window, null(), 0);
            0
        }
        WM_LBUTTONUP if state.anchor.is_some() => {
            state.drag(x, y);
            state.anchor = None;
            ReleaseCapture();
            InvalidateRect(window, null(), 0);
            0
        }
        WM_CAPTURECHANGED => {
            state.anchor = None;
            state.timeline_drag = None;
            0
        }
        WM_COMMAND if wp >> 16 == BN_CLICKED as usize => {
            state.command = wp & 0xffff;
            0
        }
        WM_COMMAND
            if wp >> 16 == EN_CHANGE as usize && matches!(wp & 0xffff, MASK_FROM | MASK_TO) =>
        {
            state.command = REFRESH_MASK;
            0
        }
        WM_COMMAND if wp >> 16 == EN_CHANGE as usize && wp & 0xffff == TEXT_ID => {
            state.command = TEXT_CHANGED;
            0
        }
        WM_CLOSE => {
            state.command = CANCEL;
            0
        }
        WM_NCDESTROY => {
            crate::webview_host::detach(window);
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            DefWindowProcW(window, msg, wp, lp)
        }
        _ => DefWindowProcW(window, msg, wp, lp),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

struct ReviewWindow(HWND);
impl Drop for ReviewWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

unsafe fn child(
    parent: HWND,
    class: *const u16,
    text: &str,
    x: i32,
    y: i32,
    width: i32,
    id: usize,
    style: u32,
) -> Result<HWND, String> {
    let hwnd = CreateWindowExW(
        0,
        class,
        wide(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        width,
        25,
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    if hwnd.is_null() {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(hwnd)
    }
}

unsafe fn number(edit: HWND) -> Result<f64, String> {
    let mut buffer = [0u16; 80];
    let len = GetWindowTextW(edit, buffer.as_mut_ptr(), 80);
    String::from_utf16_lossy(&buffer[..len as usize])
        .trim()
        .parse()
        .map_err(|_| "时间格式无效，请输入秒数。".into())
}

struct Playback {
    player: IMFPMediaPlayer,
    surface: ReviewWindow,
    _foundation: video::Foundation,
}
impl Drop for Playback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.player.Shutdown();
        }
    }
}
impl Playback {
    unsafe fn open(src: &Path, owner: HWND) -> Result<Self, String> {
        let foundation = video::Foundation::start().map_err(|e| e.to_string())?;
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("TapSnap 视频播放"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            720,
            460,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let surface = ReviewWindow(hwnd);
        let wide: Vec<u16> = src.as_os_str().encode_wide().chain([0]).collect();
        let mut player = None;
        MFPCreateMediaPlayer(
            PCWSTR(wide.as_ptr()),
            true,
            MFP_OPTION_NONE,
            None,
            windows::Win32::Foundation::HWND(hwnd),
            Some(&mut player),
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            player: player.ok_or("系统播放器无法打开此录屏。")?,
            surface,
            _foundation: foundation,
        })
    }
}

pub fn show(
    src: &Path,
    dest: &Path,
    gif: bool,
    clicks: &[super::zoom::Click],
) -> Result<(), String> {
    if crate::webview_host::is_available() {
        return show_web(src, dest, gif, clicks);
    }
    let info = trim::info(src, gif)?;
    let first = trim::thumbnail(src, gif, 0.0, info)?;
    let mut state = Box::new(Review {
        info,
        frame: first,
        anchor: None,
        mask: None,
        mask_time: (0.0, info.seconds),
        points: Vec::new(),
        ink: Default::default(),
        text: "标注".into(),
        displayed: 0.0,
        picking_focus: false,
        focus: (0.5, 0.5),
        command: 0,
        kind: trim::Kind::Redact,
        marks: Vec::new(),
        timeline_shots: Vec::new(),
        timeline_drag: None,
        scrub_target: None,
        rendered: false,
        web_queue: std::collections::VecDeque::new(),
    });
    unsafe {
        let class = w!("TapSnapNativeRecordingReview");
        let registration = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class,
            hbrBackground: (COLOR_BTNFACE + 1) as _,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&registration) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let window = CreateWindowExW(
            0,
            class,
            w!("TapSnap 录屏预览与裁剪"),
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            738,
            if gif { 590 } else { 623 },
            null_mut(),
            null_mut(),
            registration.hInstance,
            (&mut *state as *mut Review).cast(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let _window = ReviewWindow(window);
        let label = |text: &str, x, y, width| child(window, w!("STATIC"), text, x, y, width, 0, 0);
        let edit = |text: &str, x, y, id| {
            child(
                window,
                w!("EDIT"),
                text,
                x,
                y,
                72,
                id,
                WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            )
        };
        let button = |text: &str, x, y, width, id| {
            child(window, w!("BUTTON"), text, x, y, width, id, WS_TABSTOP)
        };
        label("预览秒数", 8, 320, 75)?;
        let seek = edit("0", 87, 316, 0)?;
        button("查看", 163, 316, 65, SEEK)?;
        button("上一帧", 232, 316, 76, PREV)?;
        button("下一帧", 312, 316, 76, NEXT)?;
        button("播放成片", 392, 316, 98, PLAY)?;
        label(&format!("共 {:.3} 秒", info.seconds), 506, 320, 155)?;
        label("保留时间（秒）", 8, 351, 130)?;
        let from = edit("0", 145, 347, 0)?;
        let to = edit(&format!("{:.3}", info.seconds), 224, 347, 0)?;
        label("标注时间（秒）", 308, 351, 135)?;
        let mask_from = edit("0", 450, 347, MASK_FROM)?;
        let mask_to = edit(&format!("{:.3}", info.seconds), 528, 347, MASK_TO)?;
        button("撤销一条", 607, 347, 99, RESET)?;
        let kind_button = button("实心打码 ▾", 8, 379, 120, KIND)?;
        button("添加到时间轴", 134, 379, 148, ADD_MARK)?;
        let count = label("已添加 0 条", 289, 382, 123)?;

        label("标注文字", 418, 382, 80)?;
        let content = child(
            window,
            w!("EDIT"),
            "标注",
            504,
            379,
            199,
            TEXT_ID,
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        )?;
        SendMessageW(content, EM_SETLIMITTEXT, 512, 0);
        let gif_options = if gif {
            None
        } else {
            label("GIF 帧率", 8, 416, 82)?;
            let fps = edit("15", 93, 412, 0)?;
            label("最长边（0 为原尺寸）", 173, 416, 185)?;
            let edge = edit("1280", 365, 412, 0)?;
            button("另存 GIF", 447, 412, 122, GIF_SAVE)?;
            button("复制 GIF", 576, 412, 128, GIF_COPY)?;
            Some((fps, edge))
        };
        let studio_row = if gif { 416 } else { 448 };
        label("成片倍速", 8, studio_row + 3, 88)?;
        let speed = edit("1", 93, studio_row, 0)?;
        button("无背景", 180, studio_row, 142, THEME)?;
        let mut backdrop = super::studio::Backdrop::None;
        let checkbox = |name: &str, x, y, w, id| {
            child(
                window,
                w!("BUTTON"),
                name,
                x,
                y,
                w,
                id,
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            )
        };
        let audio = if gif {
            None
        } else {
            label("音量 %", 330, studio_row + 3, 65)?;
            let volume = edit("100", 398, studio_row, 0)?;
            let mono = checkbox("单声道", 478, studio_row, 100, 0)?;
            let mute = checkbox("静音", 588, studio_row, 86, 0)?;
            Some((volume, mono, mute))
        };
        let zrow = studio_row + 31;
        label("镜头倍率", 8, zrow + 3, 82)?;
        let scale = edit("1.5", 93, zrow, 0)?;
        let auto = checkbox("自动聚焦", 171, zrow, 109, AUTO_ZOOM)?;
        button("选手动焦点", 284, zrow, 113, ADD_ZOOM)?;
        button("撤销镜头", 401, zrow, 99, UNDO_ZOOM)?;
        let curve = button("电影缓动", 506, zrow, 96, EASING)?;
        let aspect_btn = button("原比例", 608, zrow, 96, ASPECT)?;
        let mut easing = super::zoom::Easing::Cinema;
        let mut aspect = super::studio::AspectRatio::Original;
        let mut shots = Vec::<super::zoom::Shot>::new();
        let mut auto_shots = Vec::<super::zoom::Shot>::new();
        let bottom = zrow + 33;
        let status = label("", 8, bottom + 3, 350)?;
        button("保存", 371, bottom, 96, SAVE)?;
        button("保存并复制", 473, bottom, 121, COPY)?;
        button("取消", 600, bottom, 104, CANCEL)?;
        crate::ui_theme::modernize_dialog(window);
        ShowWindow(window, SW_SHOWNORMAL);
        let mut preview_path = None::<tempfile::TempPath>;
        let mut play = None::<Playback>;
        let mut gif_play = None::<(Instant, trim::GifPlayback, f64, f64, f64)>;
        let mut frame_times = None::<Vec<f64>>;
        SetTimer(window, 1, 70, None);
        loop {
            let mut message = std::mem::zeroed();
            if GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
            if play.as_ref().is_some_and(|p| IsWindow(p.surface.0) == 0) {
                play.take();
            }
            let cmd = std::mem::take(&mut state.command);
            let action = (|| -> Result<bool, String> {
                if state.rendered
                    && (matches!(cmd, ADD_MARK | KIND | RESET | REFRESH_MASK | TEXT_CHANGED)
                        || message.message == WM_LBUTTONDOWN && message.hwnd == window)
                {
                    gif_play.take();
                    state.frame = trim::thumbnail(src, gif, state.displayed, info)?;
                    state.rendered = false;
                }
                match cmd {
                    CANCEL => return Ok(true),
                    REFRESH_MASK => {
                        state.mask_time = (
                            number(mask_from).unwrap_or(f64::INFINITY),
                            number(mask_to).unwrap_or(0.0),
                        );
                        InvalidateRect(window, null(), 0);
                    }
                    AUTO_ZOOM | ADD_ZOOM | SET_FOCUS | UNDO_ZOOM | EASING => {
                        let amount = number(scale)?;
                        if !(1.15..=2.6).contains(&amount) {
                            return Err("镜头倍率范围为 1.15 至 2.6。".into());
                        }
                        match cmd {
                            AUTO_ZOOM => {
                                auto_shots = if SendMessageW(auto, BM_GETCHECK, 0, 0) == 1 {
                                    super::zoom::automatic(clicks, info.seconds, amount)
                                } else {
                                    Vec::new()
                                };
                                if auto_shots.is_empty()
                                    && SendMessageW(auto, BM_GETCHECK, 0, 0) == 1
                                {
                                    SetWindowTextW(status, w!("当前录屏没有可聚焦的点击。"));
                                    return Ok(false);
                                }
                            }
                            ADD_ZOOM => {
                                state.picking_focus = true;
                                SetWindowTextW(status, w!("请点选画面上的镜头焦点。"));
                                return Ok(false);
                            }
                            SET_FOCUS => {
                                let at = number(seek)?;
                                if !at.is_finite() {
                                    return Err("请输入有效的镜头时间。".into());
                                }
                                shots.push(super::zoom::manual(
                                    at,
                                    info.seconds,
                                    &shots,
                                    amount,
                                    state.focus.0,
                                    state.focus.1,
                                )?);
                            }
                            UNDO_ZOOM => {
                                state.picking_focus = false;
                                shots.pop();
                            }
                            EASING => {
                                easing = easing.next();
                                SetWindowTextW(curve, wide(easing.label()).as_ptr());
                            }
                            _ => {}
                        }
                        state.timeline_shots = {
                            let mut all = shots.clone();
                            all.extend(auto_shots.iter().copied().filter(|a| {
                                !shots.iter().any(|m| m.start < a.end && a.start < m.end)
                            }));
                            all
                        };
                        InvalidateRect(window, null(), 0);
                        SetWindowTextW(
                            status,
                            wide(&format!(
                                "{} 个自动镜头，{} 个手动镜头",
                                auto_shots.len(),
                                shots.len()
                            ))
                            .as_ptr(),
                        );
                    }
                    ASPECT => {
                        aspect = aspect.next();
                        SetWindowTextW(aspect_btn, wide(aspect.label()).as_ptr());
                    }
                    SCRUB => {
                        if let Some(sec) = state.scrub_target.take() {
                            gif_play = None;
                            let sec = sec.clamp(0.0, (info.seconds - 0.001).max(0.0));
                            state.rendered = false;
                            state.frame = trim::thumbnail(src, gif, sec, info)?;
                            state.displayed = sec;
                            SetWindowTextW(seek, wide(&format!("{sec:.3}")).as_ptr());
                            InvalidateRect(window, null(), 0);
                        }
                    }
                    THEME => {
                        backdrop = backdrop.next();
                        SetWindowTextW(
                            GetDlgItem(window, THEME as i32),
                            wide(backdrop.label()).as_ptr(),
                        );
                    }
                    TEXT_CHANGED => {
                        let len = GetWindowTextLengthW(content).max(0);
                        let mut buffer = vec![0u16; len as usize + 1];
                        let used = GetWindowTextW(content, buffer.as_mut_ptr(), len + 1);
                        state.ink.get_mut().take();
                        state.text = String::from_utf16_lossy(&buffer[..used as usize]);
                        InvalidateRect(window, null(), 0);
                    }
                    KIND | RESET | ADD_MARK => {
                        if cmd == KIND {
                            let mut menu_point: POINT = std::mem::zeroed();
                            let mut r = std::mem::zeroed();
                            GetWindowRect(kind_button, &mut r);
                            menu_point.x = r.left;
                            menu_point.y = r.bottom;
                            let menu = CreatePopupMenu();
                            if menu.is_null() {
                                return Err(std::io::Error::last_os_error().to_string());
                            }
                            let mut kinds = vec![trim::Kind::Redact];
                            while kinds.last().unwrap().next() != trim::Kind::Redact {
                                kinds.push(kinds.last().unwrap().next());
                            }
                            for (i, k) in kinds.iter().enumerate() {
                                AppendMenuW(
                                    menu,
                                    MF_STRING | if *k == state.kind { MF_CHECKED } else { 0 },
                                    i + 1,
                                    wide(k.label()).as_ptr(),
                                );
                            }
                            let selected = TrackPopupMenu(
                                menu,
                                TPM_RETURNCMD | TPM_LEFTALIGN,
                                menu_point.x,
                                menu_point.y,
                                0,
                                window,
                                null(),
                            );
                            DestroyMenu(menu);
                            let Some(kind) =
                                selected.checked_sub(1).and_then(|n| kinds.get(n as usize))
                            else {
                                return Ok(false);
                            };
                            state.ink.get_mut().take();
                            state.kind = *kind;
                            SetWindowTextW(
                                kind_button,
                                wide(&format!("{} ▾", state.kind.label())).as_ptr(),
                            );
                        } else if cmd == RESET {
                            if state.mask.take().is_none() {
                                state.marks.pop();
                            }
                        } else {
                            let mut mark = state.draft()?.ok_or("请先在预览图中拖动框选。")?;
                            mark.start = number(mask_from)?;
                            mark.end = number(mask_to)?;
                            trim::Edit {
                                style: Default::default(),
                                start: 0.0,
                                end: info.seconds,
                                marks: vec![mark.clone()],
                            }
                            .validate(info.seconds)?;
                            state.marks.push(mark);
                            state.mask = None;
                        }
                        SetWindowTextW(
                            count,
                            wide(&format!("已添加 {} 条", state.marks.len())).as_ptr(),
                        );
                        InvalidateRect(window, null(), 0);
                    }
                    PLAY if gif_play.is_some() => {
                        gif_play = None;
                    }
                    SAVE | COPY | PLAY | GIF_SAVE | GIF_COPY => {
                        let choice = trim::Edit {
                            style: super::studio::Style {
                                speed: number(speed)?,
                                easing,
                                shots: {
                                    let mut all = shots.clone();
                                    all.extend(auto_shots.iter().copied().filter(|a| {
                                        !shots.iter().any(|m| m.start < a.end && a.start < m.end)
                                    }));
                                    all
                                },
                                audio: if let Some((volume, mono, mute)) = audio {
                                    let v = number(volume)?;
                                    if !(0.0..=200.0).contains(&v) || v.fract() != 0. {
                                        return Err("音量应为 0 至 200 的整数百分比。".into());
                                    }
                                    super::studio::AudioEdits {
                                        volume: v as u16,
                                        mono: SendMessageW(mono, BM_GETCHECK, 0, 0) == 1,
                                        mute: SendMessageW(mute, BM_GETCHECK, 0, 0) == 1,
                                    }
                                } else {
                                    Default::default()
                                },
                                backdrop,
                                aspect,
                                motion_blur: true,
                            },
                            start: number(from)?,
                            end: number(to)?,
                            marks: {
                                let mut marks = state.marks.clone();
                                if let Some(mut draft) = state.draft()? {
                                    draft.start = number(mask_from)?;
                                    draft.end = number(mask_to)?;
                                    marks.push(draft);
                                }
                                marks
                            },
                        };
                        choice.validate(info.seconds)?;
                        let gif_output = if matches!(cmd, GIF_SAVE | GIF_COPY) {
                            let (fps, edge) = gif_options.ok_or("请打开 MP4 录屏以转换 GIF。")?;
                            let (fps, edge) = (number(fps)?, number(edge)?);
                            if !(1.0..=60.0).contains(&fps)
                                || fps.fract() != 0.0
                                || !(0.0..=65535.0).contains(&edge)
                                || edge.fract() != 0.0
                            {
                                return Err(
                                    "GIF 帧率应为 1–60 的整数，最长边应为 0–65535 的整数。".into(),
                                );
                            }
                            let path = if cmd == GIF_SAVE {
                                let Some(path) = choose_output(
                                    window,
                                    "TapSnap-录屏",
                                    "GIF 动图\0*.gif\0\0",
                                    "gif",
                                )?
                                else {
                                    return Ok(false);
                                };
                                Some(path)
                            } else {
                                None
                            };
                            Some((fps as u32, edge as u32, path))
                        } else {
                            None
                        };
                        play.take();
                        gif_play.take();
                        preview_path.take();
                        if let Some((fps, edge, target)) = gif_output {
                            let directory = target
                                .as_deref()
                                .and_then(Path::parent)
                                .map(Path::to_owned)
                                .unwrap_or_else(std::env::temp_dir);
                            let animation = tempfile::Builder::new()
                                .prefix("TapSnap-")
                                .suffix(".gif")
                                .tempfile_in(directory)
                                .map_err(|e| e.to_string())?
                                .into_temp_path();
                            gif_export::convert(src, &animation, fps, edge, &choice)?;
                            if let Some(target) = target {
                                animation.persist(target).map_err(|e| e.to_string())?;
                                SetWindowTextW(status, w!("GIF 已保存"));
                            } else {
                                copy_file(&animation, window)?;
                                animation.keep().map_err(|e| e.to_string())?;
                                SetWindowTextW(status, w!("GIF 已复制"));
                            }
                            return Ok(false);
                        }
                        let output = tempfile::Builder::new()
                            .suffix(if gif { ".gif" } else { ".mp4" })
                            .tempfile_in(dest.parent().unwrap_or(Path::new(".")))
                            .map_err(|e| e.to_string())?
                            .into_temp_path();
                        // Playback and delivery use the same rendered result, including every redacted frame.
                        trim::export(src, &output, gif, info, &choice)?;
                        if cmd == PLAY {
                            if gif {
                                gif_play = Some((
                                    Instant::now(),
                                    trim::GifPlayback::new(&output)?,
                                    choice.start,
                                    (choice.end - choice.start) / choice.style.speed,
                                    choice.style.speed,
                                ));
                            } else {
                                play = Some(Playback::open(&output, window)?);
                            }
                            preview_path = Some(output);
                        } else {
                            output.persist(dest).map_err(|e| e.to_string())?;
                            if cmd == COPY {
                                copy_file(dest, window)?;
                            }
                            return Ok(true);
                        }
                    }
                    PREV | NEXT | SEEK => {
                        gif_play = None;
                        let entered = number(seek)?;
                        if !entered.is_finite() {
                            return Err("请输入有效预览秒数。".into());
                        }
                        let requested = if cmd == SEEK {
                            entered
                        } else {
                            if frame_times.is_none() {
                                frame_times = Some(trim::frame_times(src, gif)?);
                            }
                            let times = frame_times.as_deref().unwrap();
                            if cmd == NEXT {
                                times
                                    .get(times.partition_point(|&time| time <= entered + 0.0005))
                                    .or(times.last())
                                    .copied()
                            } else {
                                times
                                    .get(
                                        times
                                            .partition_point(|&time| time < entered - 0.0005)
                                            .saturating_sub(1),
                                    )
                                    .copied()
                            }
                            .unwrap_or(0.0)
                        };
                        let sec = requested.clamp(0.0, (info.seconds - 0.001).max(0.0));
                        state.rendered = false;
                        state.frame = trim::thumbnail(src, gif, sec, info)?;
                        state.displayed = sec;
                        SetWindowTextW(seek, wide(&format!("{sec:.3}")).as_ptr());
                        InvalidateRect(window, null(), 0);
                    }
                    0 if message.message == WM_TIMER && gif_play.is_some() => {
                        let (started, playback, offset, duration, speed) =
                            gif_play.as_mut().unwrap();
                        let sec = started.elapsed().as_secs_f64();
                        if sec >= *duration {
                            gif_play = None;
                        } else if let Some(frame) = playback.advance_to(sec)? {
                            state.rendered = true;
                            state.frame = frame;
                            state.displayed = sec * *speed + *offset;
                            SetWindowTextW(seek, wide(&format!("{:.3}", state.displayed)).as_ptr());
                            InvalidateRect(window, null(), 0);
                        }
                    }
                    _ => {}
                }
                Ok(false)
            })();
            match action {
                Ok(true) => break,
                Ok(false) => {}
                Err(error) => {
                    gif_play = None;
                    MessageBoxW(
                        window,
                        wide(&error).as_ptr(),
                        w!("TapSnap 录屏"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        KillTimer(window, 1);
    }
    Ok(())
}

fn kind_from_index(i: usize) -> trim::Kind {
    match i {
        1 => trim::Kind::Outline,
        2 => trim::Kind::Underline,
        3 => trim::Kind::Highlight,
        4 => trim::Kind::Arrow,
        5 => trim::Kind::Ellipse,
        6 => trim::Kind::Line,
        7 => trim::Kind::Text,
        8 => trim::Kind::Pen,
        _ => trim::Kind::Redact,
    }
}

fn backdrop_from_index(i: usize) -> super::studio::Backdrop {
    match i {
        1 => super::studio::Backdrop::Slate,
        2 => super::studio::Backdrop::Light,
        3 => super::studio::Backdrop::Dark,
        4 => super::studio::Backdrop::Aurora,
        5 => super::studio::Backdrop::Sunset,
        6 => super::studio::Backdrop::Ocean,
        _ => super::studio::Backdrop::None,
    }
}

fn aspect_from_index(i: usize) -> super::studio::AspectRatio {
    match i {
        1 => super::studio::AspectRatio::Wide16x9,
        2 => super::studio::AspectRatio::Square1x1,
        3 => super::studio::AspectRatio::Vertical9x16,
        _ => super::studio::AspectRatio::Original,
    }
}

fn easing_from_index(i: usize) -> super::zoom::Easing {
    match i {
        1 => super::zoom::Easing::Snappy,
        2 => super::zoom::Easing::Spring,
        _ => super::zoom::Easing::Cinema,
    }
}

fn compose_frame_data_url(state: &Review) -> Option<String> {
    let mut composed = state.frame.clone();
    if !state.rendered {
        for mark in state
            .marks
            .iter()
            .chain(state.draft().ok().flatten().as_ref())
        {
            if !(mark.start <= state.displayed && state.displayed < mark.end)
                && !(state.mask.is_some() && state.kind == mark.kind)
            {
                continue;
            }
            let project = |v: i32, n: u32, total: u32| {
                (i64::from(v) * i64::from(n) / i64::from(total)) as i32
            };
            let r = mark.rect;
            let rect = Rect {
                left: project(r.left, composed.width, state.info.width),
                right: project(r.right, composed.width, state.info.width),
                top: project(r.top, composed.height, state.info.height),
                bottom: project(r.bottom, composed.height, state.info.height),
            };
            mark.paint(
                rect,
                &mut composed.bgra,
                composed.width,
                composed.height,
                true,
            );
        }
    }
    use base64::Engine as _;
    if let Ok(jpg) = crate::capture::encode_image(&composed, "jpg") {
        return Some(format!(
            "data:image/jpeg;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(jpg)
        ));
    }
    let png = crate::capture::encode_png(&composed).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

unsafe fn push_web_frame(window: HWND, state: &Review) {
    if let Some(url) = compose_frame_data_url(state) {
        crate::webview_host::post_json(
            window,
            &serde_json::json!({
                "type": "frame",
                "imageDataUrl": url,
                "displayed": state.displayed,
            }),
        );
    }
}

fn show_web(
    src: &Path,
    dest: &Path,
    gif: bool,
    clicks: &[super::zoom::Click],
) -> Result<(), String> {
    let info = trim::info(src, gif)?;
    let first = trim::thumbnail(src, gif, 0.0, info)?;
    let mut state = Box::new(Review {
        info,
        frame: first,
        anchor: None,
        mask: None,
        mask_time: (0.0, info.seconds),
        points: Vec::new(),
        ink: Default::default(),
        text: "标注".into(),
        displayed: 0.0,
        picking_focus: false,
        focus: (0.5, 0.5),
        command: 0,
        kind: trim::Kind::Redact,
        marks: Vec::new(),
        timeline_shots: Vec::new(),
        timeline_drag: None,
        scrub_target: None,
        rendered: false,
        web_queue: std::collections::VecDeque::new(),
    });
    unsafe {
        let class = w!("TapSnapNativeRecordingReview");
        let registration = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class,
            hbrBackground: (COLOR_BTNFACE + 1) as _,
            ..std::mem::zeroed()
        };
        if RegisterClassW(&registration) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let window = CreateWindowExW(
            0,
            class,
            w!("TapSnap · 录屏演播室与剪辑"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1080.min(GetSystemMetrics(SM_CXSCREEN)),
            720.min(GetSystemMetrics(SM_CYSCREEN)),
            null_mut(),
            null_mut(),
            registration.hInstance,
            (&mut *state as *mut Review).cast(),
        );
        if window.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let _window = ReviewWindow(window);
        crate::ui_theme::style_window(
            window,
            crate::ui_theme::CornerStyle::Round,
            crate::ui_theme::Backdrop::None,
        );
        let theme = if crate::ui_theme::is_dark_mode() {
            "dark"
        } else {
            "light"
        };
        let html = include_str!("ui_web/recording_review.html")
            .replace("__THEME__", theme)
            .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
        if !crate::webview_host::attach(
            window,
            html,
            Box::new(|win, raw| {
                let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
                    return;
                };
                let ptr = GetWindowLongPtrW(win, GWLP_USERDATA) as *mut Review;
                if !ptr.is_null() {
                    (*ptr).web_queue.push_back(val);
                    PostMessageW(win, WM_NULL, 0, 0);
                }
            }),
        ) {
            return Err("无法初始化录屏预览界面。".into());
        }

        let mut trim_start = 0.0_f64;
        let mut trim_end = info.seconds;
        let mut speed = 1.0_f64;
        let mut backdrop_idx = 0usize;
        let mut aspect_idx = 0usize;
        let mut easing_idx = 0usize;
        let mut zoom_scale = 1.5_f64;
        let mut auto_zoom = false;
        let mut volume = 100u16;
        let mut mono = false;
        let mut mute = false;
        let mut shots = Vec::<super::zoom::Shot>::new();
        let mut auto_shots = Vec::<super::zoom::Shot>::new();
        let mut status_text = String::from("就绪");
        let mut preview_path = None::<tempfile::TempPath>;
        let mut play = None::<Playback>;
        let mut gif_play = None::<(Instant, trim::GifPlayback, f64, f64, f64)>;
        let mut frame_times = None::<Vec<f64>>;

        let push_state = |win: HWND,
                          st: &Review,
                          trim_start: f64,
                          trim_end: f64,
                          speed: f64,
                          backdrop_idx: usize,
                          aspect_idx: usize,
                          easing_idx: usize,
                          zoom_scale: f64,
                          auto_zoom: bool,
                          volume: u16,
                          mono: bool,
                          mute: bool,
                          shots: &[super::zoom::Shot],
                          auto_shots: &[super::zoom::Shot],
                          status_text: &str| {
            let marks_json: Vec<serde_json::Value> = st
                .marks
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "label": m.kind.label(),
                        "start": m.start,
                        "end": m.end,
                    })
                })
                .collect();
            let shots_json: Vec<serde_json::Value> = st
                .timeline_shots
                .iter()
                .map(|s| serde_json::json!({ "start": s.start, "end": s.end, "scale": s.scale }))
                .collect();
            crate::webview_host::post_json(
                win,
                &serde_json::json!({
                    "type": "state",
                    "state": {
                        "gif": gif,
                        "width": info.width,
                        "height": info.height,
                        "seconds": info.seconds,
                        "displayed": st.displayed,
                        "trimStart": trim_start,
                        "trimEnd": trim_end,
                        "markStart": st.mask_time.0,
                        "markEnd": st.mask_time.1,
                        "text": st.text,
                        "hasDraft": st.mask.is_some(),
                        "marks": marks_json,
                        "shots": shots_json,
                        "manualShotCount": shots.len(),
                        "autoShotCount": auto_shots.len(),
                        "speed": speed,
                        "backdrop": backdrop_idx,
                        "aspect": aspect_idx,
                        "easing": easing_idx,
                        "zoomScale": zoom_scale,
                        "autoZoom": auto_zoom,
                        "volume": volume,
                        "mono": mono,
                        "mute": mute,
                        "status": status_text,
                    }
                }),
            );
        };

        push_web_frame(window, &state);
        push_state(
            window,
            &state,
            trim_start,
            trim_end,
            speed,
            backdrop_idx,
            aspect_idx,
            easing_idx,
            zoom_scale,
            auto_zoom,
            volume,
            mono,
            mute,
            &shots,
            &auto_shots,
            &status_text,
        );
        ShowWindow(window, SW_SHOWNORMAL);
        SetForegroundWindow(window);
        SetTimer(window, 1, 70, None);

        'outer: loop {
            let mut message = std::mem::zeroed();
            if GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
            if play.as_ref().is_some_and(|p| IsWindow(p.surface.0) == 0) {
                play.take();
            }
            if state.command == CANCEL {
                break;
            }
            if message.message == WM_TIMER && gif_play.is_some() {
                let (started, playback, offset, duration, sp) = gif_play.as_mut().unwrap();
                let sec = started.elapsed().as_secs_f64();
                if sec >= *duration {
                    gif_play = None;
                } else if let Ok(Some(frame)) = playback.advance_to(sec) {
                    state.rendered = true;
                    state.frame = frame;
                    state.displayed = sec * *sp + *offset;
                    push_web_frame(window, &state);
                }
            }
            while let Some(msg) = state.web_queue.pop_front() {
                let kind_str = msg["type"].as_str().unwrap_or("");
                let action = (|| -> Result<bool, String> {
                    match kind_str {
                        "cancel" => return Ok(true),
                        "seek" => {
                            gif_play = None;
                            let sec = msg["sec"]
                                .as_f64()
                                .unwrap_or(0.0)
                                .clamp(0.0, (info.seconds - 0.001).max(0.0));
                            state.rendered = false;
                            state.frame = trim::thumbnail(src, gif, sec, info)?;
                            state.displayed = sec;
                            push_web_frame(window, &state);
                        }
                        "step" => {
                            gif_play = None;
                            let dir = msg["dir"].as_i64().unwrap_or(1);
                            if frame_times.is_none() {
                                frame_times = Some(trim::frame_times(src, gif)?);
                            }
                            let times = frame_times.as_deref().unwrap();
                            let entered = state.displayed;
                            let next = if dir >= 0 {
                                times
                                    .get(times.partition_point(|&t| t <= entered + 0.0005))
                                    .or(times.last())
                                    .copied()
                            } else {
                                times
                                    .get(
                                        times
                                            .partition_point(|&t| t < entered - 0.0005)
                                            .saturating_sub(1),
                                    )
                                    .copied()
                            }
                            .unwrap_or(0.0);
                            let sec = next.clamp(0.0, (info.seconds - 0.001).max(0.0));
                            state.rendered = false;
                            state.frame = trim::thumbnail(src, gif, sec, info)?;
                            state.displayed = sec;
                            push_web_frame(window, &state);
                        }
                        "setTrim" => {
                            trim_start = msg["start"].as_f64().unwrap_or(trim_start);
                            trim_end = msg["end"].as_f64().unwrap_or(trim_end);
                        }
                        "setKind" => {
                            state.ink.get_mut().take();
                            state.kind = kind_from_index(msg["kind"].as_u64().unwrap_or(0) as usize);
                            push_web_frame(window, &state);
                        }
                        "setText" => {
                            state.ink.get_mut().take();
                            state.text = msg["text"].as_str().unwrap_or("").to_owned();
                            push_web_frame(window, &state);
                        }
                        "setMarkTime" => {
                            state.mask_time = (
                                msg["start"].as_f64().unwrap_or(0.0),
                                msg["end"].as_f64().unwrap_or(info.seconds),
                            );
                            push_web_frame(window, &state);
                        }
                        "setDraft" => {
                            if state.rendered {
                                gif_play = None;
                                state.frame = trim::thumbnail(src, gif, state.displayed, info)?;
                                state.rendered = false;
                            }
                            state.ink.get_mut().take();
                            state.points.clear();
                            if let Some(arr) = msg["points"].as_array() {
                                for pt in arr {
                                    if let Some(pair) = pt.as_array() {
                                        let nx = pair.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                                        let ny = pair.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                                        let px = ((nx.clamp(0.0, 1.0) * f64::from(info.width)).round() as i32)
                                            .min(info.width as i32 - 1);
                                        let py = ((ny.clamp(0.0, 1.0) * f64::from(info.height)).round() as i32)
                                            .min(info.height as i32 - 1);
                                        state.points.push((px, py));
                                    }
                                }
                            }
                            if let Some(&(x0, y0)) = state.points.first() {
                                let mut rect = Rect {
                                    left: x0,
                                    top: y0,
                                    right: x0,
                                    bottom: y0,
                                };
                                for &(px, py) in &state.points {
                                    rect.left = rect.left.min(px);
                                    rect.right = rect.right.max(px);
                                    rect.top = rect.top.min(py);
                                    rect.bottom = rect.bottom.max(py);
                                }
                                if state.kind.ink_tool().is_some() {
                                    rect.right = (rect.right + 1).min(info.width as i32);
                                    rect.bottom = (rect.bottom + 1).min(info.height as i32);
                                }
                                state.mask =
                                    (rect.right > rect.left && rect.bottom > rect.top).then_some(rect);
                            } else {
                                state.mask = None;
                            }
                            push_web_frame(window, &state);
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "addMark" => {
                            let mut mark = state.draft()?.ok_or("请先在预览图中拖动框选。")?;
                            mark.start = state.mask_time.0;
                            mark.end = state.mask_time.1;
                            trim::Edit {
                                style: Default::default(),
                                start: 0.0,
                                end: info.seconds,
                                marks: vec![mark.clone()],
                            }
                            .validate(info.seconds)?;
                            state.marks.push(mark);
                            state.mask = None;
                            status_text = format!("已添加 {} 条标注", state.marks.len());
                            push_web_frame(window, &state);
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "undoMark" => {
                            if state.mask.take().is_none() {
                                state.marks.pop();
                            }
                            status_text = format!("剩余 {} 条标注", state.marks.len());
                            push_web_frame(window, &state);
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "deleteMark" => {
                            let idx = msg["index"].as_u64().unwrap_or(usize::MAX as u64) as usize;
                            if idx < state.marks.len() {
                                state.marks.remove(idx);
                            }
                            push_web_frame(window, &state);
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "setStudio" => {
                            speed = msg["speed"].as_f64().unwrap_or(speed).clamp(0.25, 4.0);
                            backdrop_idx = msg["backdrop"].as_u64().unwrap_or(backdrop_idx as u64) as usize;
                            aspect_idx = msg["aspect"].as_u64().unwrap_or(aspect_idx as u64) as usize;
                            easing_idx = msg["easing"].as_u64().unwrap_or(easing_idx as u64) as usize;
                            zoom_scale = msg["zoomScale"].as_f64().unwrap_or(zoom_scale).clamp(1.15, 2.6);
                            auto_zoom = msg["autoZoom"].as_bool().unwrap_or(auto_zoom);
                            volume = msg["volume"].as_u64().unwrap_or(u64::from(volume)).min(200) as u16;
                            mono = msg["mono"].as_bool().unwrap_or(mono);
                            mute = msg["mute"].as_bool().unwrap_or(mute);
                            auto_shots = if auto_zoom {
                                super::zoom::automatic(clicks, info.seconds, zoom_scale)
                            } else {
                                Vec::new()
                            };
                            if auto_zoom && auto_shots.is_empty() {
                                status_text = "当前录屏没有可自动聚焦的点击".into();
                            } else {
                                status_text = format!(
                                    "{} 个自动镜头 · {} 个手动镜头",
                                    auto_shots.len(),
                                    shots.len()
                                );
                            }
                            state.timeline_shots = {
                                let mut all = shots.clone();
                                all.extend(auto_shots.iter().copied().filter(|a| {
                                    !shots.iter().any(|m| m.start < a.end && a.start < m.end)
                                }));
                                all
                            };
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "pickFocus" => {
                            let fx = msg["fx"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0);
                            let fy = msg["fy"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0);
                            shots.push(super::zoom::manual(
                                state.displayed,
                                info.seconds,
                                &shots,
                                zoom_scale,
                                fx,
                                fy,
                            )?);
                            state.timeline_shots = {
                                let mut all = shots.clone();
                                all.extend(auto_shots.iter().copied().filter(|a| {
                                    !shots.iter().any(|m| m.start < a.end && a.start < m.end)
                                }));
                                all
                            };
                            status_text = format!("已添加手动焦点镜头（共 {} 个）", shots.len());
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                            crate::webview_host::post_json(
                                window,
                                &serde_json::json!({ "type": "toast", "message": status_text }),
                            );
                        }
                        "undoZoom" => {
                            shots.pop();
                            state.timeline_shots = {
                                let mut all = shots.clone();
                                all.extend(auto_shots.iter().copied().filter(|a| {
                                    !shots.iter().any(|m| m.start < a.end && a.start < m.end)
                                }));
                                all
                            };
                            status_text = format!("手动镜头剩余 {} 个", shots.len());
                            push_state(
                                window, &state, trim_start, trim_end, speed, backdrop_idx,
                                aspect_idx, easing_idx, zoom_scale, auto_zoom, volume, mono, mute,
                                &shots, &auto_shots, &status_text,
                            );
                        }
                        "play" | "export" => {
                            if kind_str == "play" && gif_play.is_some() {
                                gif_play = None;
                                return Ok(false);
                            }
                            let mode = msg["mode"].as_str().unwrap_or("play");
                            let choice = trim::Edit {
                                style: super::studio::Style {
                                    speed,
                                    easing: easing_from_index(easing_idx),
                                    shots: {
                                        let mut all = shots.clone();
                                        all.extend(auto_shots.iter().copied().filter(|a| {
                                            !shots
                                                .iter()
                                                .any(|m| m.start < a.end && a.start < m.end)
                                        }));
                                        all
                                    },
                                    audio: if gif {
                                        Default::default()
                                    } else {
                                        super::studio::AudioEdits { volume, mono, mute }
                                    },
                                    backdrop: backdrop_from_index(backdrop_idx),
                                    aspect: aspect_from_index(aspect_idx),
                                    motion_blur: true,
                                },
                                start: trim_start,
                                end: trim_end,
                                marks: {
                                    let mut marks = state.marks.clone();
                                    if let Some(mut draft) = state.draft()? {
                                        draft.start = state.mask_time.0;
                                        draft.end = state.mask_time.1;
                                        marks.push(draft);
                                    }
                                    marks
                                },
                            };
                            choice.validate(info.seconds)?;
                            play.take();
                            gif_play.take();
                            preview_path.take();
                            if matches!(mode, "gifSave" | "gifCopy") {
                                if gif {
                                    return Err("请打开 MP4 录屏以转换 GIF。".into());
                                }
                                let fps = msg["gifFps"].as_u64().unwrap_or(15).clamp(1, 60) as u32;
                                let edge = msg["gifEdge"].as_u64().unwrap_or(1280).min(65535) as u32;
                                let target = if mode == "gifSave" {
                                    let Some(path) = choose_output(
                                        window,
                                        "TapSnap-录屏",
                                        "GIF 动图\0*.gif\0\0",
                                        "gif",
                                    )?
                                    else {
                                        return Ok(false);
                                    };
                                    Some(path)
                                } else {
                                    None
                                };
                                let directory = target
                                    .as_deref()
                                    .and_then(Path::parent)
                                    .map(Path::to_owned)
                                    .unwrap_or_else(std::env::temp_dir);
                                let animation = tempfile::Builder::new()
                                    .prefix("TapSnap-")
                                    .suffix(".gif")
                                    .tempfile_in(directory)
                                    .map_err(|e| e.to_string())?
                                    .into_temp_path();
                                gif_export::convert(src, &animation, fps, edge, &choice)?;
                                if let Some(target) = target {
                                    animation.persist(target).map_err(|e| e.to_string())?;
                                    status_text = "GIF 已保存".into();
                                } else {
                                    copy_file(&animation, window)?;
                                    animation.keep().map_err(|e| e.to_string())?;
                                    status_text = "GIF 已复制".into();
                                }
                                crate::webview_host::post_json(
                                    window,
                                    &serde_json::json!({ "type": "toast", "message": status_text }),
                                );
                                return Ok(false);
                            }
                            let output = tempfile::Builder::new()
                                .suffix(if gif { ".gif" } else { ".mp4" })
                                .tempfile_in(dest.parent().unwrap_or(Path::new(".")))
                                .map_err(|e| e.to_string())?
                                .into_temp_path();
                            trim::export(src, &output, gif, info, &choice)?;
                            if kind_str == "play" {
                                if gif {
                                    gif_play = Some((
                                        Instant::now(),
                                        trim::GifPlayback::new(&output)?,
                                        choice.start,
                                        (choice.end - choice.start) / choice.style.speed,
                                        choice.style.speed,
                                    ));
                                } else {
                                    play = Some(Playback::open(&output, window)?);
                                }
                                preview_path = Some(output);
                            } else {
                                output.persist(dest).map_err(|e| e.to_string())?;
                                if mode == "copy" {
                                    copy_file(dest, window)?;
                                }
                                return Ok(true);
                            }
                        }
                        _ => {}
                    }
                    Ok(false)
                })();
                match action {
                    Ok(true) => break 'outer,
                    Ok(false) => {}
                    Err(error) => {
                        gif_play = None;
                        crate::webview_host::post_json(
                            window,
                            &serde_json::json!({ "type": "toast", "message": error, "error": true }),
                        );
                    }
                }
            }
        }
        KillTimer(window, 1);
    }
    Ok(())
}
