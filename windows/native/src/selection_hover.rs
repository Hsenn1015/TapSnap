use super::*;
use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;

pub(super) struct Assist {
    windows: Vec<(HWND, RECT)>,
    chain: Vec<RECT>,
    index: usize,
    pub(super) point: Option<POINT>,
    pub(super) pressed: Option<RECT>,
    enabled: bool,
    lens: bool,
    size: bool,
    magnification: usize,
    format: u8,
}

impl Default for Assist {
    fn default() -> Self {
        Self {
            windows: Vec::new(),
            chain: Vec::new(),
            index: 0,
            point: None,
            pressed: None,
            enabled: false,
            lens: false,
            size: false,
            magnification: 1,
            format: 0,
        }
    }
}

unsafe extern "system" fn enumerate(hwnd: HWND, param: LPARAM) -> i32 {
    let mut pid = 0;
    let mut cloaked = 0u32;
    if GetWindowThreadProcessId(hwnd, &mut pid) == 0
        || pid == GetCurrentProcessId()
        || IsWindowVisible(hwnd) == 0
        || IsIconic(hwnd) != 0
        || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TRANSPARENT as isize != 0
        || (DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast(),
            4,
        ) >= 0
            && cloaked != 0)
    {
        return 1;
    }
    let mut r = mem::zeroed::<RECT>();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&mut r as *mut RECT).cast(),
        mem::size_of::<RECT>() as u32,
    ) < 0
        && GetWindowRect(hwnd, &mut r) == 0
    {
        return 1;
    }
    if r.right - r.left >= 8 && r.bottom - r.top >= 8 {
        (*(param as *mut Vec<(HWND, RECT)>)).push((hwnd, r));
    }
    1
}

fn rect_eq(a: RECT, b: RECT) -> bool {
    (a.left - b.left).abs() <= 3
        && (a.top - b.top).abs() <= 3
        && (a.right - b.right).abs() <= 3
        && (a.bottom - b.bottom).abs() <= 3
}

impl Assist {
    pub(super) unsafe fn capture(screen: &Frame, point: POINT) -> Self {
        let preferences = crate::settings::directory()
            .and_then(|p| crate::settings::read_json(&p.join("settings.json")))
            .unwrap_or_default();
        let mut s = Self {
            enabled: preferences["AutoSnapSelection"] != false,
            lens: preferences["ShowMagnifier"] != false,
            size: preferences["ShowSelectionSize"] != false,
            ..Self::default()
        };
        if s.enabled {
            EnumWindows(
                Some(enumerate),
                (&mut s.windows as *mut Vec<(HWND, RECT)>) as isize,
            );
        }
        s.update(
            screen,
            POINT {
                x: point.x - screen.x,
                y: point.y - screen.y,
            },
        );
        s
    }
    pub(super) fn selected(&self) -> Option<RECT> {
        self.chain.get(self.index).copied()
    }

    pub(super) unsafe fn update(&mut self, screen: &Frame, p: POINT) {
        self.point = Some(p);
        if !self.enabled {
            return;
        }
        let absolute = POINT {
            x: screen.x + p.x,
            y: screen.y + p.y,
        };
        let desktop = RECT {
            left: screen.x,
            top: screen.y,
            right: screen.x + screen.width as i32,
            bottom: screen.y + screen.height as i32,
        };
        let mut next = Vec::new();
        let append = |next: &mut Vec<RECT>, raw: RECT| {
            let r = RECT {
                left: raw.left.max(desktop.left) - screen.x,
                top: raw.top.max(desktop.top) - screen.y,
                right: raw.right.min(desktop.right) - screen.x,
                bottom: raw.bottom.min(desktop.bottom) - screen.y,
            };
            if inside(r, p)
                && r.right - r.left >= 8
                && r.bottom - r.top >= 8
                && !next.iter().any(|&e| rect_eq(e, r))
            {
                next.push(r);
            }
        };
        if let Some(&(root, r)) = self.windows.iter().find(|(_, r)| inside(*r, absolute)) {
            append(&mut next, r);
            let mut parent = root;
            let mut bounds = r;
            for _ in 0..24 {
                let mut local = absolute;
                if ScreenToClient(parent, &mut local) == 0 {
                    break;
                }
                let child = ChildWindowFromPointEx(
                    parent,
                    local,
                    CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT | CWP_SKIPDISABLED,
                );
                if child.is_null() || child == parent {
                    break;
                }
                let mut sub: RECT = mem::zeroed();
                if GetWindowRect(child, &mut sub) == 0 {
                    break;
                }
                bounds = RECT {
                    left: bounds.left.max(sub.left),
                    top: bounds.top.max(sub.top),
                    right: bounds.right.min(sub.right),
                    bottom: bounds.bottom.min(sub.bottom),
                };
                append(&mut next, bounds);
                parent = child;
            }
        }
        let monitor = MonitorFromPoint(absolute, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = mem::zeroed();
        mi.cbSize = mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut mi) != 0 {
            append(&mut next, mi.rcMonitor);
        }
        next.sort_by_key(|r| i64::from(r.right - r.left) * i64::from(r.bottom - r.top));
        let same = next.len() == self.chain.len()
            && next.iter().zip(&self.chain).all(|(&a, &b)| rect_eq(a, b));
        if !same {
            self.index = 0;
            self.chain = next;
        }
    }

