use std::{cell::RefCell, f32::consts::PI, mem, ptr};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{
                Common::{
                    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
                    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
                    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
                },
                D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
                ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE,
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LINE_JOIN_ROUND,
                D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
                D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            },
            DirectWrite::{
                DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_WORD_WRAPPING_NO_WRAP,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC,
        },
    },
};
use windows_sys::Win32::Foundation::{POINT as SysPoint, RECT as SysRect};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiAlphaBlend, GdiFlush,
    SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HDC as SysHdc, SRCCOPY,
};

struct D2DContext {
    round_stroke: ID2D1StrokeStyle,
    dc_target: ID2D1DCRenderTarget,
    dwrite: IDWriteFactory,
    factory: ID2D1Factory,
}

impl D2DContext {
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
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let dc_target = factory.CreateDCRenderTarget(&props).ok()?;
            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 4.0,
                ..Default::default()
            };
            let round_stroke = factory.CreateStrokeStyle(&stroke_props, None).ok()?;
            Some(Self {
                factory,
                dwrite,
                dc_target,
                round_stroke,
            })
        }
    }

    fn text_format(&self, size: f32, bold: bool, centered: bool) -> Option<IDWriteTextFormat> {
        unsafe {
            let weight = if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    &HSTRING::from("Microsoft YaHei UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size.max(10.0),
                    &HSTRING::from("zh-CN"),
                )
                .ok()?;
            let _ = fmt.SetTextAlignment(if centered {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            Some(fmt)
        }
    }
}

thread_local! {
    static CTX: RefCell<Option<D2DContext>> = const { RefCell::new(None) };
}

/// Releases thread-local Direct2D/DirectWrite COM interfaces cleanly before process exit.
pub fn shutdown() {
    let _ = CTX.try_with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            *guard = None;
        }
    });
}

