use super::*;

pub(super) const EDIT: usize = 7;
const START: usize = 31;
const END: usize = 32;
const BLANK: usize = 33;
const RESET: usize = 34;
const SCALE: usize = 35;

pub(super) struct Review {
    frame: Rc<Frame>,
    horizontal: bool,
    start: u32,
    end: u32,
    detailed: bool,
    scroll: u32,
    syncing: bool,
}

impl Review {
    pub(super) fn new(frame: Frame, horizontal: bool) -> Self {
        Self {
            frame: Rc::new(frame),
            horizontal,
            start: 0,
            end: 0,
            detailed: false,
            scroll: 0,
            syncing: false,
        }
    }
    fn length(&self) -> u32 {
        if self.horizontal {
            self.frame.width
        } else {
            self.frame.height
        }
    }

    fn region(&self) -> Rect {
        let f = &self.frame;
        let (x, y) = (f.x, f.y);
        if self.horizontal {
            Rect {
                left: x + self.start as i32,
                top: y,
                right: x + (f.width - self.end) as i32,
                bottom: y + f.height as i32,
            }
        } else {
            Rect {
                left: x,
                top: y + self.start as i32,
                right: x + f.width as i32,
                bottom: y + (f.height - self.end) as i32,
            }
        }
    }

    pub(super) fn output(&self) -> Result<Rc<Frame>, String> {
        if self.start == 0 && self.end == 0 {
            return Ok(Rc::clone(&self.frame));
        }
        self.frame
            .crop(self.region())
            .map(Rc::new)
            .ok_or_else(|| "裁切区域无效".into())
    }

    fn blank_end(&self) -> u32 {
        let f = &self.frame;
        let cross = if self.horizontal { f.height } else { f.width };
        let checked = self.length() - self.end;
        for i in (self.start..checked).rev() {
            let any_mark = (0..cross).any(|c| {
                let (x, y) = if self.horizontal { (i, c) } else { (c, i) };
                let offset = (y as usize * f.width as usize + x as usize) * 4;
                let p = &f.bgra[offset..offset + 4];
                p[3] != 0 && p != [255, 255, 255, 255]
            });
            if any_mark {
                return checked - 1 - i;
            }
        }
        0
    }
}

pub(super) unsafe fn show(hwnd: HWND, horizontal: bool) -> Result<(), String> {
    // Reuse the capturing window so there is never an intermediate full-resolution copy.
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let area = info.rcWork;
    let w = (area.right - area.left).min(900);
    let h = (area.bottom - area.top).min(680);
    let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    SetWindowLongPtrW(
        hwnd,
        GWL_STYLE,
        cur_style | (WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CLIPCHILDREN) as isize,
    );
    SetWindowPos(
        hwnd,
        HWND_NOTOPMOST,
        area.left + (area.right - area.left - w) / 2,
        area.top + (area.bottom - area.top - h) / 2,
        w,
        h,
        SWP_NOACTIVATE | SWP_FRAMECHANGED,
    );
    let (start, end) = if horizontal {
        ("左侧裁切（px）", "右侧裁切（px）")
    } else {
        ("顶部裁切（px）", "底部裁切（px）")
    };
    let controls = [
        (EDIT, "BUTTON", "标注编辑", 278, 5, 88, 28, 0),
        (SCALE, "BUTTON", "适配宽度", 374, 5, 98, 28, 0),
        (0, "STATIC", start, 8, 48, 98, 23, 0),
        (
            START,
            "EDIT",
            "0",
            108,
            44,
            66,
            25,
            WS_BORDER | ES_NUMBER as u32,
        ),
        (0, "STATIC", end, 182, 48, 98, 23, 0),
        (
            END,
            "EDIT",
            "0",
            282,
            44,
            66,
            25,
            WS_BORDER | ES_NUMBER as u32,
        ),
        (BLANK, "BUTTON", "去除末端留白", 356, 42, 112, 28, 0),
        (RESET, "BUTTON", "重置裁切", 476, 42, 88, 28, 0),
    ];
    for (id, kind, label, x, y, w, h, flags) in controls {
        let label = if id == SCALE && horizontal {
            "适配高度"
        } else {
            label
        };
        let control = CreateWindowExW(
            0,
            wide(kind).as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | flags,
            x,
            y,
            w,
            h,
            hwnd,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if control.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if matches!(id, START | END) {
            SendMessageW(control, 0x00c5, 7, 0);
        } // EM_SETLIMITTEXT
    }
    crate::ui_theme::modernize_dialog(hwnd);
    attach_webview(hwnd);
    Ok(())
}

fn preview_frame_for_web(f: &Frame) -> Frame {
    let max_dim = 2800.0_f64;
    if f64::from(f.width) <= max_dim && f64::from(f.height) <= max_dim {
        return f.clone();
    }
    let scale = (max_dim / f64::from(f.width)).min(max_dim / f64::from(f.height));
    let nw = (f64::from(f.width) * scale).round().max(1.0) as u32;
    let nh = (f64::from(f.height) * scale).round().max(1.0) as u32;
    let mut bgra = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        let sy = ((f64::from(y) / scale) as u32).min(f.height - 1);
        for x in 0..nw {
            let sx = ((f64::from(x) / scale) as u32).min(f.width - 1);
            let at = (sy as usize * f.width as usize + sx as usize) * 4;
            bgra.extend_from_slice(&f.bgra[at..at + 4]);
        }
    }
    Frame {
        x: f.x,
        y: f.y,
        width: nw,
        height: nh,
        bgra,
    }
}

