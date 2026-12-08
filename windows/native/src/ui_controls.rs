use crate::ui_theme::is_dark_mode;
use std::cell::RefCell;
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{
                Common::{
                    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F,
                    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
                },
                D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
                D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
                D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT,
            },
            DirectWrite::{
                DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
                DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{HWND as SysHwnd, LPARAM, LRESULT, POINT as SysPoint, RECT as SysRect, WPARAM},
    Graphics::Gdi::{
        CreateSolidBrush, DeleteObject, FillRect, SetBkColor, SetBkMode, SetTextColor, HBRUSH,
        HDC as SysHdc, TRANSPARENT,
    },
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_SELECTED},
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, WM_CTLCOLORBTN,
            WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
        },
    },
};

/// Adaptive Windows 11 Fluent / macOS Liquid Glass color tokens.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct Palette {
    pub dark: bool,
    pub canvas: D2D1_COLOR_F,
    pub sidebar: D2D1_COLOR_F,
    pub card: D2D1_COLOR_F,
    pub card_hover: D2D1_COLOR_F,
    pub card_border: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub text: D2D1_COLOR_F,
    pub muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_soft: D2D1_COLOR_F,
    pub success: D2D1_COLOR_F,
    pub success_soft: D2D1_COLOR_F,
    pub warning: D2D1_COLOR_F,
    pub warning_soft: D2D1_COLOR_F,
    pub danger: D2D1_COLOR_F,
    pub toggle_off: D2D1_COLOR_F,
    pub canvas_cref: u32,
    pub surface_cref: u32,
    pub text_cref: u32,
    pub muted_cref: u32,
}

#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

#[inline]
const fn cref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

impl Palette {
    pub fn current() -> Self {
        if is_dark_mode() {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub const fn dark() -> Self {
        Self {
            dark: true,
            canvas: rgba(24, 26, 32, 1.0),
            sidebar: rgba(18, 20, 26, 1.0),
            card: rgba(33, 36, 45, 1.0),
            card_hover: rgba(42, 46, 57, 1.0),
            card_border: rgba(255, 255, 255, 0.09),
            divider: rgba(255, 255, 255, 0.07),
            text: rgba(243, 245, 249, 0.96),
            muted: rgba(154, 163, 181, 0.92),
            accent: rgba(10, 132, 255, 1.0),
            accent_hover: rgba(40, 150, 255, 1.0),
            accent_soft: rgba(10, 132, 255, 0.18),
            success: rgba(48, 209, 88, 1.0),
            success_soft: rgba(48, 209, 88, 0.16),
            warning: rgba(255, 159, 10, 1.0),
            warning_soft: rgba(255, 159, 10, 0.16),
            danger: rgba(255, 69, 58, 1.0),
            toggle_off: rgba(74, 80, 96, 1.0),
            canvas_cref: cref(24, 26, 32),
            surface_cref: cref(33, 36, 45),
            text_cref: cref(243, 245, 249),
            muted_cref: cref(154, 163, 181),
        }
    }

    pub const fn light() -> Self {
        Self {
            dark: false,
            canvas: rgba(245, 246, 250, 1.0),
            sidebar: rgba(235, 238, 245, 1.0),
            card: rgba(255, 255, 255, 1.0),
            card_hover: rgba(242, 245, 251, 1.0),
            card_border: rgba(18, 26, 45, 0.09),
            divider: rgba(18, 26, 45, 0.07),
            text: rgba(24, 28, 38, 0.96),
            muted: rgba(100, 110, 130, 0.95),
            accent: rgba(0, 122, 255, 1.0),
            accent_hover: rgba(22, 136, 255, 1.0),
            accent_soft: rgba(0, 122, 255, 0.12),
            success: rgba(36, 178, 72, 1.0),
            success_soft: rgba(36, 178, 72, 0.12),
            warning: rgba(226, 132, 0, 1.0),
            warning_soft: rgba(226, 132, 0, 0.13),
            danger: rgba(230, 52, 42, 1.0),
            toggle_off: rgba(198, 204, 216, 1.0),
            canvas_cref: cref(245, 246, 250),
            surface_cref: cref(255, 255, 255),
            text_cref: cref(24, 28, 38),
            muted_cref: cref(100, 110, 130),
        }
    }
}

/// Cached GDI brushes for Win32 `WM_CTLCOLOR*` & `WM_ERASEBKGND` adaptive dark/light theming.
struct ThemeBrushes {
    dark: bool,
    canvas: HBRUSH,
    surface: HBRUSH,
}

impl Drop for ThemeBrushes {
    fn drop(&mut self) {
        unsafe {
            if !self.canvas.is_null() {
                DeleteObject(self.canvas.cast());
            }
            if !self.surface.is_null() {
                DeleteObject(self.surface.cast());
            }
        }
    }
}

fn brushes() -> (bool, HBRUSH, HBRUSH) {
    thread_local! {
        static CACHE: RefCell<Option<ThemeBrushes>> = const { RefCell::new(None) };
    }
    let dark = is_dark_mode();
    CACHE.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.as_ref().is_none_or(|b| b.dark != dark) {
            let p = if dark { Palette::dark() } else { Palette::light() };
            let canvas = unsafe { CreateSolidBrush(p.canvas_cref) };
            let surface = unsafe { CreateSolidBrush(p.surface_cref) };
            *guard = Some(ThemeBrushes {
                dark,
                canvas,
                surface,
            });
        }
        let b = guard.as_ref().unwrap();
        (b.dark, b.canvas, b.surface)
    })
}