fn intersect_rect(a: SysRect, b: SysRect) -> SysRect {
    SysRect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

fn expand_rect(r: SysRect, pad: i32) -> SysRect {
    SysRect {
        left: r.left.saturating_sub(pad),
        top: r.top.saturating_sub(pad),
        right: r.right.saturating_add(pad),
        bottom: r.bottom.saturating_add(pad),
    }
}

fn with_d2d<R>(
    dc: SysHdc,
    clip: SysRect,
    draw: impl FnOnce(&D2DContext, &ID2D1RenderTarget) -> R,
) -> Option<R> {
    with_d2d_mode(dc, clip, false, draw)
}

fn with_d2d_mode<R>(
    dc: SysHdc,
    clip: SysRect,
    opaque: bool,
    draw: impl FnOnce(&D2DContext, &ID2D1RenderTarget) -> R,
) -> Option<R> {
    let w = clip.right.saturating_sub(clip.left);
    let h = clip.bottom.saturating_sub(clip.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    CTX.with(|slot| {
        let mut guard = slot.borrow_mut();
        if guard.is_none() {
            *guard = D2DContext::new();
        }
        let ctx = guard.as_ref()?;
        unsafe {
            // Render Direct2D into a tight 32-bpp PARGB scratch DIBSection, then composite
            // onto the caller's GDI DC with GdiAlphaBlend (or BitBlt for opaque frames).
            // Binding ID2D1DCRenderTarget directly to a GDI DC overwrites existing GDI pixels
            // with SRCCOPY on EndDraw instead of alpha-blending over them.
            let scratch_dc = CreateCompatibleDC(dc);
            if scratch_dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = ptr::null_mut();
            let scratch_bmp =
                CreateDIBSection(scratch_dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if scratch_bmp.is_null() || bits.is_null() {
                if !scratch_bmp.is_null() {
                    DeleteObject(scratch_bmp);
                }
                DeleteDC(scratch_dc);
                return None;
            }
            let old_bmp = SelectObject(scratch_dc, scratch_bmp);
            if old_bmp.is_null() {
                DeleteObject(scratch_bmp);
                DeleteDC(scratch_dc);
                return None;
            }
            ptr::write_bytes(bits.cast::<u8>(), 0, (w as usize) * (h as usize) * 4);

            let local_rect = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let result = (|| -> Option<R> {
                ctx.dc_target.BindDC(HDC(scratch_dc), &local_rect).ok()?;
                let rt: ID2D1RenderTarget = ctx.dc_target.cast().ok()?;
                rt.BeginDraw();
                rt.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                if !opaque {
                    // ClearType cannot preserve premultiplied alpha on transparent PARGB scratch DIBs
                    // when composited via GdiAlphaBlend(AC_SRC_ALPHA); grayscale guarantees crisp alpha.
                    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                }
                let shift = windows::Foundation::Numerics::Matrix3x2 {
                    M11: 1.0,
                    M12: 0.0,
                    M21: 0.0,
                    M22: 1.0,
                    M31: -(clip.left as f32),
                    M32: -(clip.top as f32),
                };
                rt.SetTransform(&shift);
                let out = draw(ctx, &rt);
                if rt.EndDraw(None, None).is_err() {
                    drop(rt);
                    return None;
                }
                GdiFlush();
                let blitted = if opaque {
                    BitBlt(dc, clip.left, clip.top, w, h, scratch_dc, 0, 0, SRCCOPY) != 0
                } else {
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    GdiAlphaBlend(
                        dc,
                        clip.left,
                        clip.top,
                        w,
                        h,
                        scratch_dc,
                        0,
                        0,
                        w,
                        h,
                        blend,
                    ) != 0
                };
                blitted.then_some(out)
            })();

            SelectObject(scratch_dc, old_bmp);
            DeleteObject(scratch_bmp);
            DeleteDC(scratch_dc);
            if result.is_none() {
                *guard = None;
            }
            result
        }
    })
}

#[inline]
pub fn color_from_colorref(colorref: u32, alpha: f32) -> D2D1_COLOR_F {
    let r = (colorref & 0xff) as f32 / 255.0;
    let g = ((colorref >> 8) & 0xff) as f32 / 255.0;
    let b = ((colorref >> 16) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r, g, b, a: alpha }
}

#[inline]
pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
}

#[inline]
fn pt(p: SysPoint) -> D2D_POINT_2F {
    D2D_POINT_2F {
        x: p.x as f32,
        y: p.y as f32,
    }
}

#[inline]
fn rect_f(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

#[derive(Clone, Copy)]
pub enum VectorMarkKind {
    Arrow,
    Line,
    Pen,
    Highlight,
    Box,
    Ellipse,
    Polygon,
    Number,
    Text,
    Watermark,
    PathTag,
}

/// Draws a single vector annotation using hardware anti-aliased Direct2D + DirectWrite.
/// Returns `true` if Direct2D rendered the mark, or `false` to fall back to GDI.
pub unsafe fn draw_vector_mark(
    dc: SysHdc,
    canvas: SysRect,
    offset_x: f32,
    offset_y: f32,
    kind: VectorMarkKind,
    points: &[SysPoint],
    text: &str,
    colorref: u32,
    width: i32,
    font_size: i32,
) -> bool {
    if points.is_empty() {
        return false;
    }
    let ox = offset_x;
    let oy = offset_y;
    let to_pt = |p: SysPoint| D2D_POINT_2F {
        x: p.x as f32 - ox,
        y: p.y as f32 - oy,
    };

    with_d2d(dc, canvas, |ctx, rt| -> bool {
        let start = to_pt(points[0]);
        let end = to_pt(*points.last().unwrap_or(&points[0]));
        let left = start.x.min(end.x);
        let top = start.y.min(end.y);
        let right = start.x.max(end.x);
        let bottom = start.y.max(end.y);
        let stroke_w = (width.max(1)) as f32;

        match kind {
            VectorMarkKind::Box => {
                let Ok(brush) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                let rr = D2D1_ROUNDED_RECT {
                    rect: rect_f(left, top, right, bottom),
                    radiusX: 3.0,
                    radiusY: 3.0,
                };
                rt.DrawRoundedRectangle(&rr, &brush, stroke_w, &ctx.round_stroke);
                true
            }
            VectorMarkKind::Ellipse => {
                let Ok(brush) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                let ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: (left + right) * 0.5,
                        y: (top + bottom) * 0.5,
                    },
                    radiusX: ((right - left) * 0.5).max(0.5),
                    radiusY: ((bottom - top) * 0.5).max(0.5),
                };
                rt.DrawEllipse(&ellipse, &brush, stroke_w, &ctx.round_stroke);
                true
            }
            VectorMarkKind::Line => {
                let Ok(brush) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                rt.DrawLine(start, end, &brush, stroke_w, &ctx.round_stroke);
                true
            }
            VectorMarkKind::Pen | VectorMarkKind::Highlight => {
                let alpha = if matches!(kind, VectorMarkKind::Highlight) {
                    0.36
                } else {
                    1.0
                };
                let w = if matches!(kind, VectorMarkKind::Highlight) {
                    (stroke_w * 4.5).max(12.0)
                } else {
                    stroke_w
                };
                let Ok(brush) =
                    rt.CreateSolidColorBrush(&color_from_colorref(colorref, alpha), None)
                else {
                    return false;
                };
                if points.len() == 1 {
                    let dot = D2D1_ELLIPSE {
                        point: start,
                        radiusX: w * 0.5,
                        radiusY: w * 0.5,
                    };
                    rt.FillEllipse(&dot, &brush);
                    return true;
                }
                let Ok(geo) = ctx.factory.CreatePathGeometry() else {
                    return false;
                };
                let Ok(sink) = geo.Open() else {
                    return false;
                };
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                for &p in points.iter().skip(1) {
                    sink.AddLine(to_pt(p));
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_err() {
                    return false;
                }
                rt.DrawGeometry(&geo, &brush, w, &ctx.round_stroke);
                true
            }
            VectorMarkKind::Polygon => {
                if points.len() < 3 {
                    return true;
                }
                let Ok(brush) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                let Ok(geo) = ctx.factory.CreatePathGeometry() else {
                    return false;
                };
                let Ok(sink) = geo.Open() else {
                    return false;
                };
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                for &p in points.iter().skip(1) {
                    sink.AddLine(to_pt(p));
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_err() {
                    return false;
                }
                rt.DrawGeometry(&geo, &brush, stroke_w, &ctx.round_stroke);
                true
            }
            VectorMarkKind::Arrow | VectorMarkKind::PathTag => {
                let Ok(brush) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                let prev = points
                    .get(points.len().saturating_sub(2))
                    .copied()
                    .map(to_pt)
                    .unwrap_or(start);
                let dx = end.x - prev.x;
                let dy = end.y - prev.y;
                let dist = dx.hypot(dy);
                let head_len = (stroke_w * 3.8).clamp(11.0, 26.0).min(dist * 0.65);
                let head_half_w = head_len * 0.48;
                let angle = dy.atan2(dx);

                // Draw shaft stopping cleanly inside the arrowhead base so it never pokes through.
                if points.len() == 2 && dist > head_len * 0.7 {
                    let shaft_end = D2D_POINT_2F {
                        x: end.x - (head_len * 0.72) * angle.cos(),
                        y: end.y - (head_len * 0.72) * angle.sin(),
                    };
                    rt.DrawLine(start, shaft_end, &brush, stroke_w, &ctx.round_stroke);
                } else if points.len() > 1 {
                    let Ok(geo) = ctx.factory.CreatePathGeometry() else {
                        return false;
                    };
                    let Ok(sink) = geo.Open() else {
                        return false;
                    };
                    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                    for &p in points.iter().skip(1) {
                        sink.AddLine(to_pt(p));
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        rt.DrawGeometry(&geo, &brush, stroke_w, &ctx.round_stroke);
                    }
                }

                // Filled tapered vector arrowhead.
                if dist > 2.0 {
                    let base = D2D_POINT_2F {
                        x: end.x - head_len * angle.cos(),
                        y: end.y - head_len * angle.sin(),
                    };
                    let perp_x = -angle.sin();
                    let perp_y = angle.cos();
                    let left_wing = D2D_POINT_2F {
                        x: base.x + perp_x * head_half_w,
                        y: base.y + perp_y * head_half_w,
                    };
                    let right_wing = D2D_POINT_2F {
                        x: base.x - perp_x * head_half_w,
                        y: base.y - perp_y * head_half_w,
                    };
                    let notch = D2D_POINT_2F {
                        x: end.x - head_len * 0.78 * angle.cos(),
                        y: end.y - head_len * 0.78 * angle.sin(),
                    };
                    if let Ok(head) = ctx.factory.CreatePathGeometry() {
                        if let Ok(sink) = head.Open() {
                            sink.BeginFigure(end, D2D1_FIGURE_BEGIN_FILLED);
                            sink.AddLine(left_wing);
                            sink.AddLine(notch);
                            sink.AddLine(right_wing);
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            if sink.Close().is_ok() {
                                rt.FillGeometry(&head, &brush, None);
                            }
                        }
                    }
                }
                true
            }
            VectorMarkKind::Number => {
                let radius = ((font_size / 2 + 5).max(12)) as f32;
                let shadow = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: start.x,
                        y: start.y + 1.5,
                    },
                    radiusX: radius + 1.0,
                    radiusY: radius + 1.0,
                };
                if let Ok(sh_brush) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.28), None) {
                    rt.FillEllipse(&shadow, &sh_brush);
                }
                let circle = D2D1_ELLIPSE {
                    point: start,
                    radiusX: radius,
                    radiusY: radius,
                };
                let Ok(fill) = rt.CreateSolidColorBrush(&color_from_colorref(colorref, 1.0), None)
                else {
                    return false;
                };
                rt.FillEllipse(&circle, &fill);
                if let Ok(ring) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.92), None) {
                    rt.DrawEllipse(&circle, &ring, 1.6, None);
                }
                if let Some(fmt) = ctx.text_format((radius * 1.1).max(11.0), true, true) {
                    if let Ok(white) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None) {
                        let u16s: Vec<u16> = text.encode_utf16().collect();
                        let area = rect_f(
                            start.x - radius,
                            start.y - radius,
                            start.x + radius,
                            start.y + radius,
                        );
                        rt.DrawText(
                            &u16s,
                            &fmt,
                            &area,
                            &white,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                }
                true
            }
            VectorMarkKind::Text | VectorMarkKind::Watermark => {
                let is_watermark = matches!(kind, VectorMarkKind::Watermark);
                let alpha = if is_watermark { 0.42 } else { 1.0 };
                let Some(fmt) = ctx.text_format(font_size.max(12) as f32, false, false) else {
                    return false;
                };
                let Ok(brush) =
                    rt.CreateSolidColorBrush(&color_from_colorref(colorref, alpha), None)
                else {
                    return false;
                };
                let u16s: Vec<u16> = text.encode_utf16().collect();
                if is_watermark {
                    let prev = {
                        let mut m = Default::default();
                        rt.GetTransform(&mut m);
                        m
                    };
                    let rad = -20.0 * PI / 180.0;
                    let (sin, cos) = rad.sin_cos();
                    let rot = windows::Foundation::Numerics::Matrix3x2 {
                        M11: cos,
                        M12: sin,
                        M21: -sin,
                        M22: cos,
                        M31: start.x - start.x * cos + start.y * sin + prev.M31,
                        M32: start.y - start.x * sin - start.y * cos + prev.M32,
                    };
                    rt.SetTransform(&rot);
                    let area = rect_f(start.x, start.y, start.x + 2000.0, start.y + font_size as f32 * 2.0);
                    rt.DrawText(
                        &u16s,
                        &fmt,
                        &area,
                        &brush,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    rt.SetTransform(&prev);
                } else {
                    // Subtle readability drop shadow behind annotation text.
                    let area = rect_f(start.x, start.y, start.x + 2000.0, start.y + font_size as f32 * 1.6);
                    if let Ok(shadow) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.35), None) {
                        let sh_area = rect_f(area.left + 1.0, area.top + 1.0, area.right + 1.0, area.bottom + 1.0);
                        rt.DrawText(
                            &u16s,
                            &fmt,
                            &sh_area,
                            &shadow,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    rt.DrawText(
                        &u16s,
                        &fmt,
                        &area,
                        &brush,
                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
                true
            }
        }
    })
    .unwrap_or(false)
}

/// Draws the polished selection border with 7 configurable themes (including animated Aurora flow) + outer halo + 8 handles.
pub unsafe fn draw_selection_border(
    dc: SysHdc,
    canvas: SysRect,
    r: SysRect,
    dpi: u32,
    show_handles: bool,
    style: u8,
    phase: f32,
) -> bool {
    let scale = dpi.max(96) as f32 / 96.0;
    let pad = (10.0 * scale).ceil() as i32;
    let full_clip = intersect_rect(canvas, expand_rect(r, pad));
    if full_clip.right <= full_clip.left || full_clip.bottom <= full_clip.top {
        return false;
    }
    let (halo_color, primary_color, handle_fill) = match style % 7 {
        1 => {
            // 极光流动：随时间相位在青蓝 -> 霓虹紫 -> 湖蓝之间平滑呼吸流动
            let wave = (phase.sin() * 0.5 + 0.5).clamp(0.0, 1.0);
            let pr = (34.0 * (1.0 - wave) + 168.0 * wave) as u8;
            let pg = (211.0 * (1.0 - wave) + 85.0 * wave) as u8;
            let pb = (238.0 * (1.0 - wave) + 247.0 * wave) as u8;
            let hr = (147.0 * (1.0 - wave) + 14.0 * wave) as u8;
            let hg = (51.0 * (1.0 - wave) + 165.0 * wave) as u8;
            let hb = (234.0 * (1.0 - wave) + 233.0 * wave) as u8;
            (rgba(hr, hg, hb, 0.58), rgba(pr, pg, pb, 0.98), rgba(240, 253, 255, 1.0))
        }
        2 => (rgba(0, 0, 0, 0.42), rgba(255, 255, 255, 0.92), rgba(255, 255, 255, 0.95)),     // 液态玻璃
        3 => (rgba(0, 0, 0, 0.42), rgba(255, 159, 10, 0.98), rgba(255, 250, 240, 1.0)),       // 琥珀鎏金
        4 => (rgba(0, 0, 0, 0.40), rgba(48, 209, 88, 0.98), rgba(244, 255, 248, 1.0)),        // 翡翠青翠
        5 => (rgba(0, 0, 0, 0.42), rgba(255, 55, 95, 0.98), rgba(255, 245, 248, 1.0)),        // 玫瑰绯红
        6 => (rgba(0, 0, 0, 0.88), rgba(255, 214, 10, 1.0), rgba(20, 20, 20, 1.0)),           // 高对比黑黄
        _ => (rgba(0, 0, 0, 0.38), rgba(10, 132, 255, 0.96), rgba(255, 255, 255, 1.0)),       // 经典蔚蓝
    };

    // For large selections, split into 4 thin non-overlapping edge strips instead of allocating
    // a multi-megapixel scratch DIB over the empty interior of the selection.
    let strip = (pad * 2).max(16);
    let mut clips: [SysRect; 4] = [full_clip; 4];
    let clip_count = if (full_clip.right - full_clip.left) > strip * 3
        && (full_clip.bottom - full_clip.top) > strip * 3
    {
        let top_b = (r.top + pad).min(full_clip.bottom);
        let bot_t = (r.bottom - pad).max(top_b);
        clips[0] = SysRect {
            left: full_clip.left,
            top: full_clip.top,
            right: full_clip.right,
            bottom: top_b,
        };
        clips[1] = SysRect {
            left: full_clip.left,
            top: bot_t,
            right: full_clip.right,
            bottom: full_clip.bottom,
        };
        clips[2] = SysRect {
            left: full_clip.left,
            top: top_b,
            right: (r.left + pad).min(full_clip.right),
            bottom: bot_t,
        };
        clips[3] = SysRect {
            left: (r.right - pad).max(full_clip.left),
            top: top_b,
            right: full_clip.right,
            bottom: bot_t,
        };
        4
    } else {
        1
    };

    let mut ok = true;
    for &clip in &clips[..clip_count] {
        if clip.right <= clip.left || clip.bottom <= clip.top {
            continue;
        }
        let strip_ok = with_d2d(dc, clip, |_ctx, rt| {
            let rf = rect_f(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
            // Subtle outer halo/glow for contrast on both bright and dark pages.
            if let Ok(halo) = rt.CreateSolidColorBrush(&halo_color, None) {
                let outer = rect_f(rf.left - 1.8, rf.top - 1.8, rf.right + 1.8, rf.bottom + 1.8);
                rt.DrawRectangle(&outer, &halo, if style % 7 == 1 { 3.0 } else { 2.2 }, None);
            }
            if let Ok(accent) = rt.CreateSolidColorBrush(&primary_color, None) {
                let inner = rect_f(rf.left - 0.5, rf.top - 0.5, rf.right + 0.5, rf.bottom + 0.5);
                rt.DrawRectangle(&inner, &accent, (1.8 * scale).max(1.5), None);

                if show_handles && (r.right - r.left) >= 24 && (r.bottom - r.top) >= 24 {
                    if let Ok(white) = rt.CreateSolidColorBrush(&handle_fill, None) {
                        let hr = (3.6 * scale).max(3.0);
                        let mx = (rf.left + rf.right) * 0.5;
                        let my = (rf.top + rf.bottom) * 0.5;
                        for (hx, hy) in [
                            (rf.left, rf.top),
                            (mx, rf.top),
                            (rf.right, rf.top),
                            (rf.left, my),
                            (rf.right, my),
                            (rf.left, rf.bottom),
                            (mx, rf.bottom),
                            (rf.right, rf.bottom),
                        ] {
                            let e = D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: hx, y: hy },
                                radiusX: hr,
                                radiusY: hr,
                            };
                            rt.FillEllipse(&e, &white);
                            rt.DrawEllipse(&e, &accent, 1.5, None);
                        }
                    }
                }
            }
        })
        .is_some();
        ok &= strip_ok;
    }
    ok
}