unsafe fn attach_webview(hwnd: HWND) {
    let theme = if crate::ui_theme::is_dark_mode() {
        "dark"
    } else {
        "light"
    };
    let html = include_str!("ui_web/longshot_review.html")
        .replace("__THEME__", theme)
        .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
    if !crate::webview_host::attach(
        hwnd,
        html,
        Box::new(|win, raw| handle_web_message(win, raw)),
    ) {
        return;
    }
    // Hide legacy Win32 child controls while keeping START(31) / END(32) alive for automation.
    for id in [FINISH, CANCEL, COPY, SAVE, PIN, AUTO, SPEED, EDIT, SCALE, START, END, BLANK, RESET] {
        let c = GetDlgItem(hwnd, id as i32);
        if !c.is_null() {
            ShowWindow(c, SW_HIDE);
        }
    }
    let mut child = GetWindow(hwnd, GW_CHILD);
    while !child.is_null() {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&cls[..n]).eq_ignore_ascii_case("STATIC") {
            ShowWindow(child, SW_HIDE);
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
    if raw.is_null() {
        return;
    }
    let session = &*raw;
    if let Some(view) = session.review.borrow().as_ref() {
        let sample = preview_frame_for_web(&view.frame);
        let data_url = crate::capture::encode_png(&sample)
            .ok()
            .map(|bytes| {
                use base64::Engine as _;
                format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                )
            })
            .unwrap_or_default();
        crate::webview_host::post_json(
            hwnd,
            &serde_json::json!({
                "type": "init",
                "imageDataUrl": data_url,
                "width": view.frame.width,
                "height": view.frame.height,
                "horizontal": view.horizontal,
                "start": view.start,
                "end": view.end,
            }),
        );
    }
}

