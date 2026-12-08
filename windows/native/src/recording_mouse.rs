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
    pub click_style: u8,
    pub scroll_style: u8,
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
            click_style: (data["RecordClickStyle"].as_u64().unwrap_or(0) % 14) as u8,
            scroll_style: (data["RecordScrollStyle"].as_u64().unwrap_or(0) % 5) as u8,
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

fn click_intensity(dx: f64, dy: f64, radius: f64, t: f64, scale: f64, style: u8) -> (f64, bool) {
    let d = dx.hypot(dy);
    let ax = dx.abs();
    let ay = dy.abs();
    let ang = dy.atan2(dx);
    match style % 14 {
        // 0: 双环水波（默认）
        0 => {
            let hit = (d - radius).abs() < 2.2 * scale || (d - radius * 0.55).abs() < scale;
            (if hit { 1.0 } else { 0.0 }, false)
        }
        // 1: 单环极简
        1 => (if (d - radius).abs() < 2.0 * scale { 1.0 } else { 0.0 }, false),
        // 2: 光晕弥散
        2 => {
            if d < radius {
                ((1.0 - d / radius.max(1.0)).powf(1.4) * 0.85, false)
            } else {
                (0.0, false)
            }
        }
        // 3: 脉冲实心
        3 => {
            let core = (6.5 * (1.0 - t * 0.65)) * scale;
            if d <= core {
                (1.0, false)
            } else if (d - radius).abs() < 1.8 * scale {
                (0.85, false)
            } else {
                (0.0, false)
            }
        }
        // 4: 十字准星
        4 => {
            let cross = (ax < 1.3 * scale && ay <= radius && ay >= 4.0 * scale)
                || (ay < 1.3 * scale && ax <= radius && ax >= 4.0 * scale);
            let ring = (d - radius * 0.78).abs() < 1.4 * scale;
            (if cross || ring { 1.0 } else { 0.0 }, false)
        }
        // 5: 四角对焦框
        5 => {
            let m = ax.max(ay);
            let corner = ax.min(ay) > radius * 0.45 && (m - radius * 0.85).abs() < 1.9 * scale;
            (if corner { 1.0 } else { 0.0 }, false)
        }
        // 6: 菱形星芒
        6 => {
            let manhattan = ax + ay;
            let hit = (manhattan - radius * 1.15).abs() < 2.2 * scale;
            (if hit { 1.0 } else { 0.0 }, false)
        }
        // 7: 放射射线（8 道星芒）
        7 => {
            let spoke = ((ang * 4.0).sin().abs()) < 0.16 && d > radius * 0.35 && d < radius * 1.05;
            (if spoke { 1.0 } else { 0.0 }, false)
        }
        // 8: 三圈涟漪
        8 => {
            let hit = (d - radius).abs() < 1.6 * scale
                || (d - radius * 0.68).abs() < 1.3 * scale
                || (d - radius * 0.36).abs() < 1.1 * scale;
            (if hit { 1.0 } else { 0.0 }, false)
        }
        // 9: 霓虹双色环
        9 => {
            if (d - radius).abs() < 2.0 * scale {
                (1.0, false)
            } else if (d - radius * 0.62).abs() < 1.8 * scale {
                (0.95, true)
            } else {
                (0.0, false)
            }
        }
        // 10: 圆角方框
        10 => {
            let q = (ax - radius * 0.65).max(0.0).hypot((ay - radius * 0.65).max(0.0));
            let box_r = 4.0 * scale;
            let hit = (q - box_r).abs() < 1.8 * scale && ax <= radius * 0.65 + box_r + 2.0 * scale && ay <= radius * 0.65 + box_r + 2.0 * scale;
            (if hit { 1.0 } else { 0.0 }, false)
        }
        // 11: 虚线光圈（12 段旋转虚线）
        11 => {
            let dash = ((ang + t * 2.4) * 6.0).sin() > 0.15;
            let hit = dash && (d - radius).abs() < 2.1 * scale;
            (if hit { 1.0 } else { 0.0 }, false)
        }
        // 12: 聚光微点
        12 => {
            if d < 4.0 * scale {
                (1.0, false)
            } else if (d - radius * 0.92).abs() < 1.3 * scale {
                (0.65, false)
            } else {
                (0.0, false)
            }
        }
        // 13: 星形火花（4 尖星）
        _ => {
            let star = (ax.sqrt() + ay.sqrt()) - (radius * 1.1).sqrt();
            (if star.abs() < 0.45 * scale.sqrt() { 1.0 } else { 0.0 }, false)
        }
    }
}