/// Draws a frosted dark rounded pill badge (used for selection size readout, top hint banner,
/// and magnifier color chip).
pub unsafe fn draw_pill(
    dc: SysHdc,
    canvas: SysRect,
    bounds: SysRect,
    label: &str,
    dpi: u32,
    accent: bool,
) -> bool {
    let scale = dpi.max(96) as f32 / 96.0;
    let pad = (6.0 * scale).ceil() as i32;
    let clip = intersect_rect(canvas, expand_rect(bounds, pad));
    with_d2d(dc, clip, |ctx, rt| {
        let rf = rect_f(
            bounds.left as f32,
            bounds.top as f32,
            bounds.right as f32,
            bounds.bottom as f32,
        );
        let radius = (8.0 * scale).min((rf.bottom - rf.top) * 0.5);
        // Drop shadow
        if let Ok(shadow) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.28), None) {
            let sh = D2D1_ROUNDED_RECT {
                rect: rect_f(rf.left, rf.top + 2.0, rf.right, rf.bottom + 2.5),
                radiusX: radius,
                radiusY: radius,
            };
            rt.FillRoundedRectangle(&sh, &shadow);
        }
        let bg_color = if accent {
            rgba(10, 132, 255, 0.94)
        } else {
            rgba(22, 25, 32, 0.90)
        };
        if let Ok(bg) = rt.CreateSolidColorBrush(&bg_color, None) {
            let rr = D2D1_ROUNDED_RECT {
                rect: rf,
                radiusX: radius,
                radiusY: radius,
            };
            rt.FillRoundedRectangle(&rr, &bg);
            if let Ok(border) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.16), None) {
                rt.DrawRoundedRectangle(&rr, &border, 1.0, None);
            }
        }
        if let Some(fmt) = ctx.text_format(12.0 * scale, accent, true) {
            if let Ok(fg) = rt.CreateSolidColorBrush(&rgba(248, 250, 252, 0.98), None) {
                let u16s: Vec<u16> = label.encode_utf16().collect();
                rt.DrawText(
                    &u16s,
                    &fmt,
                    &rf,
                    &fg,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    })
    .is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolbarIcon {
    Crop,
    Arrow,
    Box,
    Ellipse,
    Line,
    Pen,
    Highlight,
    Text,
    Number,
    Polygon,
    Mosaic,
    Blackout,
    Spotlight,
    Eraser,
    Magnifier,
    Watermark,
    PathTag,
    Shield,
    Undo,
    Redo,
    Copy,
    Save,
    Print,
    Pin,
    Ocr,
    Translate,
    Barcode,
    Table,
    Formula,
    LongShotV,
    LongShotH,
    Record,
    Edit,
    More,
    Cancel,
    Confirm,
}

unsafe fn draw_toolbar_icon(
    ctx: &D2DContext,
    rt: &ID2D1RenderTarget,
    icon: ToolbarIcon,
    cx: f32,
    cy: f32,
    unit: f32,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    // Icons are authored on a 16x16 grid centered at (8, 8) and scaled by `unit = icon_size / 16.0`.
    let p = |x: f32, y: f32| D2D_POINT_2F {
        x: cx + (x - 8.0) * unit,
        y: cy + (y - 8.0) * unit,
    };
    let r = |x1: f32, y1: f32, x2: f32, y2: f32| {
        rect_f(
            cx + (x1 - 8.0) * unit,
            cy + (y1 - 8.0) * unit,
            cx + (x2 - 8.0) * unit,
            cy + (y2 - 8.0) * unit,
        )
    };
    let stroke = (1.55 * unit).max(1.25);
    let style = Some(&ctx.round_stroke);
    let seg = |x1: f32, y1: f32, x2: f32, y2: f32| {
        rt.DrawLine(p(x1, y1), p(x2, y2), brush, stroke, style);
    };
    let poly = |pts: &[(f32, f32)], closed: bool, filled: bool| {
        if pts.len() < 2 {
            return;
        }
        let Ok(geo) = ctx.factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(
            p(pts[0].0, pts[0].1),
            if filled {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            },
        );
        for &(x, y) in &pts[1..] {
            sink.AddLine(p(x, y));
        }
        sink.EndFigure(if closed {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
        if sink.Close().is_ok() {
            if filled {
                rt.FillGeometry(&geo, brush, None);
            } else {
                rt.DrawGeometry(&geo, brush, stroke, style);
            }
        }
    };

    match icon {
        ToolbarIcon::Arrow => {
            seg(3.0, 13.0, 13.0, 3.0);
            poly(&[(5.5, 3.0), (13.0, 3.0), (13.0, 10.5)], false, false);
        }
        ToolbarIcon::Box => {
            let rr = D2D1_ROUNDED_RECT {
                rect: r(2.2, 3.8, 13.8, 12.2),
                radiusX: 1.4 * unit,
                radiusY: 1.4 * unit,
            };
            rt.DrawRoundedRectangle(&rr, brush, stroke, style);
        }
        ToolbarIcon::Ellipse => {
            let e = D2D1_ELLIPSE {
                point: p(8.0, 8.0),
                radiusX: 5.6 * unit,
                radiusY: 5.6 * unit,
            };
            rt.DrawEllipse(&e, brush, stroke, style);
        }
        ToolbarIcon::Line => {
            seg(2.5, 13.5, 13.5, 2.5);
        }
        ToolbarIcon::Pen => {
            poly(
                &[(8.0, 2.2), (12.0, 8.0), (10.0, 13.2), (6.0, 13.2), (4.0, 8.0)],
                true,
                false,
            );
            seg(8.0, 2.2, 8.0, 7.2);
            let dot = D2D1_ELLIPSE {
                point: p(8.0, 8.2),
                radiusX: 1.1 * unit,
                radiusY: 1.1 * unit,
            };
            rt.FillEllipse(&dot, brush);
        }
        ToolbarIcon::Highlight => {
            poly(
                &[(3.0, 11.2), (9.4, 3.0), (13.2, 5.4), (6.8, 13.0), (3.0, 13.0)],
                true,
                false,
            );
            seg(5.4, 8.8, 8.4, 10.8);
            seg(2.0, 14.2, 14.0, 14.2);
        }
        ToolbarIcon::Text => {
            let rr = D2D1_ROUNDED_RECT {
                rect: r(2.2, 2.2, 13.8, 13.8),
                radiusX: 2.0 * unit,
                radiusY: 2.0 * unit,
            };
            rt.DrawRoundedRectangle(&rr, brush, stroke * 0.9, style);
            seg(5.0, 5.2, 11.0, 5.2);
            seg(8.0, 5.2, 8.0, 11.4);
        }
        ToolbarIcon::Number => {
            seg(6.0, 2.5, 4.4, 13.5);
            seg(11.6, 2.5, 10.0, 13.5);
            seg(2.8, 6.0, 13.5, 6.0);
            seg(2.2, 10.2, 12.8, 10.2);
        }
        ToolbarIcon::Polygon => {
            poly(
                &[(8.0, 2.0), (13.8, 6.6), (11.6, 13.6), (4.4, 13.6), (2.2, 6.6)],
                true,
                false,
            );
        }
        ToolbarIcon::Mosaic => {
            for row in 0..3 {
                for col in 0..3 {
                    let x = 2.2 + col as f32 * 4.2;
                    let y = 2.2 + row as f32 * 4.2;
                    if (row + col) % 2 == 0 {
                        rt.FillRectangle(&r(x, y, x + 3.1, y + 3.1), brush);
                    } else {
                        rt.DrawRectangle(&r(x + 0.4, y + 0.4, x + 2.7, y + 2.7), brush, stroke * 0.7, None);
                    }
                }
            }
        }
        ToolbarIcon::Blackout => {
            let rr = D2D1_ROUNDED_RECT {
                rect: r(2.4, 3.8, 13.6, 12.2),
                radiusX: 1.6 * unit,
                radiusY: 1.6 * unit,
            };
            rt.FillRoundedRectangle(&rr, brush);
        }
        ToolbarIcon::Spotlight => {
            let e = D2D1_ELLIPSE {
                point: p(8.0, 8.0),
                radiusX: 5.5 * unit,
                radiusY: 5.5 * unit,
            };
            rt.DrawEllipse(&e, brush, stroke, style);
            poly(
                &[
                    (8.0, 2.5),
                    (5.2, 3.3),
                    (3.3, 5.2),
                    (2.5, 8.0),
                    (3.3, 10.8),
                    (5.2, 12.7),
                    (8.0, 13.5),
                ],
                true,
                true,
            );
        }
        ToolbarIcon::Eraser => {
            poly(
                &[(2.4, 10.0), (9.2, 3.0), (13.8, 7.2), (8.2, 13.2), (5.4, 13.2)],
                true,
                false,
            );
            seg(5.4, 7.2, 10.6, 11.2);
            seg(8.0, 13.2, 14.0, 13.2);
        }
        ToolbarIcon::Magnifier => {
            let e = D2D1_ELLIPSE {
                point: p(6.8, 6.8),
                radiusX: 4.3 * unit,
                radiusY: 4.3 * unit,
            };
            rt.DrawEllipse(&e, brush, stroke, style);
            seg(10.0, 10.0, 13.8, 13.8);
        }
        ToolbarIcon::Crop => {
            poly(&[(5.0, 2.2), (5.0, 11.0), (13.8, 11.0)], false, false);
            poly(&[(2.2, 5.0), (11.0, 5.0), (11.0, 13.8)], false, false);
        }
        ToolbarIcon::Watermark => {
            poly(
                &[
                    (8.0, 2.0),
                    (11.6, 7.0),
                    (12.6, 10.0),
                    (11.2, 12.8),
                    (8.0, 14.0),
                    (4.8, 12.8),
                    (3.4, 10.0),
                    (4.4, 7.0),
                ],
                true,
                false,
            );
        }
        ToolbarIcon::PathTag => {
            poly(
                &[(2.4, 3.2), (8.2, 3.2), (13.8, 8.8), (8.8, 13.8), (2.4, 7.4)],
                true,
                false,
            );
            let dot = D2D1_ELLIPSE {
                point: p(5.6, 6.0),
                radiusX: 1.0 * unit,
                radiusY: 1.0 * unit,
            };
            rt.FillEllipse(&dot, brush);
        }
        ToolbarIcon::Shield => {
            poly(
                &[(8.0, 1.8), (13.6, 3.6), (13.6, 8.2), (11.8, 11.8), (8.0, 14.2), (4.2, 11.8), (2.4, 8.2), (2.4, 3.6)],
                true,
                false,
            );
            rt.DrawRectangle(&r(5.6, 7.4, 10.4, 10.8), brush, stroke * 0.85, style);
            poly(&[(6.5, 7.4), (6.5, 5.6), (8.0, 4.8), (9.5, 5.6), (9.5, 7.4)], false, false);
        }
        ToolbarIcon::Undo => {
            poly(&[(6.0, 3.2), (2.4, 6.8), (6.0, 10.4)], false, false);
            poly(&[(2.8, 6.8), (10.2, 6.8), (13.0, 8.4), (13.6, 11.2), (12.8, 13.0)], false, false);
        }
        ToolbarIcon::Redo => {
            poly(&[(10.0, 3.2), (13.6, 6.8), (10.0, 10.4)], false, false);
            poly(&[(13.2, 6.8), (5.8, 6.8), (3.0, 8.4), (2.4, 11.2), (3.2, 13.0)], false, false);
        }
        ToolbarIcon::Copy => {
            rt.DrawRectangle(&r(6.0, 5.4, 13.6, 13.6), brush, stroke, style);
            poly(&[(10.2, 5.4), (10.2, 2.4), (2.4, 2.4), (2.4, 10.6), (6.0, 10.6)], false, false);
        }
        ToolbarIcon::Save => {
            poly(&[(3.0, 8.6), (3.0, 13.6), (13.0, 13.6), (13.0, 8.6)], false, false);
            seg(8.0, 2.2, 8.0, 10.2);
            poly(&[(5.0, 7.2), (8.0, 10.4), (11.0, 7.2)], false, false);
        }
        ToolbarIcon::Print => {
            poly(&[(5.0, 6.0), (5.0, 2.4), (11.0, 2.4), (11.0, 6.0)], false, false);
            poly(&[(4.5, 11.6), (2.2, 11.6), (2.2, 6.0), (13.8, 6.0), (13.8, 11.6), (11.5, 11.6)], false, false);
            rt.DrawRectangle(&r(5.0, 9.2, 11.0, 14.0), brush, stroke * 0.9, style);
        }
        ToolbarIcon::Pin => {
            seg(5.0, 2.4, 11.0, 2.4);
            poly(
                &[(6.0, 2.4), (6.0, 6.8), (4.0, 9.8), (12.0, 9.8), (10.0, 6.8), (10.0, 2.4)],
                false,
                false,
            );
            seg(8.0, 9.8, 8.0, 14.2);
        }
        ToolbarIcon::Ocr => {
            poly(&[(5.0, 2.4), (2.4, 2.4), (2.4, 5.0)], false, false);
            poly(&[(11.0, 2.4), (13.6, 2.4), (13.6, 5.0)], false, false);
            poly(&[(2.4, 11.0), (2.4, 13.6), (5.0, 13.6)], false, false);
            poly(&[(13.6, 11.0), (13.6, 13.6), (11.0, 13.6)], false, false);
            seg(5.0, 6.0, 11.0, 6.0);
            seg(5.0, 8.2, 11.0, 8.2);
            seg(5.0, 10.4, 9.0, 10.4);
        }
        ToolbarIcon::Translate => {
            // Stylized "A" + horizontal glyph bar representing translation
            poly(&[(2.6, 12.2), (5.6, 3.6), (8.6, 12.2)], false, false);
            seg(3.7, 9.4, 7.5, 9.4);
            seg(9.5, 5.0, 13.8, 5.0);
            seg(11.6, 3.4, 11.6, 5.0);
            poly(&[(13.2, 5.0), (11.8, 9.4), (9.4, 12.2)], false, false);
            seg(10.0, 7.6, 13.6, 12.0);
        }
        ToolbarIcon::Barcode => {
            rt.DrawRectangle(&r(2.4, 2.4, 6.8, 6.8), brush, stroke * 0.9, style);
            rt.DrawRectangle(&r(9.2, 2.4, 13.6, 6.8), brush, stroke * 0.9, style);
            rt.DrawRectangle(&r(2.4, 9.2, 6.8, 13.6), brush, stroke * 0.9, style);
            rt.FillRectangle(&r(9.4, 9.4, 11.4, 11.4), brush);
            rt.FillRectangle(&r(11.8, 11.8, 13.8, 13.8), brush);
        }
        ToolbarIcon::Table => {
            rt.DrawRectangle(&r(2.4, 3.0, 13.6, 13.0), brush, stroke * 0.9, style);
            seg(2.4, 6.4, 13.6, 6.4);
            seg(2.4, 9.8, 13.6, 9.8);
            seg(6.8, 3.0, 6.8, 13.0);
        }
        ToolbarIcon::Formula => {
            poly(&[(12.6, 3.0), (4.0, 3.0), (8.8, 8.0), (4.0, 13.0), (12.6, 13.0)], false, false);
        }
        ToolbarIcon::LongShotV => {
            seg(8.0, 2.4, 8.0, 13.6);
            poly(&[(4.4, 5.8), (8.0, 2.2), (11.6, 5.8)], false, false);
            poly(&[(4.4, 10.2), (8.0, 13.8), (11.6, 10.2)], false, false);
        }
        ToolbarIcon::LongShotH => {
            seg(2.4, 8.0, 13.6, 8.0);
            poly(&[(5.8, 4.4), (2.2, 8.0), (5.8, 11.6)], false, false);
            poly(&[(10.2, 4.4), (13.8, 8.0), (10.2, 11.6)], false, false);
        }
        ToolbarIcon::Record => {
            let outer = D2D1_ELLIPSE {
                point: p(8.0, 8.0),
                radiusX: 5.6 * unit,
                radiusY: 5.6 * unit,
            };
            let inner = D2D1_ELLIPSE {
                point: p(8.0, 8.0),
                radiusX: 2.3 * unit,
                radiusY: 2.3 * unit,
            };
            rt.DrawEllipse(&outer, brush, stroke, style);
            rt.FillEllipse(&inner, brush);
        }
        ToolbarIcon::Edit => {
            poly(&[(8.0, 3.0), (3.0, 3.0), (3.0, 13.0), (13.0, 13.0), (13.0, 8.0)], false, false);
            poly(&[(6.4, 9.6), (7.4, 6.8), (12.0, 2.2), (13.8, 4.0), (9.2, 8.6)], true, false);
        }
        ToolbarIcon::More => {
            poly(&[(4.2, 6.2), (8.0, 10.2), (11.8, 6.2)], false, false);
        }
        ToolbarIcon::Cancel => {
            seg(3.6, 3.6, 12.4, 12.4);
            seg(3.6, 12.4, 12.4, 3.6);
        }
        ToolbarIcon::Confirm => {
            poly(&[(2.6, 8.2), (6.4, 12.0), (13.6, 4.2)], false, false);
        }
    }
}

/// Draws the entire floating selection toolbar as a unified, frosted glass-style capsule
/// with crisp Direct2D vector icons, hover/active pills, hairline group dividers, and a
/// floating hover tooltip pill showing the hovered button's label.
pub unsafe fn draw_capsule_toolbar(
    dc: SysHdc,
    canvas: SysRect,
    items: &[(SysRect, ToolbarIcon, &str, bool, bool)], // (bounds, icon, label, active, hovered)
    dpi: u32,
) -> bool {
    if items.is_empty() {
        return true;
    }
    let scale = dpi.max(96) as f32 / 96.0;
    let mut min_l = i32::MAX;
    let mut min_t = i32::MAX;
    let mut max_r = i32::MIN;
    let mut max_b = i32::MIN;
    let mut hovered_item: Option<(SysRect, &str)> = None;
    for &(b, _, label, _, hovered) in items {
        min_l = min_l.min(b.left);
        min_t = min_t.min(b.top);
        max_r = max_r.max(b.right);
        max_b = max_b.max(b.bottom);
        if hovered {
            hovered_item = Some((b, label));
        }
    }

    let pad = (12.0 * scale).ceil() as i32;
    let tip_h = (26.0 * scale).ceil() as i32;
    let tip_gap = (6.0 * scale).ceil() as i32;
    let tip_above = min_t - tip_h - tip_gap - 4 >= canvas.top;
    let extra_top = if hovered_item.is_some() && tip_above {
        tip_h + tip_gap + pad
    } else {
        pad
    };
    let extra_bottom = if hovered_item.is_some() && !tip_above {
        tip_h + tip_gap + pad
    } else {
        pad
    };
    let extra_x = if hovered_item.is_some() {
        (56.0 * scale).ceil() as i32
    } else {
        pad
    };
    let clip = intersect_rect(
        canvas,
        SysRect {
            left: min_l - extra_x,
            top: min_t - extra_top,
            right: max_r + extra_x,
            bottom: max_b + extra_bottom,
        },
    );
    with_d2d(dc, clip, |ctx, rt| {
        let pad_x = 5.0 * scale;
        let pad_y = 3.0 * scale;
        let container = rect_f(
            min_l as f32 - pad_x,
            min_t as f32 - pad_y,
            max_r as f32 + pad_x,
            max_b as f32 + pad_y,
        );
        let corner = 10.0 * scale;

        // Soft ambient drop shadow
        if let Ok(shadow) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.36), None) {
            let sh = D2D1_ROUNDED_RECT {
                rect: rect_f(
                    container.left - 1.0,
                    container.top + 3.0 * scale,
                    container.right + 1.0,
                    container.bottom + 4.5 * scale,
                ),
                radiusX: corner + 1.0,
                radiusY: corner + 1.0,
            };
            rt.FillRoundedRectangle(&sh, &shadow);
        }

        // Translucent dark glass capsule body
        let capsule = D2D1_ROUNDED_RECT {
            rect: container,
            radiusX: corner,
            radiusY: corner,
        };
        if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(24, 27, 35, 0.94), None) {
            rt.FillRoundedRectangle(&capsule, &bg);
        }
        if let Ok(rim) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.16), None) {
            rt.DrawRoundedRectangle(&capsule, &rim, 1.0, None);
        }

        let Ok(fg_normal) = rt.CreateSolidColorBrush(&rgba(235, 239, 246, 0.95), None) else {
            return;
        };
        let Ok(fg_active) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None) else {
            return;
        };
        let Ok(bg_active) = rt.CreateSolidColorBrush(&rgba(10, 132, 255, 0.96), None) else {
            return;
        };
        let Ok(bg_hover) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.13), None) else {
            return;
        };
        let Ok(fg_cancel) = rt.CreateSolidColorBrush(&rgba(255, 110, 110, 0.96), None) else {
            return;
        };
        let Ok(fg_confirm) = rt.CreateSolidColorBrush(&rgba(52, 211, 153, 0.98), None) else {
            return;
        };
        let Ok(bg_confirm_hover) = rt.CreateSolidColorBrush(&rgba(16, 185, 129, 0.24), None) else {
            return;
        };
        let Ok(sep_brush) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.12), None) else {
            return;
        };

        let inset = 2.0 * scale;
        let btn_radius = 6.5 * scale;
        let icon_unit = ((15.5 * scale) / 16.0).max(0.85);
        for (idx, &(b, icon, _label, active, hovered)) in items.iter().enumerate() {
            let rf = rect_f(
                b.left as f32 + inset,
                b.top as f32 + inset,
                b.right as f32 - inset,
                b.bottom as f32 - inset,
            );
            if idx > 0 && items[idx - 1].0.top == b.top {
                let prev_icon = items[idx - 1].1;
                let need_sep = matches!(
                    (prev_icon, icon),
                    (_, ToolbarIcon::Cancel)
                        | (ToolbarIcon::More, _)
                        | (ToolbarIcon::Shield, ToolbarIcon::Undo | ToolbarIcon::Pin | ToolbarIcon::Copy)
                        | (ToolbarIcon::Blackout, ToolbarIcon::Undo | ToolbarIcon::Pin | ToolbarIcon::Copy)
                        | (ToolbarIcon::Undo, ToolbarIcon::Copy | ToolbarIcon::Pin)
                );
                if need_sep {
                    let x = b.left as f32;
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x,
                            y: b.top as f32 + 6.5 * scale,
                        },
                        D2D_POINT_2F {
                            x,
                            y: b.bottom as f32 - 6.5 * scale,
                        },
                        &sep_brush,
                        1.0,
                        None,
                    );
                }
            }
            if active || hovered {
                let pill = D2D1_ROUNDED_RECT {
                    rect: rf,
                    radiusX: btn_radius,
                    radiusY: btn_radius,
                };
                let fill = if active {
                    &bg_active
                } else if icon == ToolbarIcon::Confirm {
                    &bg_confirm_hover
                } else {
                    &bg_hover
                };
                rt.FillRoundedRectangle(&pill, fill);
            }
            let fg = if active {
                &fg_active
            } else if icon == ToolbarIcon::Cancel {
                &fg_cancel
            } else if icon == ToolbarIcon::Confirm {
                &fg_confirm
            } else {
                &fg_normal
            };
            let cx = (b.left + b.right) as f32 * 0.5;
            let cy = (b.top + b.bottom) as f32 * 0.5;
            draw_toolbar_icon(ctx, rt, icon, cx, cy, icon_unit, fg);
        }

        // Draw floating hover tooltip pill showing the hovered button's Chinese title.
        if let Some((hb, label)) = hovered_item {
            if let Some(fmt) = ctx.text_format(11.5 * scale, false, true) {
                let units: i32 = label
                    .chars()
                    .map(|ch| if ch.is_ascii() { 1 } else { 2 })
                    .sum();
                let tw = ((units as f32 * 6.5 + 18.0) * scale).max(42.0 * scale);
                let th = 24.0 * scale;
                let center_x = (hb.left + hb.right) as f32 * 0.5;
                let min_x = canvas.left as f32 + 6.0 * scale;
                let max_x = (canvas.right as f32 - 6.0 * scale - tw).max(min_x);
                let tl = (center_x - tw * 0.5).clamp(min_x, max_x);
                let tt = if tip_above {
                    container.top - tip_gap as f32 - th
                } else {
                    container.bottom + tip_gap as f32
                };
                let tip_rect = rect_f(tl, tt, tl + tw, tt + th);
                let tip_rr = D2D1_ROUNDED_RECT {
                    rect: tip_rect,
                    radiusX: 6.0 * scale,
                    radiusY: 6.0 * scale,
                };
                if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(18, 21, 28, 0.95), None) {
                    rt.FillRoundedRectangle(&tip_rr, &bg);
                }
                if let Ok(rim) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.18), None) {
                    rt.DrawRoundedRectangle(&tip_rr, &rim, 1.0, None);
                }
                let u16s: Vec<u16> = label.encode_utf16().collect();
                rt.DrawText(
                    &u16s,
                    &fmt,
                    &tip_rect,
                    &fg_active,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    })
    .is_some()
}