unsafe fn handle_web_message(hwnd: HWND, raw_msg: &str) {
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(raw_msg) else {
        return;
    };
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
    if raw.is_null() {
        return;
    }
    Rc::increment_strong_count(raw);
    let session = Rc::from_raw(raw);
    match msg["type"].as_str().unwrap_or("") {
        "crop" => {
            let s_val = msg["start"].as_u64().unwrap_or(0) as u32;
            let e_val = msg["end"].as_u64().unwrap_or(0) as u32;
            let (s_clamped, e_clamped) = {
                let mut guard = session.review.borrow_mut();
                let Some(view) = guard.as_mut() else {
                    return;
                };
                let max_len = view.length().saturating_sub(1);
                view.start = s_val.min(max_len);
                view.end = e_val.min(max_len.saturating_sub(view.start));
                view.syncing = true;
                (view.start, view.end)
            };
            SetWindowTextW(
                GetDlgItem(hwnd, START as i32),
                wide(&s_clamped.to_string()).as_ptr(),
            );
            SetWindowTextW(
                GetDlgItem(hwnd, END as i32),
                wide(&e_clamped.to_string()).as_ptr(),
            );
            if let Some(view) = session.review.borrow_mut().as_mut() {
                view.syncing = false;
            }
            refresh(hwnd, &session);
        }
        "trimBlank" => {
            let mut empty = false;
            let end_val = {
                let mut guard = session.review.borrow_mut();
                let Some(view) = guard.as_mut() else {
                    return;
                };
                let blank = view.blank_end();
                if blank == 0 {
                    empty = true;
                } else {
                    view.end += blank;
                    view.syncing = true;
                }
                view.end
            };
            if empty {
                crate::webview_host::post_json(
                    hwnd,
                    &serde_json::json!({
                        "type": "toast",
                        "message": "没有可去除的纯白或透明末端留白"
                    }),
                );
            } else {
                SetWindowTextW(
                    GetDlgItem(hwnd, END as i32),
                    wide(&end_val.to_string()).as_ptr(),
                );
                if let Some(view) = session.review.borrow_mut().as_mut() {
                    view.syncing = false;
                }
                refresh(hwnd, &session);
            }
        }
        "resetCrop" => {
            {
                let mut guard = session.review.borrow_mut();
                let Some(view) = guard.as_mut() else {
                    return;
                };
                view.start = 0;
                view.end = 0;
                view.syncing = true;
            }
            SetWindowTextW(GetDlgItem(hwnd, START as i32), wide("0").as_ptr());
            SetWindowTextW(GetDlgItem(hwnd, END as i32), wide("0").as_ptr());
            if let Some(view) = session.review.borrow_mut().as_mut() {
                view.syncing = false;
            }
            refresh(hwnd, &session);
        }
        "action" => {
            let cmd = match msg["cmd"].as_str().unwrap_or("") {
                "copy" => Some(COPY),
                "save" => Some(SAVE),
                "pin" => Some(PIN),
                "edit" => Some(EDIT),
                "cancel" => Some(CANCEL),
                _ => None,
            };
            if let Some(id) = cmd {
                PostMessageW(hwnd, WM_COMMAND, id, 0);
            }
        }
        _ => {}
    }
}

pub(super) unsafe fn refresh(hwnd: HWND, session: &Session) {
    let info = session.review.borrow().as_ref().map(|r| {
        let rect = r.region();
        (
            format!(
                "预览 · {} × {}",
                rect.right - rect.left,
                rect.bottom - rect.top
            ),
            r.start,
            r.end,
        )
    });
    if let Some((text, start, end)) = info {
        title(hwnd, &text);
        if crate::webview_host::has_host(hwnd) {
            crate::webview_host::post_json(
                hwnd,
                &serde_json::json!({
                    "type": "state",
                    "start": start,
                    "end": end,
                }),
            );
        }
    }
    if !crate::webview_host::has_host(hwnd) {
        InvalidateRect(hwnd, null(), 1);
    }
}

