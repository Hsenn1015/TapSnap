use super::{bitmap_header, last_error, Frame};
use std::{
    borrow::Cow,
    mem::{size_of, zeroed},
    ptr,
};
use windows_sys::{
    w,
    Win32::{
        Foundation::{GlobalFree, HWND},
        Graphics::Gdi::*,
        Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW},
        UI::Controls::Dialogs::*,
    },
};

fn paper_pixels(frame: &Frame) -> Cow<'_, [u8]> {
    if frame.bgra.chunks_exact(4).all(|p| p[3] == 255) {
        return Cow::Borrowed(&frame.bgra);
    }
    let mut pixels = frame.bgra.clone();
    for p in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    Cow::Owned(pixels)
}

unsafe fn print_page(dc: HDC, frame: &Frame) -> Result<(), String> {
    let width = GetDeviceCaps(dc, HORZRES as i32);
    let height = GetDeviceCaps(dc, VERTRES as i32);
    let dx = GetDeviceCaps(dc, LOGPIXELSX as i32);
    let dy = GetDeviceCaps(dc, LOGPIXELSY as i32);
    if width <= 0 || height <= 0 || dx <= 0 || dy <= 0 {
        return Err("打印机没有可用的页面尺寸".into());
    }
    let (w, h) = (frame.width as i32, frame.height as i32);
    // A screenshot has square pixels, even when the printer has unequal X/Y resolution.
    let inches_per_pixel = (f64::from(width) / (f64::from(dx) * f64::from(w)))
        .min(f64::from(height) / (f64::from(dy) * f64::from(h)));
    let dest_w = (inches_per_pixel * f64::from(dx) * f64::from(w)).round() as i32;
    let dest_h = (inches_per_pixel * f64::from(dy) * f64::from(h)).round() as i32;
    let info = BITMAPINFO {
        bmiHeader: bitmap_header(w, -h),
        ..zeroed()
    };
    let pixels = paper_pixels(frame);
    SetStretchBltMode(dc, HALFTONE);
    SetBrushOrgEx(dc, 0, 0, ptr::null_mut());
    if StretchDIBits(
        dc,
        0,
        0,
        dest_w.max(1),
        dest_h.max(1),
        0,
        0,
        w,
        h,
        pixels.as_ptr().cast(),
        &info,
        DIB_RGB_COLORS,
        SRCCOPY,
    ) <= 0
    {
        return Err(last_error("无法绘制打印页面"));
    }
    Ok(())
}

pub(crate) fn print_image(owner: HWND, frame: &Frame) -> Result<bool, String> {
    if frame.width == 0
        || frame.height == 0
        || frame.width > i32::MAX as u32
        || frame.height > i32::MAX as u32
        || Frame::byte_len(frame.width, frame.height) != Some(frame.bgra.len())
    {
        return Err("无法打印无效的图片".into());
    }
    unsafe {
        let mut dialog = PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            hwndOwner: owner,
            Flags: PD_RETURNDC
                | PD_NOSELECTION
                | PD_NOPAGENUMS
                | PD_HIDEPRINTTOFILE
                | PD_USEDEVMODECOPIESANDCOLLATE,
            nMinPage: 1,
            nMaxPage: 1,
            nCopies: 1,
            ..zeroed()
        };
        let accepted = PrintDlgW(&mut dialog) != 0;
        let error = if accepted { 0 } else { CommDlgExtendedError() };
        if !dialog.hDevMode.is_null() {
            GlobalFree(dialog.hDevMode);
        }
        if !dialog.hDevNames.is_null() {
            GlobalFree(dialog.hDevNames);
        }
        let dc = dialog.hDC;
        let result = if !accepted {
            if error == 0 {
                Ok(false)
            } else {
                Err(format!("无法打开打印对话框（{error:#x}）"))
            }
        } else if dc.is_null() {
            Err("无法连接所选打印机".into())
        } else {
            let doc = DOCINFOW {
                cbSize: size_of::<DOCINFOW>() as i32,
                lpszDocName: w!("TapSnap"),
                ..zeroed()
            };
            if StartDocW(dc, &doc) <= 0 {
                Err(last_error("无法开始打印"))
            } else {
                let job = (|| {
                    if StartPage(dc) <= 0 {
                        return Err(last_error("无法开始打印页面"));
                    }
                    print_page(dc, frame)?;
                    if EndPage(dc) <= 0 || EndDoc(dc) <= 0 {
                        return Err(last_error("无法完成打印"));
                    }
                    Ok(true)
                })();
                if job.is_err() {
                    AbortDoc(dc);
                }
                job
            }
        };
        if !dc.is_null() {
            DeleteDC(dc);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_pixels_print_on_white_paper() {
        let frame = Frame {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
            bgra: vec![0, 0, 0, 0, 100, 0, 200, 128, 5, 7, 9, 255],
        };
        assert_eq!(
            &*paper_pixels(&frame),
            &[255, 255, 255, 255, 177, 127, 227, 255, 5, 7, 9, 255]
        );
    }
}