fn scroll_intensity(dx: f64, dy: f64, direction: i32, t: f64, scale: f64, style: u8) -> f64 {
    let xx = dx.abs() / scale;
    let yy = (dy * f64::from(direction)) / scale;
    match style % 5 {
        // 0: 双折线箭头（默认）
        0 => {
            if xx <= 9.0 && ((yy - (12.0 - xx)).abs() < 2.0 || (yy - (2.0 - xx)).abs() < 2.0) {
                1.0
            } else {
                0.0
            }
        }
        // 1: 流光单箭 + 尾迹
        1 => {
            let shift = (t - 0.5) * 8.0;
            let y2 = yy - shift;
            if (xx <= 10.0 && (y2 - (10.0 - xx)).abs() < 2.2) || (xx <= 1.8 && y2 >= -10.0 && y2 <= 9.0) {
                1.0
            } else {
                0.0
            }
        }
        // 2: 三点轨迹
        2 => {
            let phase = (t * 8.0) - 4.0;
            let hit = [-7.0, 0.0, 7.0]
                .iter()
                .any(|&cy| xx.hypot(yy - (cy + phase)) < 2.8);
            if hit { 1.0 } else { 0.0 }
        }
        // 3: 胶囊滚轮
        3 => {
            let outline = (xx <= 7.0 && (yy.abs() - 12.0).abs() < 1.6)
                || (yy.abs() <= 12.0 && (xx - 7.0).abs() < 1.6);
            let bead_y = (t - 0.5) * 14.0;
            let bead = xx.hypot(yy - bead_y) < 3.0;
            if outline || bead { 1.0 } else { 0.0 }
        }
        // 4: 极简方向条
        _ => {
            if (xx <= 2.4 && yy.abs() <= 11.0) || (xx <= 7.0 && (yy - (11.0 - xx)).abs() < 1.8) {
                1.0
            } else {
                0.0
            }
        }
    }
}

fn paint(frame: &mut Frame, x: i32, y: i32, gesture: Gesture, t: f64, options: Options) {
    let primary = if matches!(gesture, Gesture::Right) {
        options.colors.1
    } else {
        options.colors.0
    };
    let secondary = if matches!(gesture, Gesture::Right) {
        options.colors.0
    } else {
        options.colors.1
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
            let (intensity, use_secondary) = match gesture {
                Gesture::Left | Gesture::Right => click_intensity(
                    f64::from(dx),
                    f64::from(dy),
                    radius,
                    t,
                    scale,
                    options.click_style,
                ),
                Gesture::Scroll(direction) => (
                    scroll_intensity(
                        f64::from(dx),
                        f64::from(dy),
                        direction,
                        t,
                        scale,
                        options.scroll_style,
                    ),
                    false,
                ),
            };
            if intensity > 0.01 {
                let [r, g, b] = if use_secondary { secondary } else { primary };
                let i = (py as usize * frame.width as usize + px as usize) * 4;
                let a = ((1.0 - t) * intensity).clamp(0.0, 1.0);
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

    #[test]
    fn all_14_click_and_5_scroll_presets_render_within_bounds() {
        let source = Frame {
            x: 0,
            y: 0,
            width: 80,
            height: 80,
            bgra: [10, 12, 14, 255].repeat(80 * 80),
        };
        for cs in 0..14u8 {
            let mut opt = Options::from_settings(&serde_json::json!({ "RecordClickStyle": cs }));
            opt.click_style = cs;
            let mut frame = source.clone();
            paint(&mut frame, 40, 40, Gesture::Left, 0.25, opt);
            assert_ne!(frame.bgra, source.bgra, "click preset {cs} drew nothing");
            assert_eq!(&frame.bgra[..4], &[10, 12, 14, 255]);
        }
        for ss in 0..5u8 {
            let mut opt = Options::from_settings(&serde_json::json!({ "RecordScrollStyle": ss }));
            opt.scroll_style = ss;
            let mut frame = source.clone();
            paint(&mut frame, 40, 40, Gesture::Scroll(1), 0.25, opt);
            assert_ne!(frame.bgra, source.bgra, "scroll preset {ss} drew nothing");
            assert_eq!(&frame.bgra[..4], &[10, 12, 14, 255]);
        }
    }
}