pub(super) unsafe fn command(hwnd: HWND, session: &Session, id: usize, notification: usize) {
    if !matches!(id, START | END | BLANK | RESET | SCALE) {
        return;
    }
    let mut editor_updates = Vec::new();
    let mut feedback = None;
    {
        let mut guard = session.review.borrow_mut();
        let Some(view) = guard.as_mut() else {
            return;
        };
        if view.syncing {
            return;
        }
        match id {
            START | END
                if notification == EN_CHANGE as usize || notification == EN_KILLFOCUS as usize =>
            {
                let input = GetDlgItem(hwnd, id as i32);
                let mut buf = [0u16; 16];
                let n = GetWindowTextW(input, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                let entered = String::from_utf16_lossy(&buf[..n])
                    .parse::<u32>()
                    .unwrap_or(0);
                let max = view.length() - 1 - if id == START { view.end } else { view.start };
                let actual = entered.min(max);
                if id == START {
                    view.start = actual
                } else {
                    view.end = actual
                }
                if entered != actual || (n == 0 && notification == EN_KILLFOCUS as usize) {
                    editor_updates.push((id, actual));
                }
            }
            BLANK => {
                let blank = view.blank_end();
                if blank == 0 {
                    feedback = Some("没有可去除的纯白或透明末端留白");
                } else {
                    view.end += blank;
                    editor_updates.push((END, view.end));
                }
            }
            RESET => {
                view.start = 0;
                view.end = 0;
                editor_updates.extend([(START, 0), (END, 0)]);
            }
            SCALE => {
                view.detailed = !view.detailed;
            }
            _ => return,
        }
        view.scroll = 0;
    }
    // SetWindowTextW synchronously sends EN_CHANGE. Release the document borrow first.
    for (id, value) in editor_updates {
        SetWindowTextW(
            GetDlgItem(hwnd, id as i32),
            wide(&value.to_string()).as_ptr(),
        );
    }
    if id == SCALE {
        let detailed = session.review.borrow().as_ref().is_some_and(|r| r.detailed);
        SetWindowTextW(
            GetDlgItem(hwnd, SCALE as i32),
            wide(if detailed {
                "显示全图"
            } else if session.horizontal {
                "适配高度"
            } else {
                "适配宽度"
            })
            .as_ptr(),
        );
    }
    refresh(hwnd, session);
    if let Some(message) = feedback {
        crate::desktop::report(hwnd, message);
    }
}

pub(super) unsafe fn scroll(hwnd: HWND, session: &Session, delta: i16) {
    if let Some(view) = session.review.borrow_mut().as_mut() {
        if view.detailed {
            let step = i64::from(delta) * 2;
            view.scroll = (i64::from(view.scroll) - step)
                .clamp(0, i64::from(view.length() - view.start - view.end) - 1)
                as u32;
        }
    }
    InvalidateRect(hwnd, null(), 0);
}

pub(super) unsafe fn paint(hwnd: HWND, session: &Session) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let (available_w, available_h) = (
        (client.right - 24).max(1) as u32,
        (client.bottom - 94).max(1) as u32,
    );
    if let Some(view) = session.review.borrow().as_ref() {
        let f = &view.frame;
        let r = view.region();
        let (mut x, mut y) = ((r.left - f.x) as u32, (r.top - f.y) as u32);
        let (w, h) = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let (sx, sy) = (
            f64::from(available_w) / f64::from(w),
            f64::from(available_h) / f64::from(h),
        );
        let scale = if view.detailed {
            if view.horizontal {
                sy
            } else {
                sx
            }
        } else {
            sx.min(sy)
        }
        .min(1.0);
        let (nw, nh) = (
            (f64::from(w) * scale)
                .round()
                .clamp(1.0, f64::from(available_w)) as u32,
            (f64::from(h) * scale)
                .round()
                .clamp(1.0, f64::from(available_h)) as u32,
        );
        if view.detailed {
            if view.horizontal {
                x += view
                    .scroll
                    .min(w.saturating_sub((f64::from(nw) / scale).ceil() as u32));
            } else {
                y += view
                    .scroll
                    .min(h.saturating_sub((f64::from(nh) / scale).ceil() as u32));
            }
        }
        let mut pixels = Vec::with_capacity(nw as usize * nh as usize * 4);
        for row in 0..nh {
            let vy = (y + (f64::from(row) / scale) as u32).min(f.height - 1);
            for col in 0..nw {
                let vx = (x + (f64::from(col) / scale) as u32).min(f.width - 1);
                let at = (vy as usize * f.width as usize + vx as usize) * 4;
                pixels.extend_from_slice(&f.bgra[at..at + 4]);
            }
        }
        let left = 12 + (available_w - nw) as i32 / 2;
        let top = 82 + (available_h - nh) as i32 / 2;
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        let drawn = crate::ui_controls::paint_d2d(dc, client, dpi, |ui| {
            use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
            let p = ui.palette;
            ui.fill_rect(
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: client.right as f32,
                    bottom: client.bottom as f32,
                },
                p.canvas,
            );
            let stage = D2D_RECT_F {
                left: 8.0,
                top: 76.0,
                right: (client.right - 8).max(16) as f32,
                bottom: (client.bottom - 8).max(84) as f32,
            };
            ui.draw_card(stage, 10.0);
            let img_rect = D2D_RECT_F {
                left: left as f32,
                top: top as f32,
                right: (left + nw as i32) as f32,
                bottom: (top + nh as i32) as f32,
            };
            ui.draw_bgra(img_rect, nw, nh, &pixels);
            ui.stroke_rounded(img_rect, 2.0, p.card_border, 1.0);
            // Show subtle accent edge indicator when head or tail trim is active.
            if view.start > 0 {
                if view.horizontal {
                    ui.draw_line(
                        D2D_POINT_2F { x: img_rect.left, y: img_rect.top },
                        D2D_POINT_2F { x: img_rect.left, y: img_rect.bottom },
                        p.accent,
                        2.5,
                    );
                } else {
                    ui.draw_line(
                        D2D_POINT_2F { x: img_rect.left, y: img_rect.top },
                        D2D_POINT_2F { x: img_rect.right, y: img_rect.top },
                        p.accent,
                        2.5,
                    );
                }
            }
            if view.end > 0 {
                if view.horizontal {
                    ui.draw_line(
                        D2D_POINT_2F { x: img_rect.right, y: img_rect.top },
                        D2D_POINT_2F { x: img_rect.right, y: img_rect.bottom },
                        p.accent,
                        2.5,
                    );
                } else {
                    ui.draw_line(
                        D2D_POINT_2F { x: img_rect.left, y: img_rect.bottom },
                        D2D_POINT_2F { x: img_rect.right, y: img_rect.bottom },
                        p.accent,
                        2.5,
                    );
                }
            }
        });
        if !drawn {
            let mut format: BITMAPINFO = zeroed();
            format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            format.bmiHeader.biWidth = nw as i32;
            format.bmiHeader.biHeight = -(nh as i32);
            format.bmiHeader.biPlanes = 1;
            format.bmiHeader.biBitCount = 32;
            SetDIBitsToDevice(
                dc,
                left,
                top,
                nw,
                nh,
                0,
                0,
                0,
                nh,
                pixels.as_ptr().cast(),
                &format,
                DIB_RGB_COLORS,
            );
        }
    }
    EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trims_both_axes_without_losing_faint_marks_or_cropping_a_blank_page() {
        let mut frame = Frame {
            x: -104,
            y: -40,
            width: 6,
            height: 7,
            bgra: vec![255; 6 * 7 * 4],
        };
        let at = (3 * 6 + 2) * 4;
        frame.bgra[at] = 254;
        let mut view = Review::new(frame.clone(), false);
        assert_eq!(view.blank_end(), 3);
        view.start = 2;
        view.end = view.blank_end();
        let result = view.output().unwrap();
        assert_eq!(
            (result.x, result.y, result.width, result.height),
            (-104, -38, 6, 2)
        );
        let mut view = Review::new(frame.clone(), true);
        assert_eq!(view.blank_end(), 3);
        view.start = 1;
        view.end = view.blank_end();
        let result = view.output().unwrap();
        assert_eq!(
            (result.x, result.y, result.width, result.height),
            (-103, -40, 2, 7)
        );
        frame.bgra[at + 3] = 0;
        assert_eq!(Review::new(frame, true).blank_end(), 0);
    }
}
