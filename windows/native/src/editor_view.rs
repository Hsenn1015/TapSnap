use crate::pixels::Frame;
use std::{ffi::OsString, mem, os::windows::ffi::OsStringExt, path::PathBuf, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::Controls::Dialogs::*,
};

const UNITS: i32 = 1 << 20;
fn quantize(scale: f64) -> f64 {
    (scale * f64::from(UNITS))
        .round()
        .clamp(1., 16. * f64::from(UNITS))
        / f64::from(UNITS)
}

#[derive(Clone, Copy)]
pub(super) struct View {
    pub client: RECT,
    pub scale: f64,
    origin: POINT,
    fit: bool,
    pub drag: Option<(POINT, POINT)>,
}
impl View {
    pub fn new() -> Self {
        Self {
            client: RECT {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1,
            },
            scale: 1.,
            origin: POINT { x: 0, y: 0 },
            fit: true,
            drag: None,
        }
    }
    pub fn resize(&mut self, client: RECT, w: u32, h: u32) {
        self.client = client;
        if self.fit {
            let sw = (client.right - 24).max(1) as f64;
            let sh = (client.bottom - 100).max(1) as f64;
            self.scale = quantize((sw / w as f64).min(sh / h as f64).min(1.));
            self.origin = POINT {
                x: ((client.right as f64 - w as f64 * self.scale) / 2.).round() as i32,
                y: (68. + (sh - h as f64 * self.scale) / 2.).round() as i32,
            };
        }
    }
    pub fn image(self, p: POINT) -> POINT {
        POINT {
            x: ((p.x - self.origin.x) as f64 / self.scale).floor() as i32,
            y: ((p.y - self.origin.y) as f64 / self.scale).floor() as i32,
        }
    }
    pub fn device(self, p: POINT) -> POINT {
        POINT {
            x: self.origin.x + (p.x as f64 * self.scale).round() as i32,
            y: self.origin.y + (p.y as f64 * self.scale).round() as i32,
        }
    }
    pub fn zoom(&mut self, p: POINT, ratio: f64) {
        let x = f64::from(p.x - self.origin.x) / self.scale;
        let y = f64::from(p.y - self.origin.y) / self.scale;
        self.scale = quantize(self.scale * ratio);
        self.origin = POINT {
            x: p.x - (x * self.scale).round() as i32,
            y: p.y - (y * self.scale).round() as i32,
        };
        self.fit = false;
    }
    pub fn pan_begin(&mut self, p: POINT) {
        self.drag = Some((p, self.origin));
    }
    pub fn pan(&mut self, p: POINT) {
        if let Some((start, origin)) = self.drag {
            self.origin.x = origin.x + p.x - start.x;
            self.origin.y = origin.y + p.y - start.y;
            self.fit = false;
        }
    }
    pub fn reset(&mut self, w: u32, h: u32) {
        self.fit = true;
        self.resize(self.client, w, h);
    }
    pub unsafe fn prepare(self, dc: HDC) {
        let bg = CreateSolidBrush(0x00342b27);
        FillRect(dc, &self.client, bg);
        DeleteObject(bg);
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, UNITS, UNITS, ptr::null_mut());
        let scale = (self.scale * f64::from(UNITS)).round() as i32;
        SetViewportExtEx(dc, scale, scale, ptr::null_mut());
        SetViewportOrgEx(dc, self.origin.x, self.origin.y, ptr::null_mut());
        SetStretchBltMode(dc, HALFTONE);
    }
}

pub(super) unsafe fn open_file(owner: HWND) -> Result<Option<Frame>, String> {
    let mut path = vec![0u16; 32768];
    let filter:Vec<u16>="图片文件\0*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.avif\0所有文件\0*.*\0\0".encode_utf16().collect();
    let mut dialog: OPENFILENAMEW = mem::zeroed();
    dialog.lStructSize = mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrFile = path.as_mut_ptr();
    dialog.nMaxFile = path.len() as u32;
    dialog.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
    if GetOpenFileNameW(&mut dialog) == 0 {
        let err = CommDlgExtendedError();
        return if err == 0 {
            Ok(None)
        } else {
            Err(format!("打开图片失败：0x{err:X}"))
        };
    }
    let end = path.iter().position(|&x| x == 0).unwrap_or(path.len());
    crate::capture::read_image(&PathBuf::from(OsString::from_wide(&path[..end]))).map(Some)
}