    pub(super) fn wheel(&mut self, delta: i16, ctrl: bool) {
        if delta == 0 {
            return;
        }
        if ctrl {
            self.magnification =
                (self.magnification as i32 - if delta > 0 { 1 } else { -1 }).clamp(0, 3) as usize;
        } else if !self.chain.is_empty() {
            self.index = (self.index as i32 + if delta > 0 { 1 } else { -1 })
                .clamp(0, self.chain.len() as i32 - 1) as usize;
        }
    }

    pub(super) unsafe fn tab(
        &self,
        frame: &Frame,
        work: RECT,
        current: Option<RECT>,
    ) -> Option<RECT> {
        let p = self.point?;
        let mut m: MONITORINFO = mem::zeroed();
        m.cbSize = mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromPoint(
                POINT {
                    x: frame.x + p.x,
                    y: frame.y + p.y,
                },
                MONITOR_DEFAULTTONEAREST,
            ),
            &mut m,
        ) == 0
        {
            return None;
        }
        let monitor = RECT {
            left: m.rcMonitor.left - frame.x,
            top: m.rcMonitor.top - frame.y,
            right: m.rcMonitor.right - frame.x,
            bottom: m.rcMonitor.bottom - frame.y,
        };
        match current {
            None => Some(work),
            Some(r) if rect_eq(r, work) => Some(monitor),
            Some(r) if rect_eq(r, monitor) => Some(work),
            _ => None,
        }
    }

    pub(super) fn cycle_color(&mut self) {
        self.format = (self.format + 1) % 4;
    }

    pub(super) fn color(&self, frame: &Frame) -> Option<String> {
        let p = self.point?;
        if p.x < 0 || p.y < 0 || p.x >= frame.width as i32 || p.y >= frame.height as i32 {
            return None;
        }
        let o = (p.y as usize * frame.width as usize + p.x as usize) * 4;
        Some(format_color(
            frame.bgra[o + 2],
            frame.bgra[o + 1],
            frame.bgra[o],
            self.format,
        ))
    }

    pub(super) fn lens_bounds(&self, area: RECT, dpi: u32) -> Option<RECT> {
        let p = self.point.filter(|_| self.lens)?;
        let side = [11, 15, 21, 31][self.magnification];
        let size = (((128 * dpi / 96) as i32) / side).max(1) * side;
        let h = (26 * dpi / 96) as i32;
        let pos = |point: i32, low: i32, high: i32, dim: i32| {
            let candidate = if point + 20 + dim <= high {
                point + 20
            } else {
                point - 20 - dim
            };
            candidate.clamp(low, (high - dim).max(low))
        };
        let left = pos(p.x, area.left, area.right, size);
        let top = pos(p.y, area.top, area.bottom, size + h);
        Some(RECT {
            left,
            top,
            right: left + size,
            bottom: top + size + h,
        })
    }

    pub(super) unsafe fn label(&self, dc: HDC, r: RECT, area: RECT, dpi: u32, preview: bool) {
        if !self.size || r.right <= r.left || r.bottom <= r.top {
            return;
        }
        let text = format!(
            "{} × {}{}",
            r.right - r.left,
            r.bottom - r.top,
            if preview { " · 单击选取" } else { "" }
        );
        let mut units = wide(&text);
        let mut size: RECT = mem::zeroed();
        DrawTextW(
            dc,
            units.as_mut_ptr(),
            (units.len() - 1) as i32,
            &mut size,
            DT_CALCRECT | DT_SINGLELINE,
        );
        let h = (26 * dpi / 96) as i32;
        let w = (size.right + 20).min((area.right - area.left).max(1));
        let left = r.left.clamp(area.left, (area.right - w).max(area.left));
        let top = (r.top - h - 6).clamp(area.top, (area.bottom - h).max(area.top));
        let pill = RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        if !crate::ui_d2d::draw_pill(dc, area, pill, &text, dpi, false) {
            button(dc, pill, &text, false);
        }
    }

    pub(super) unsafe fn magnify(&self, dc: HDC, frame: &Frame, area: RECT, dpi: u32) {
        let Some(p) = self.point.filter(|_| self.lens) else {
            return;
        };
        if p.x < 0 || p.y < 0 || p.x >= frame.width as i32 || p.y >= frame.height as i32 {
            return;
        }
        let side = [11, 15, 21, 31][self.magnification];
        let Some(bounds) = self.lens_bounds(area, dpi) else {
            return;
        };
        let (left, top, size, h) = (
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            (26 * dpi / 96) as i32,
        );
        let mut sample = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            let sy = (p.y + y - side / 2).clamp(0, frame.height as i32 - 1) as usize;
            for x in 0..side {
                let sx = (p.x + x - side / 2).clamp(0, frame.width as i32 - 1) as usize;
                let offset = (sy * frame.width as usize + sx) * 4;
                sample.extend_from_slice(&frame.bgra[offset..offset + 4]);
            }
        }
        let info = dib_info(side as u32, side as u32);
        SetStretchBltMode(dc, COLORONCOLOR);
        StretchDIBits(
            dc,
            left,
            top,
            size,
            size,
            0,
            0,
            side,
            side,
            sample.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        FrameRect(
            dc,
            &RECT {
                left,
                top,
                right: left + size,
                bottom: top + size,
            },
            GetStockObject(BLACK_BRUSH) as HBRUSH,
        );
        let step = size / side;
        let cx = left + (side / 2) * step;
        let cy = top + (side / 2) * step;
        FrameRect(
            dc,
            &RECT {
                left: cx - 1,
                top: cy - 1,
                right: cx + step + 1,
                bottom: cy + step + 1,
            },
            GetStockObject(WHITE_BRUSH) as HBRUSH,
        );
        FrameRect(
            dc,
            &RECT {
                left: cx,
                top: cy,
                right: cx + step,
                bottom: cy + step,
            },
            GetStockObject(BLACK_BRUSH) as HBRUSH,
        );
        let at = ((side * side / 2) * 4) as usize;
        let color = format_color(sample[at + 2], sample[at + 1], sample[at], self.format);
        let chip = RECT {
            left,
            top: top + size + 2,
            right: left + size,
            bottom: top + size + h + 2,
        };
        if !crate::ui_d2d::draw_pill(dc, area, chip, &color, dpi, false) {
            button(dc, chip, &color, false);
        }
    }
}