/// Draws one of 6 textured Pin window frame styles over the outer edge of a Pin window.
pub unsafe fn draw_pin_frame(
    dc: SysHdc,
    area: SysRect,
    style: u8,
    edge_rgb: (u8, u8, u8),
) -> bool {
    let style = style % 6;
    if style == 0 {
        return true;
    }
    let w = area.right - area.left;
    let h = area.bottom - area.top;
    if w < 16 || h < 16 {
        return true;
    }
    let (outer, inner, width) = match style {
        1 => (rgba(245, 247, 252, 0.72), rgba(255, 255, 255, 0.35), 4.0),          // 磨砂画框
        2 => (rgba(edge_rgb.0, edge_rgb.1, edge_rgb.2, 0.85), rgba(255, 255, 255, 0.28), 5.0), // 自适应取色溢光
        3 => (rgba(14, 16, 22, 0.94), rgba(255, 255, 255, 0.16), 4.0),             // 暗夜悬浮
        4 => (rgba(250, 247, 240, 0.96), rgba(180, 172, 160, 0.45), 6.0),          // 暖白相纸
        _ => (rgba(10, 132, 255, 0.92), rgba(34, 211, 238, 0.75), 3.5),            // 霓虹强调
    };
    with_d2d(dc, area, |_ctx, rt| {
        let rf = rect_f(
            area.left as f32 + width * 0.5,
            area.top as f32 + width * 0.5,
            area.right as f32 - width * 0.5,
            area.bottom as f32 - width * 0.5,
        );
        if let Ok(b) = rt.CreateSolidColorBrush(&outer, None) {
            rt.DrawRectangle(&rf, &b, width, None);
        }
        let inner_rf = rect_f(
            area.left as f32 + width + 0.5,
            area.top as f32 + width + 0.5,
            area.right as f32 - width - 0.5,
            area.bottom as f32 - width - 0.5,
        );
        if inner_rf.right > inner_rf.left + 4.0 && inner_rf.bottom > inner_rf.top + 4.0 {
            if let Ok(b2) = rt.CreateSolidColorBrush(&inner, None) {
                rt.DrawRectangle(&inner_rf, &b2, 1.0, None);
            }
        }
    })
    .is_some()
}

