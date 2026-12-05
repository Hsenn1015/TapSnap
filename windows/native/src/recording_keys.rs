use crate::pixels::Frame;
use std::{
    mem, ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*, UI::Input::KeyboardAndMouse::*};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shortcut {
    key: u16,
    modifiers: u8,
}
impl Shortcut {
    fn label(self) -> String {
        let mut parts = Vec::new();
        for (bit, name) in [(1, "Ctrl"), (2, "Alt"), (4, "Win"), (8, "Shift")] {
            if self.modifiers & bit != 0 {
                parts.push(name.to_owned())
            }
        }
        let key = match self.key {
            0x30..=0x39 | 0x41..=0x5a => (self.key as u8 as char).to_string(),
            VK_F1..=VK_F24 => format!("F{}", self.key - VK_F1 + 1),
            VK_LEFT => "Left".into(),
            VK_RIGHT => "Right".into(),
            VK_UP => "Up".into(),
            VK_DOWN => "Down".into(),
            VK_HOME => "Home".into(),
            VK_END => "End".into(),
            VK_PRIOR => "PgUp".into(),
            VK_NEXT => "PgDn".into(),
            VK_DELETE => "Del".into(),
            VK_INSERT => "Ins".into(),
            _ => return String::new(),
        };
        parts.push(key);
        parts.join(" + ")
    }
}
fn active(enabled: bool, mut down: impl FnMut(u16) -> bool) -> Option<Shortcut> {
    if !enabled {
        return None;
    }
    let ctrl = down(VK_CONTROL);
    let alt = down(VK_MENU);
    let win = down(VK_LWIN) || down(VK_RWIN);
    // AltGr and Ctrl+Alt are text-entry modifiers on international keyboards.
    if !(ctrl || alt || win) || down(VK_RMENU) || (ctrl && alt) {
        return None;
    }
    let modifiers =
        u8::from(ctrl) | u8::from(alt) << 1 | u8::from(win) << 2 | u8::from(down(VK_SHIFT)) << 3;
    let key = (0x30..=0x39)
        .chain(0x41..=0x5a)
        .chain(VK_F1..=VK_F24)
        .chain([
            VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_DELETE,
            VK_INSERT,
        ])
        .find(|vk| down(*vk))?;
    Some(Shortcut { modifiers, key })
}

/// The short-lived bitmap is composited directly into captured video frames.
#[derive(Default)]
pub(super) struct Caption {
    previous: Option<Shortcut>,
    shown: Option<(Instant, Frame)>,
}
impl Caption {
    pub(super) fn paint(&mut self, frame: &mut Frame, enabled: bool, scale: f64) {
        if !enabled {
            self.previous = None;
            self.shown = None;
            return;
        }
        let shortcut = active(enabled, |vk| unsafe { GetAsyncKeyState(i32::from(vk)) < 0 });
        if shortcut != self.previous {
            self.previous = shortcut;
            if let Some(key) = shortcut {
                self.shown = raster(&key.label(), scale).map(|f| (Instant::now(), f));
            }
        }
        if self
            .shown
            .as_ref()
            .is_some_and(|(time, _)| time.elapsed() > Duration::from_millis(1100))
        {
            self.shown = None;
        }
        let Some((_, badge)) = &self.shown else {
            return;
        };
        let left = 12u32.min(frame.width / 10);
        let top = frame.height.saturating_sub(badge.height + left);
        let w = badge.width.min(frame.width - left);
        let h = badge.height.min(frame.height - top);
        for y in 0..h {
            let a = 4 * ((top + y) as usize * frame.width as usize + left as usize);
            let b = 4 * (y as usize * badge.width as usize);
            frame.bgra[a..a + 4 * w as usize].copy_from_slice(&badge.bgra[b..b + 4 * w as usize]);
        }
    }
}
fn raster(text: &str, scale: f64) -> Option<Frame> {
    let text: Vec<_> = text.encode_utf16().collect();
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let font = CreateFontW(
            -(18. * scale).round() as i32,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            windows_sys::w!("Segoe UI"),
        );
        if font.is_null() {
            DeleteDC(dc);
            return None;
        }
        let previous_font = SelectObject(dc, font);
        let mut extent: SIZE = mem::zeroed();
        let badge = (|| {
            if GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut extent) == 0 {
                return None;
            }
            let w = extent.cx + 24;
            let h = extent.cy + 12;
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..mem::zeroed()
            };
            let mut bits = ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if bmp.is_null() {
                return None;
            }
            if bits.is_null() {
                DeleteObject(bmp);
                return None;
            }
            let old = SelectObject(dc, bmp);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bmp);
                return None;
            }
            let len = (w * h * 4) as usize;
            std::ptr::write_bytes(bits.cast::<u8>(), 40, len);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0xffffff);
            let ok = TextOutW(dc, 12, 6, text.as_ptr(), text.len() as i32) != 0 && GdiFlush() != 0;
            let frame = ok.then(|| {
                let mut bgra = std::slice::from_raw_parts(bits.cast::<u8>(), len).to_vec();
                for p in bgra.chunks_exact_mut(4) {
                    p[3] = 255
                }
                Frame {
                    x: 0,
                    y: 0,
                    width: w as u32,
                    height: h as u32,
                    bgra,
                }
            });
            SelectObject(dc, old);
            DeleteObject(bmp);
            frame
        })();
        SelectObject(dc, previous_font);
        DeleteObject(font);
        DeleteDC(dc);
        badge
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_shortcuts_never_sample_plain_typing_or_text_entry_modifiers() {
        assert!(active(false, |_| panic!("disabled captions must not sample input")).is_none());
        for keys in [
            &[0x41][..],
            &[VK_SHIFT, 0x41],
            &[VK_CONTROL, VK_MENU, 0x45],
            &[VK_RMENU, VK_MENU, 0x45],
            &[VK_CONTROL, VK_SPACE],
            &[VK_RETURN],
            &[VK_F1],
        ] {
            assert!(active(true, |k| keys.contains(&k)).is_none());
        }
        let keys = [VK_CONTROL, VK_SHIFT, 0x53];
        assert_eq!(
            active(true, |k| keys.contains(&k)).unwrap().label(),
            "Ctrl + Shift + S"
        );
        let keys = [VK_LWIN, VK_LEFT];
        assert_eq!(
            active(true, |k| keys.contains(&k)).unwrap().label(),
            "Win + Left"
        );
    }
    #[test]
    fn disabling_captions_clears_even_an_existing_visible_badge() {
        let bitmap = raster("Ctrl + S", 1.0).unwrap();
        assert!(bitmap.bgra.chunks_exact(4).all(|p| p[3] == 255));
        assert!(bitmap.bgra.chunks_exact(4).any(|p| p[0] > 150));
        let mut caption = Caption {
            previous: None,
            shown: Some((Instant::now(), bitmap)),
        };
        let mut frame = Frame {
            x: 0,
            y: 0,
            width: 180,
            height: 80,
            bgra: [12, 34, 56, 255].repeat(180 * 80),
        };
        caption.paint(&mut frame, false, 1.0);
        assert_eq!(&frame.bgra[..4], &[12, 34, 56, 255]);
        assert!(frame.bgra.chunks_exact(4).all(|p| p == [12, 34, 56, 255]));
        assert!(caption.shown.is_none());
    }
}
