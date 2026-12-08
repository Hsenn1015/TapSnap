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
    let clip = intersect_rect(canvas, expand_rect(r, pad));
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
    with_d2d(dc, clip, |_ctx, rt| {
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
    .is_some()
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

/// Draws the entire floating selection toolbar as a unified, frosted glass-style capsule
/// with hover pills, accent active pills, subtle separators, and crisp DirectWrite text.
pub unsafe fn draw_capsule_toolbar(
    dc: SysHdc,
    canvas: SysRect,
    items: &[(SysRect, &str, bool, bool)], // (bounds, label, active, hovered)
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
    for &(b, _, _, _) in items {
        min_l = min_l.min(b.left);
        min_t = min_t.min(b.top);
        max_r = max_r.max(b.right);
        max_b = max_b.max(b.bottom);
    }

    let pad = (12.0 * scale).ceil() as i32;
    let clip = intersect_rect(
        canvas,
        expand_rect(
            SysRect {
                left: min_l,
                top: min_t,
                right: max_r,
                bottom: max_b,
            },
            pad,
        ),
    );
    with_d2d(dc, clip, |ctx, rt| {
        let pad_x = 4.0 * scale;
        let pad_y = 3.0 * scale;
        let container = rect_f(
            min_l as f32 - pad_x,
            min_t as f32 - pad_y,
            max_r as f32 + pad_x,
            max_b as f32 + pad_y,
        );
        let corner = 10.0 * scale;

        // Soft ambient drop shadow
        if let Ok(shadow) = rt.CreateSolidColorBrush(&rgba(0, 0, 0, 0.34), None) {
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
        if let Ok(bg) = rt.CreateSolidColorBrush(&rgba(24, 27, 35, 0.93), None) {
            rt.FillRoundedRectangle(&capsule, &bg);
        }
        if let Ok(rim) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.16), None) {
            rt.DrawRoundedRectangle(&capsule, &rim, 1.0, None);
        }

        let Some(fmt) = ctx.text_format(12.0 * scale, false, true) else {
            return;
        };
        let Ok(fg_normal) = rt.CreateSolidColorBrush(&rgba(235, 239, 246, 0.95), None) else {
            return;
        };
        let Ok(fg_active) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None) else {
            return;
        };
        let Ok(bg_active) = rt.CreateSolidColorBrush(&rgba(10, 132, 255, 0.96), None) else {
            return;
        };
        let Ok(bg_hover) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.12), None) else {
            return;
        };
        let Ok(fg_cancel) = rt.CreateSolidColorBrush(&rgba(255, 118, 118, 0.95), None) else {
            return;
        };
        let Ok(sep_brush) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 0.10), None) else {
            return;
        };

        let inset = 2.0 * scale;
        let btn_radius = 6.5 * scale;
        for (idx, &(b, label, active, hovered)) in items.iter().enumerate() {
            let rf = rect_f(
                b.left as f32 + inset,
                b.top as f32 + inset,
                b.right as f32 - inset,
                b.bottom as f32 - inset,
            );
            if active || hovered {
                let pill = D2D1_ROUNDED_RECT {
                    rect: rf,
                    radiusX: btn_radius,
                    radiusY: btn_radius,
                };
                rt.FillRoundedRectangle(&pill, if active { &bg_active } else { &bg_hover });
            } else if idx > 0 && items[idx - 1].0.top == b.top {
                // Subtle hairline divider between toolbar groups
                let prev_label = items[idx - 1].1;
                if matches!(prev_label, "更多" | "撤销" | "保存" | "识字" | "录屏") {
                    let x = b.left as f32;
                    rt.DrawLine(
                        D2D_POINT_2F {
                            x,
                            y: b.top as f32 + 6.0 * scale,
                        },
                        D2D_POINT_2F {
                            x,
                            y: b.bottom as f32 - 6.0 * scale,
                        },
                        &sep_brush,
                        1.0,
                        None,
                    );
                }
            }
            let fg = if active {
                &fg_active
            } else if label == "取消" {
                &fg_cancel
            } else {
                &fg_normal
            };
            let u16s: Vec<u16> = label.encode_utf16().collect();
            rt.DrawText(
                &u16s,
                &fmt,
                &rf,
                fg,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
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
}
