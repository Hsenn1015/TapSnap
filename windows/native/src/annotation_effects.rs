use std::mem;
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};

pub(super) unsafe fn shade(dc: HDC, opacity: u8) {
    let mut area: RECT = mem::zeroed();
    if GetClipBox(dc, &mut area) <= 1 {
        return;
    }
    let source = CreateCompatibleDC(dc);
    if source.is_null() {
        return;
    }
    let pixel = CreateCompatibleBitmap(dc, 1, 1);
    if !pixel.is_null() {
        let old = SelectObject(source, pixel);
        PatBlt(source, 0, 0, 1, 1, BLACKNESS);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: 0,
        };
        GdiAlphaBlend(
            dc,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            source,
            0,
            0,
            1,
            1,
            blend,
        );
        SelectObject(source, old);
        DeleteObject(pixel);
    }
    DeleteDC(source);
}

unsafe fn ellipse_clip(dc: HDC, r: RECT, mode: RGN_COMBINE_MODE) {
    BeginPath(dc);
    Ellipse(dc, r.left, r.top, r.right + 1, r.bottom + 1);
    EndPath(dc);
    SelectClipPath(dc, mode as i32);
}

pub(super) unsafe fn spotlight(dc: HDC, r: RECT) {
    let original = SaveDC(dc);
    ellipse_clip(dc, r, RGN_DIFF);
    shade(dc, 140);
    RestoreDC(dc, original);
}

pub(super) unsafe fn magnify(dc: HDC, r: RECT, color: u32) {
    let w = r.right - r.left + 1;
    let h = r.bottom - r.top + 1;
    let sw = (w / 2).max(1);
    let sh = (h / 2).max(1);
    let buffer = CreateCompatibleDC(dc);
    if buffer.is_null() {
        return;
    }
    let bmp = CreateCompatibleBitmap(dc, sw, sh);
    if !bmp.is_null() {
        let old = SelectObject(buffer, bmp);
        let x = r.left + (w - sw) / 2;
        let y = r.top + (h - sh) / 2;
        if BitBlt(buffer, 0, 0, sw, sh, dc, x, y, SRCCOPY) != 0 {
            let saved = SaveDC(dc);
            ellipse_clip(dc, r, RGN_AND);
            StretchBlt(dc, r.left, r.top, w, h, buffer, 0, 0, sw, sh, SRCCOPY);
            RestoreDC(dc, saved);
            let pen = CreatePen(PS_SOLID, 2, color);
            let old_pen = SelectObject(dc, pen);
            let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            Ellipse(dc, r.left, r.top, r.right + 1, r.bottom + 1);
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            DeleteObject(pen);
        }
        SelectObject(buffer, old);
        DeleteObject(bmp);
    }
    DeleteDC(buffer);
}