/// Draws rounded translucent Live Text selection highlights over a GDI DC.
pub unsafe fn draw_highlight_rects(dc: SysHdc, canvas: SysRect, rects: &[SysRect]) -> bool {
    if rects.is_empty() {
        return true;
    }
    let mut min_l = i32::MAX;
    let mut min_t = i32::MAX;
    let mut max_r = i32::MIN;
    let mut max_b = i32::MIN;
    for r in rects {
        min_l = min_l.min(r.left);
        min_t = min_t.min(r.top);
        max_r = max_r.max(r.right);
        max_b = max_b.max(r.bottom);
    }
    let clip = intersect_rect(
        canvas,
        expand_rect(
            SysRect {
                left: min_l,
                top: min_t,
                right: max_r,
                bottom: max_b,
            },
            4,
        ),
    );
    with_d2d(dc, clip, |_ctx, rt| {
        let Ok(fill) = rt.CreateSolidColorBrush(&rgba(10, 132, 255, 0.34), None) else {
            return;
        };
        let Ok(stroke) = rt.CreateSolidColorBrush(&rgba(10, 132, 255, 0.78), None) else {
            return;
        };
        for r in rects {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32),
                radiusX: 3.0,
                radiusY: 3.0,
            };
            rt.FillRoundedRectangle(&rr, &fill);
            rt.DrawRoundedRectangle(&rr, &stroke, 1.0, None);
        }
    })
    .is_some()
}