/// Handles `WM_CTLCOLORSTATIC`, `WM_CTLCOLORBTN`, `WM_CTLCOLOREDIT`, `WM_CTLCOLORLISTBOX`
/// so native Win32 dialogs seamlessly adopt the dark/light palette.
pub unsafe fn handle_ctlcolor(msg: u32, w: WPARAM) -> Option<LRESULT> {
    let (dark, canvas, surface) = brushes();
    let p = if dark { Palette::dark() } else { Palette::light() };
    let dc = w as SysHdc;
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            SetTextColor(dc, p.text_cref);
            SetBkColor(dc, p.canvas_cref);
            SetBkMode(dc, TRANSPARENT as i32);
            Some(canvas as LRESULT)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            SetTextColor(dc, p.text_cref);
            SetBkColor(dc, p.surface_cref);
            Some(surface as LRESULT)
        }
        _ => None,
    }
}

pub unsafe fn erase_canvas(dc: SysHdc, client: SysRect) {
    let (_, canvas, _) = brushes();
    FillRect(dc, &client, canvas);
}

/// Renders a `BS_OWNERDRAW` Win32 button via Direct2D as a modern rounded Apple/Fluent button
/// (vibrant blue accent for `primary`, crisp card pill with subtle border for secondary) that
/// looks clean on both Windows 10 and Windows 11.
pub unsafe fn draw_owner_button(owner: SysHwnd, lparam: LPARAM, primary: bool) -> bool {
    let d = &*(lparam as *const DRAWITEMSTRUCT);
    if d.hDC.is_null() || d.hwndItem.is_null() {
        return false;
    }
    let dpi = GetDpiForWindow(owner).max(96);
    let len = GetWindowTextLengthW(d.hwndItem).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let got = GetWindowTextW(d.hwndItem, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let label = String::from_utf16_lossy(&buf[..got]);
    let disabled = (d.itemState & ODS_DISABLED) != 0;
    let pressed = (d.itemState & ODS_SELECTED) != 0;
    let mut hovered = pressed;
    if !hovered && !disabled {
        let mut cursor = SysPoint { x: 0, y: 0 };
        let mut wr: SysRect = std::mem::zeroed();
        if GetCursorPos(&mut cursor) != 0 && GetWindowRect(d.hwndItem, &mut wr) != 0 {
            hovered = cursor.x >= wr.left
                && cursor.x < wr.right
                && cursor.y >= wr.top
                && cursor.y < wr.bottom;
        }
    }
    let w = (d.rcItem.right - d.rcItem.left).max(1) as f32;
    let h = (d.rcItem.bottom - d.rcItem.top).max(1) as f32;
    paint_d2d(d.hDC, d.rcItem, dpi, |ui| {
        ui.fill_rect(
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            },
            ui.palette.canvas,
        );
        let inset = if pressed { 1.5 } else { 0.5 };
        ui.draw_button(
            D2D_RECT_F {
                left: inset,
                top: inset,
                right: (w - inset).max(inset + 1.0),
                bottom: (h - inset).max(inset + 1.0),
            },
            &label,
            if primary {
                ButtonTone::Primary
            } else {
                ButtonTone::Secondary
            },
            hovered,
            disabled,
        );
    })
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Subtle,
}

/// Immediate-mode Direct2D surface for building smooth, high-DPI native panels
/// (Settings Center, Live LongShot Preview, OCR Image Viewer, Gallery Cards, Video Studio).
pub struct UiCanvas<'a> {
    pub rt: &'a ID2D1RenderTarget,
    dwrite: &'a IDWriteFactory,
    pub palette: Palette,
    pub scale: f32,
}

impl<'a> UiCanvas<'a> {
    pub fn dp(&self, v: f32) -> f32 {
        v * self.scale
    }

