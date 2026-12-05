use crate::pixels::{Frame, Rect};
#[path = "recording_keys.rs"]
mod keys;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy)]
pub struct Options {
    pub clicks: bool,
    pub keys: bool,
    pub scrolls: bool,
    pub scale: f64,
    pub colors: ([u8; 3], [u8; 3]),
}
impl Options {
    pub fn from_settings(data: &serde_json::Value) -> Self {
        let colors = match data["RecordEffectPalette"].as_str() {
            Some("纯净白晶") => ([255, 255, 255], [147, 197, 253]),
            Some("徕卡橘红") => ([251, 113, 133], [251, 191, 36]),
            Some("薄荷青翠") => ([52, 211, 153], [96, 165, 250]),
            Some("香槟暖金") => ([251, 191, 36], [192, 132, 252]),
            _ => ([56, 189, 248], [244, 114, 182]),
        };
        Self {
            keys: data["RecordShowKeys"].as_bool().unwrap_or(false),
            clicks: data["RecordShowClicks"].as_bool().unwrap_or(false),
            scrolls: data["RecordShowScrolls"].as_bool().unwrap_or(false),
            scale: data["RecordEffectScale"]
                .as_f64()
                .unwrap_or(1.0)
                .clamp(0.75, 1.45),
            colors,
        }
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Left,
    Right,
    Scroll(i32),
}
struct Pulse {
    x: i32,
    y: i32,
    at: Instant,
    gesture: Gesture,
}
pub(super) struct Mouse {
    options: Options,
    active: Vec<Pulse>,
    registered: bool,
    pub(super) clicks: Vec<super::zoom::Click>,
    caption: keys::Caption,
}
impl Mouse {
    pub(super) fn start(hwnd: HWND, options: Options) -> Result<Self, String> {
        let mut mouse = Self {
            options,
            active: Vec::new(),
            registered: false,
            clicks: vec![],
            caption: keys::Caption::default(),
        };
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        mouse.registered =
            unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) } != 0;
        if !mouse.registered && (options.clicks || options.scrolls) {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(mouse)
    }
    pub(super) fn receive(&mut self, event: &MSG, accept: bool, rect: Rect, at: f64) {
        if !self.registered || !accept || event.message != WM_INPUT {
            return;
        }
        unsafe {
            let mut raw: RAWINPUT = std::mem::zeroed();
            let mut size = size_of::<RAWINPUT>() as u32;
            if GetRawInputData(
                event.lParam as HRAWINPUT,
                RID_INPUT,
                (&mut raw as *mut RAWINPUT).cast(),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            ) == u32::MAX
                || raw.header.dwType != RIM_TYPEMOUSE
            {
                return;
            }
            let buttons = raw.data.mouse.Anonymous.Anonymous;
            let flags = u32::from(buttons.usButtonFlags);
            let (x, y) = (event.pt.x, event.pt.y);
            if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
                return;
            }
            if flags & (RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN) != 0 {
                self.clicks.push(super::zoom::Click {
                    at,
                    x: f64::from(x - rect.left) / f64::from(rect.right - rect.left),
                    y: f64::from(y - rect.top) / f64::from(rect.bottom - rect.top),
                });
            }
            let gesture = if self.options.clicks && flags & RI_MOUSE_LEFT_BUTTON_DOWN != 0 {
                Gesture::Left
            } else if self.options.clicks && flags & RI_MOUSE_RIGHT_BUTTON_DOWN != 0 {
                Gesture::Right
            } else if self.options.scrolls && flags & RI_MOUSE_WHEEL != 0 {
                Gesture::Scroll(if buttons.usButtonData as i16 > 0 {
                    -1
                } else {
                    1
                })
            } else {
                return;
            };
            if self.active.len() >= 32 {
                self.active.remove(0);
            }
            self.active.push(Pulse {
                x: event.pt.x,
                y: event.pt.y,
                at: Instant::now(),
                gesture,
            });
        }
    }
    pub(super) fn paint(&mut self, frame: &mut Frame) {
        self.caption
            .paint(frame, self.options.keys, self.options.scale);
        self.active
            .retain(|p| p.at.elapsed() < Duration::from_millis(620));
        for p in &self.active {
            let (x, y) = (p.x - frame.x, p.y - frame.y);
            if x >= 0 && y >= 0 && x < frame.width as i32 && y < frame.height as i32 {
                paint(
                    frame,
                    x,
                    y,
                    p.gesture,
                    (p.at.elapsed().as_secs_f64() / 0.62).min(1.0),
                    self.options,
                );
            }
        }
    }
}
impl Drop for Mouse {
    fn drop(&mut self) {
        if self.registered {
            let device = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 2,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: std::ptr::null_mut(),
            };
            unsafe {
                RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32);
            }
        }
    }
}

fn paint(frame: &mut Frame, x: i32, y: i32, gesture: Gesture, t: f64, options: Options) {
    let [r, g, b] = if matches!(gesture, Gesture::Right) {
        options.colors.1
    } else {
        options.colors.0
    };
    let scale = options.scale;
    let radius = (10.0 + 18.0 * (1.0 - (1.0 - t).powi(3))) * scale;
    let limit = (32.0 * scale).ceil() as i32;
    for dy in -limit..=limit {
        for dx in -limit..=limit {
            let px = x + dx;
            let py = y + dy;
            if px < 0 || py < 0 || px >= frame.width as i32 || py >= frame.height as i32 {
                continue;
            }
            let paint = match gesture {
                Gesture::Left | Gesture::Right => {
                    let d = f64::from(dx).hypot(f64::from(dy));
                    (d - radius).abs() < 2.2 * scale || (d - (radius * 0.55)).abs() < scale
                }
                Gesture::Scroll(direction) => {
                    let xx = f64::from(dx).abs() / scale;
                    let yy = f64::from(dy * direction) / scale;
                    xx <= 9.0 && ((yy - (12.0 - xx)).abs() < 2.0 || (yy - (2.0 - xx)).abs() < 2.0)
                }
            };
            if paint {
                let i = (py as usize * frame.width as usize + px as usize) * 4;
                let a = (1.0 - t).clamp(0.0, 1.0);
                for (dst, color) in frame.bgra[i..i + 3].iter_mut().zip([b, g, r]) {
                    *dst = (a * f64::from(color) + (1.0 - a) * f64::from(*dst)).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn left_right_and_scroll_have_distinct_bounded_recording_pixels() {
        let options = Options::from_settings(&serde_json::json!({}));
        let source = Frame {
            x: -40,
            y: 10,
            width: 80,
            height: 80,
            bgra: [2, 3, 4, 255].repeat(80 * 80),
        };
        let draw = |gesture| {
            let mut frame = source.clone();
            paint(&mut frame, 30, 30, gesture, 0.0, options);
            frame.bgra
        };
        let left = draw(Gesture::Left);
        let right = draw(Gesture::Right);
        let up = draw(Gesture::Scroll(-1));
        let down = draw(Gesture::Scroll(1));
        assert_ne!(left, right);
        assert_ne!(up, down);
        assert_ne!(left, source.bgra);
        assert_eq!(&left[..4], &[2, 3, 4, 255]);
    }
}
