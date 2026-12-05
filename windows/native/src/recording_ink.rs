use crate::pixels::{Frame, Rect};
use std::ptr::{copy_nonoverlapping, null_mut};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::*;

pub(super) fn raster(
    tool: &str,
    area: Rect,
    points: &[(i32, i32)],
    text: &str,
) -> Result<Frame, String> {
    let (width, height) = (
        (area.right - area.left) as u32,
        (area.bottom - area.top) as u32,
    );
    let length = Frame::byte_len(width, height)
        .filter(|&n| n > 0 && n <= 512 * 1024 * 1024)
        .ok_or("标注过大。")?;
    let mut pixels = vec![0; length];
    let points: Vec<_> = points
        .iter()
        .map(|&(x, y)| POINT {
            x: x - area.left,
            y: y - area.top,
        })
        .collect();
    if points.is_empty() {
        return Err("请先框选标注。".into());
    }
    let mut bitmap: BITMAPINFO = unsafe { std::mem::zeroed() };
    bitmap.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bitmap.bmiHeader.biWidth = width as i32;
    bitmap.bmiHeader.biHeight = -(height as i32);
    bitmap.bmiHeader.biPlanes = 1;
    bitmap.bmiHeader.biBitCount = 32;
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut bits = null_mut();
        let image = CreateDIBSection(dc, &bitmap, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if image.is_null() {
            let err = std::io::Error::last_os_error();
            DeleteDC(dc);
            return Err(err.to_string());
        }
        let old = SelectObject(dc, image);
        if old.is_null() || old as isize == -1 {
            let err = std::io::Error::last_os_error();
            DeleteDC(dc);
            DeleteObject(image);
            return Err(err.to_string());
        }
        std::ptr::write_bytes(bits.cast::<u8>(), 0, length);
        crate::desktop::draw_recording_ink(dc, tool, &points, text);
        let ok = GdiFlush() != 0;
        if ok {
            copy_nonoverlapping(bits.cast::<u8>(), pixels.as_mut_ptr(), length);
        }
        SelectObject(dc, old);
        DeleteObject(image);
        DeleteDC(dc);
        if !ok {
            return Err("绘制录屏标注失败。".into());
        }
    }
    for p in pixels.chunks_exact_mut(4) {
        let alpha = p[0].max(p[1]).max(p[2]);
        p.copy_from_slice(&[60, 65, 245, alpha]);
    }
    Ok(Frame {
        x: 0,
        y: 0,
        width,
        height,
        bgra: pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::trim::{Kind, Mark};
    use std::sync::Arc;

    #[test]
    fn shared_editor_tools_make_transparent_ink_and_preserve_unpainted_pixels() {
        let rect = Rect {
            left: 0,
            top: 0,
            right: 96,
            bottom: 72,
        };
        for kind in [
            Kind::Arrow,
            Kind::Ellipse,
            Kind::Line,
            Kind::Text,
            Kind::Pen,
        ] {
            let ink = raster(
                kind.ink_tool().unwrap(),
                rect,
                &[(8, 8), (33, 20), (45, 55)],
                "隐私",
            )
            .unwrap();
            let alpha: Vec<_> = ink.bgra.chunks_exact(4).map(|p| p[3]).collect();
            assert!(alpha.iter().any(|&v| v > 128), "{kind:?}");
            assert_eq!(alpha[68 * 96 + 90], 0);
            let mark = Mark {
                ink: Some(Arc::new(ink)),
                rect,
                start: 0.1,
                end: 1.0,
                kind,
            };
            let mut data = [37, 38, 39, 255].repeat(96 * 72);
            mark.paint(rect, &mut data, 96, 72, false);
            assert!(data.chunks_exact(4).any(|p| p[0] > 128));
            assert_eq!(
                &data[(68 * 96 + 90) * 4..(68 * 96 + 90) * 4 + 4],
                &[37, 38, 39, 255]
            );
        }
    }
}