    pub unsafe fn fill_rect(&self, r: D2D_RECT_F, color: D2D1_COLOR_F) {
        if let Ok(b) = self.rt.CreateSolidColorBrush(&color, None) {
            self.rt.FillRectangle(&r, &b);
        }
    }

    pub unsafe fn fill_rounded(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
        if let Ok(b) = self.rt.CreateSolidColorBrush(&color, None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            };
            self.rt.FillRoundedRectangle(&rr, &b);
        }
    }

    pub unsafe fn stroke_rounded(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F, width: f32) {
        if let Ok(b) = self.rt.CreateSolidColorBrush(&color, None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: radius,
                radiusY: radius,
            };
            self.rt.DrawRoundedRectangle(&rr, &b, width, None);
        }
    }

    pub unsafe fn draw_line(&self, a: D2D_POINT_2F, b: D2D_POINT_2F, color: D2D1_COLOR_F, width: f32) {
        if let Ok(br) = self.rt.CreateSolidColorBrush(&color, None) {
            self.rt.DrawLine(a, b, &br, width, None);
        }
    }

    pub unsafe fn draw_card(&self, r: D2D_RECT_F, radius_dip: f32) {
        let rad = self.dp(radius_dip);
        // Subtle ambient elevation shadow
        let sh_alpha = if self.palette.dark { 0.22 } else { 0.06 };
        let sh = D2D_RECT_F {
            left: r.left,
            top: r.top + self.dp(1.5),
            right: r.right,
            bottom: r.bottom + self.dp(2.5),
        };
        self.fill_rounded(sh, rad, rgba(0, 0, 0, sh_alpha));
        self.fill_rounded(r, rad, self.palette.card);
        self.stroke_rounded(r, rad, self.palette.card_border, 1.0);
    }

    pub unsafe fn draw_text(
        &self,
        text: &str,
        r: D2D_RECT_F,
        size_dip: f32,
        weight: u32, // 0=normal, 1=semibold, 2=bold
        align: Align,
        color: D2D1_COLOR_F,
        wrap: bool,
    ) {
        let w = match weight {
            2 => DWRITE_FONT_WEIGHT_BOLD,
            1 => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            _ => DWRITE_FONT_WEIGHT_NORMAL,
        };
        let Ok(fmt): Result<IDWriteTextFormat, _> = self.dwrite.CreateTextFormat(
            &HSTRING::from("Microsoft YaHei UI"),
            None,
            w,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            self.dp(size_dip).max(10.0),
            &HSTRING::from("zh-CN"),
        ) else {
            return;
        };
        let _ = fmt.SetTextAlignment(match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = fmt.SetParagraphAlignment(if wrap {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        });
        let _ = fmt.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
        let Ok(br) = self.rt.CreateSolidColorBrush(&color, None) else {
            return;
        };
        let u16s: Vec<u16> = text.encode_utf16().collect();
        self.rt.DrawText(
            &u16s,
            &fmt,
            &r,
            &br,
            if wrap {
                D2D1_DRAW_TEXT_OPTIONS_CLIP
            } else {
                D2D1_DRAW_TEXT_OPTIONS_NONE
            },
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    pub unsafe fn draw_toggle(&self, right_x: f32, center_y: f32, on: bool, hovered: bool) -> D2D_RECT_F {
        let w = self.dp(40.0);
        let h = self.dp(22.0);
        let r = D2D_RECT_F {
            left: right_x - w,
            top: center_y - h * 0.5,
            right: right_x,
            bottom: center_y + h * 0.5,
        };
        let track = if on {
            if hovered {
                self.palette.accent_hover
            } else {
                self.palette.accent
            }
        } else if hovered {
            if self.palette.dark {
                rgba(94, 102, 120, 1.0)
            } else {
                rgba(178, 186, 200, 1.0)
            }
        } else {
            self.palette.toggle_off
        };
        self.fill_rounded(r, h * 0.5, track);
        let pad = self.dp(3.0);
        let knob_r = (h - pad * 2.0) * 0.5;
        let cx = if on {
            r.right - pad - knob_r
        } else {
            r.left + pad + knob_r
        };
        if let Ok(white) = self.rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None) {
            let e = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: center_y },
                radiusX: knob_r,
                radiusY: knob_r,
            };
            self.rt.FillEllipse(&e, &white);
        }
        r
    }

    pub unsafe fn draw_button(
        &self,
        r: D2D_RECT_F,
        label: &str,
        tone: ButtonTone,
        hovered: bool,
        disabled: bool,
    ) {
        let rad = self.dp(7.0);
        let (bg, border, fg) = match tone {
            ButtonTone::Primary => {
                let c = if disabled {
                    rgba(10, 132, 255, 0.45)
                } else if hovered {
                    self.palette.accent_hover
                } else {
                    self.palette.accent
                };
                (c, None, rgba(255, 255, 255, 1.0))
            }
            ButtonTone::Secondary => {
                let c = if hovered && !disabled {
                    self.palette.card_hover
                } else {
                    self.palette.card
                };
                let rim = if self.palette.dark {
                    rgba(255, 255, 255, 0.15)
                } else {
                    rgba(18, 26, 45, 0.16)
                };
                (
                    c,
                    Some(rim),
                    if disabled {
                        self.palette.muted
                    } else {
                        self.palette.text
                    },
                )
            }
            ButtonTone::Subtle => {
                let c = if hovered && !disabled {
                    self.palette.accent_soft
                } else {
                    rgba(0, 0, 0, 0.0)
                };
                (c, None, self.palette.accent)
            }
        };
        if bg.a > 0.0 {
            self.fill_rounded(r, rad, bg);
        }
        if let Some(b) = border {
            self.stroke_rounded(r, rad, b, 1.0);
        }
        self.draw_text(
            label,
            r,
            12.5,
            if matches!(tone, ButtonTone::Primary) { 1 } else { 0 },
            Align::Center,
            fg,
            false,
        );
    }

    pub unsafe fn draw_badge(
        &self,
        r: D2D_RECT_F,
        label: &str,
        bg: D2D1_COLOR_F,
        fg: D2D1_COLOR_F,
    ) {
        let rad = (r.bottom - r.top) * 0.5;
        self.fill_rounded(r, rad, bg);
        self.draw_text(label, r, 11.0, 1, Align::Center, fg, false);
    }

    pub unsafe fn draw_progress(&self, r: D2D_RECT_F, fraction: Option<f32>) {
        let h = r.bottom - r.top;
        let rad = h * 0.5;
        self.fill_rounded(r, rad, self.palette.divider);
        let fill_frac = fraction.unwrap_or(0.35).clamp(0.04, 1.0);
        let fill = D2D_RECT_F {
            left: r.left,
            top: r.top,
            right: r.left + (r.right - r.left) * fill_frac,
            bottom: r.bottom,
        };
        self.fill_rounded(fill, rad, self.palette.accent);
    }

    pub unsafe fn draw_bgra(&self, dst: D2D_RECT_F, width: u32, height: u32, bgra: &[u8]) {
        if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
            return;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = D2D_SIZE_U { width, height };
        if let Ok(bitmap) = self
            .rt
            .CreateBitmap(size, Some(bgra.as_ptr().cast()), width * 4, &props)
        {
            self.rt.DrawBitmap(
                &bitmap,
                Some(&dst),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
}

struct SharedSurface {
    target: ID2D1DCRenderTarget,
    dwrite: IDWriteFactory,
    _factory: ID2D1Factory,
}

impl SharedSurface {
    fn new() -> Option<Self> {
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dwrite: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let target = factory.CreateDCRenderTarget(&props).ok()?;
            Some(Self {
                _factory: factory,
                dwrite,
                target,
            })
        }
    }
}

thread_local! {
    static SURFACE: RefCell<Option<SharedSurface>> = const { RefCell::new(None) };
}

/// Releases thread-local Direct2D/DirectWrite COM interfaces cleanly before process exit.
pub fn shutdown() {
    let _ = SURFACE.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            *guard = None;
        }
    });
}