fn format_color(r: u8, g: u8, b: u8, format: u8) -> String {
    if format == 0 {
        return format!("#{r:02X}{g:02X}{b:02X}");
    }
    if format == 1 {
        return format!("rgb({r}, {g}, {b})");
    }
    let (r, g, b) = (
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    );
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let d = hi - lo;
    let l = (hi + lo) * 0.5;
    let hue = if d == 0.0 {
        0.0
    } else if hi == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let hue = (hue * 60.0).round() as i32;
    let (name, s, v) = if format == 2 {
        (
            "hsl",
            if d == 0.0 {
                0.0
            } else {
                d / (1.0 - (2.0 * l - 1.0).abs())
            },
            l,
        )
    } else {
        ("hsv", if hi == 0.0 { 0.0 } else { d / hi }, hi)
    };
    format!(
        "{name}({hue}, {}%, {}%)",
        (s * 100.0).round() as u32,
        (v * 100.0).round() as u32
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_sampler_and_zoom_use_frozen_screen_pixels() {
        let frame = Frame {
            x: -410,
            y: 70,
            width: 2,
            height: 1,
            bgra: vec![7, 8, 9, 255, 0, 0, 255, 255],
        };
        let mut assist = Assist {
            lens: true,
            point: Some(POINT { x: 1, y: 0 }),
            ..Assist::default()
        };
        assert_eq!(assist.color(&frame).unwrap(), "#FF0000");
        assist.cycle_color();
        assert_eq!(assist.color(&frame).unwrap(), "rgb(255, 0, 0)");
        assist.cycle_color();
        assert_eq!(assist.color(&frame).unwrap(), "hsl(0, 100%, 50%)");
        assist.cycle_color();
        assert_eq!(assist.color(&frame).unwrap(), "hsv(0, 100%, 100%)");
        assist.wheel(120, true);
        assert_eq!(assist.magnification, 0);
        let r = assist
            .lens_bounds(
                RECT {
                    left: 0,
                    top: 0,
                    right: 320,
                    bottom: 200,
                },
                96,
            )
            .unwrap();
        assert!(r.left > 1 && r.top > 0 && r.bottom <= 200);
    }
}