/// High-quality Direct2D image blit (for razor-sharp zoomed/shrunk Pin windows).
pub unsafe fn draw_bgra_frame(
    dc: SysHdc,
    dst: SysRect,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> bool {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return false;
    }
    with_d2d_mode(dc, dst, true, |_ctx, rt| -> bool {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U { width, height };
        let Ok(bitmap) = rt.CreateBitmap(size, Some(bgra.as_ptr().cast()), width * 4, &props) else {
            return false;
        };
        let target = rect_f(
            dst.left as f32,
            dst.top as f32,
            dst.right as f32,
            dst.bottom as f32,
        );
        rt.DrawBitmap(
            &bitmap,
            Some(&target),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        true
    })
    .unwrap_or(false)
}

#[allow(dead_code)]
fn _unused_pt_helper(p: SysPoint) -> D2D_POINT_2F {
    pt(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_bgra_frame_renders_at_non_zero_destination_offset() {
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            assert!(!dc.is_null());
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = 120;
            info.bmiHeader.biHeight = -80;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            assert!(!bmp.is_null() && !bits.is_null());
            let old = SelectObject(dc, bmp);
            let dst_buf = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 120 * 80 * 4);
            for px in dst_buf.chunks_exact_mut(4) {
                px.copy_from_slice(&[240, 240, 240, 255]);
            }
            // Solid red BGRA frame (B=0, G=0, R=255, A=255)
            let src = vec![0u8, 0, 255, 255].repeat(40 * 30);
            let dst = SysRect {
                left: 30,
                top: 20,
                right: 70,
                bottom: 50,
            };
            assert!(draw_bgra_frame(dc, dst, 40, 30, &src));
            GdiFlush();
            let out = std::slice::from_raw_parts(bits.cast::<u8>(), 120 * 80 * 4);
            let corner = (4 * 120 + 4) * 4;
            assert_eq!(&out[corner..corner + 3], &[240, 240, 240]);
            let inside = (35 * 120 + 50) * 4;
            assert!(
                out[inside + 2] > out[inside].saturating_add(200),
                "expected red pixel inside offset dst rect, got {:?}",
                &out[inside..inside + 4]
            );
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
        shutdown();
    }

    #[test]
    fn draw_capsule_toolbar_paints_vector_icons_and_four_strip_border_preserves_interior() {
        unsafe {
            let (w, h) = (320i32, 220i32);
            let dc = CreateCompatibleDC(ptr::null_mut());
            assert!(!dc.is_null());
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            assert!(!bmp.is_null() && !bits.is_null());
            let old = SelectObject(dc, bmp);
            let buf = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (w * h * 4) as usize);
            for px in buf.chunks_exact_mut(4) {
                px.copy_from_slice(&[240, 240, 240, 255]);
            }
            let canvas = SysRect {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let sel = SysRect {
                left: 30,
                top: 20,
                right: 290,
                bottom: 140,
            };
            assert!(draw_selection_border(dc, canvas, sel, 96, true, 0, 0.0));
            let items = [
                (
                    SysRect {
                        left: 40,
                        top: 150,
                        right: 72,
                        bottom: 182,
                    },
                    ToolbarIcon::Arrow,
                    "箭头",
                    false,
                    true,
                ),
                (
                    SysRect {
                        left: 72,
                        top: 150,
                        right: 104,
                        bottom: 182,
                    },
                    ToolbarIcon::Confirm,
                    "确认",
                    false,
                    false,
                ),
            ];
            assert!(draw_capsule_toolbar(dc, canvas, &items, 96));
            GdiFlush();
            let out = std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize);
            // Selection interior remains untouched white.
            let interior = (80 * w + 160) as usize * 4;
            assert_eq!(&out[interior..interior + 3], &[240, 240, 240]);
            // Toolbar Confirm icon button contains bright emerald stroke pixels over dark capsule.
            let mut bright_green = 0;
            for yy in 154..178 {
                for xx in 76..100 {
                    let o = (yy * w + xx) as usize * 4;
                    if out[o + 1] > 140 && out[o + 1] > out[o + 2] + 40 {
                        bright_green += 1;
                    }
                }
            }
            assert!(
                bright_green > 8,
                "expected crisp emerald confirm vector icon pixels inside toolbar button, got {bright_green}"
            );
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
        shutdown();
    }
}