/// Runs a Direct2D immediate-mode paint closure bound to `(dc, client)` with adaptive theme & DPI.
pub unsafe fn paint_d2d(
    dc: SysHdc,
    client: SysRect,
    dpi: u32,
    draw: impl FnOnce(&UiCanvas<'_>),
) -> bool {
    SURFACE.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.is_none() {
            *guard = SharedSurface::new();
        }
        let Some(surf) = guard.as_ref() else {
            return false;
        };
        let rect = RECT {
            left: client.left,
            top: client.top,
            right: client.right,
            bottom: client.bottom,
        };
        if surf.target.BindDC(HDC(dc), &rect).is_err() {
            return false;
        }
        let Ok(rt): Result<ID2D1RenderTarget, _> = surf.target.cast() else {
            return false;
        };
        rt.BeginDraw();
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let identity = windows::Foundation::Numerics::Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: 0.0,
            M32: 0.0,
        };
        rt.SetTransform(&identity);
        let canvas = UiCanvas {
            rt: &rt,
            dwrite: &surf.dwrite,
            palette: Palette::current(),
            scale: dpi.max(96) as f32 / 96.0,
        };
        draw(&canvas);
        if rt.EndDraw(None, None).is_err() {
            drop(rt);
            *guard = None;
            return false;
        }
        true
    })
}
