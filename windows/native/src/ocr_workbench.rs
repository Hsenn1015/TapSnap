use super::{content, views, wide, COPY, TEXT, VIEW, VIEWS};
use crate::{ocr_views::Views, pixels::Rect};
use std::{mem, ptr, sync::OnceLock};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::{
        Controls::{DRAWITEMSTRUCT, EM_GETSEL, EM_SCROLLCARET, EM_SETSEL},
        Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_F3, VK_RETURN},
        WindowsAndMessaging::*,
    },
};
pub(super) const IMAGE: i32 = 31;
const SEARCH: i32 = 32;
const NEXT: i32 = 33;
const ZOOM: i32 = 34;
const RICH: i32 = 35;
const COUNTER: i32 = 36;
pub(super) const LOCATE: u32 = WM_APP + 97;
const EM_SETTEXTEX: u32 = WM_USER + 97;

pub(super) unsafe fn add(h: HWND, control: &impl Fn(&str, i32, &str, u32, u32) -> HWND) {
    control(
        "BUTTON",
        IMAGE,
        "原图",
        BS_OWNERDRAW as u32 | WS_TABSTOP,
        0,
    );
    control(
        "EDIT",
        SEARCH,
        "",
        ES_AUTOHSCROLL as u32 | WS_BORDER | WS_TABSTOP,
        0,
    );
    control("BUTTON", NEXT, "查找下一个", BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
    control("BUTTON", ZOOM, "原图 1:1", BS_OWNERDRAW as u32 | WS_TABSTOP, 0);
    control("STATIC", COUNTER, "", 0, 0);
    static SYSTEM_RICH: OnceLock<usize> = OnceLock::new();
    let rich = *SYSTEM_RICH.get_or_init(|| {
        LoadLibraryExW(
            wide("Msftedit.dll").as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        ) as usize
    });
    let c = control(
        if rich != 0 { "RICHEDIT50W" } else { "EDIT" },
        RICH,
        "",
        ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL | WS_BORDER | WS_TABSTOP,
        0,
    );
    ShowWindow(c, SW_HIDE);
    SendMessageW(
        GetDlgItem(h, SEARCH),
        0x1501,
        0,
        wide("搜索识别结果").as_ptr() as isize,
    );
}
pub(super) unsafe fn layout(h: HWND, w: i32, height: i32) {
    let pad = 16;
    let gap = 12;
    let top_y = 14;
    let body_y = 54;
    let body_h = (height - body_y - 60).max(1);
    let side = ((w - pad * 2 - gap) / 3).clamp(120, 380);
    let left = pad + side + gap;
    let remain = (w - left - pad).max(1);
    let next_w = 96;
    let view_w = 136;
    let search_x = left + view_w + 8;
    let search_w = (remain - view_w - next_w - 16).clamp(60, 260);
    let next_x = (search_x + search_w + 8).min(w - pad - next_w);
    for (id, x, y, width, hh) in [
        (IMAGE, pad, body_y, side, body_h),
        (ZOOM, pad, top_y, 92, 30),
        (COUNTER, pad + 102, top_y + 6, (side - 102).max(1), 22),
        (VIEW, left, top_y + 2, view_w, 160),
        (SEARCH, search_x, top_y + 1, search_w, 28),
        (NEXT, next_x, top_y, next_w, 30),
        (TEXT, left, body_y, remain, body_h),
        (RICH, left, body_y, remain, body_h),
    ] {
        MoveWindow(GetDlgItem(h, id), x, y, width, hh, 1);
    }
}
fn transform(v: &Views, width: i32, height: i32) -> (f64, i32, i32) {
    let scale = if v.zoom {
        1.0
    } else {
        (width as f64 / v.frame.width as f64).min(height as f64 / v.frame.height as f64)
    };
    let sel = v.selected.and_then(|i| v.rows.get(i)).map(|r| r.1);
    let offset = |canvas: i32, n: u32, center: Option<i32>| {
        let size = (n as f64 * scale).round() as i32;
        if size <= canvas {
            (canvas - size) / 2
        } else {
            (canvas / 2 - (center.unwrap_or(n as i32 / 2) as f64 * scale) as i32)
                .clamp(canvas - size, 0)
        }
    };
    (
        scale,
        offset(width, v.frame.width, sel.map(|r| (r.left + r.right) / 2)),
        offset(height, v.frame.height, sel.map(|r| (r.top + r.bottom) / 2)),
    )
}
pub(super) unsafe fn paint(h: HWND, l: LPARAM) {
    let d = &*(l as *const DRAWITEMSTRUCT);
    let r = d.rcItem;
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(h).max(96);
    let drawn = VIEWS.with(|all| {
        let all = all.borrow();
        let Some(v) = all.get(&(h as usize)) else {
            return false;
        };
        let w = (r.right - r.left).max(1);
        let height = (r.bottom - r.top).max(1);
        let (scale, x, y) = transform(v, w, height);
        let f = &v.frame;
        let sel = v.selected.and_then(|i| v.rows.get(i)).map(|r| r.1);
        crate::ui_controls::paint_d2d(d.hDC, r, dpi, |ui| {
            use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
            let p = ui.palette;
            let bounds = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w as f32,
                bottom: height as f32,
            };
            ui.fill_rect(bounds, p.card);
            let dst = D2D_RECT_F {
                left: x as f32,
                top: y as f32,
                right: x as f32 + (f.width as f64 * scale).round() as f32,
                bottom: y as f32 + (f.height as f64 * scale).round() as f32,
            };
            ui.draw_bgra(dst, f.width, f.height, &f.bgra);
            if let Some(b) = sel {
                let hl = D2D_RECT_F {
                    left: x as f32 + (b.left as f64 * scale) as f32 - 2.0,
                    top: y as f32 + (b.top as f64 * scale) as f32 - 2.0,
                    right: x as f32 + (b.right as f64 * scale).ceil() as f32 + 2.0,
                    bottom: y as f32 + (b.bottom as f64 * scale).ceil() as f32 + 2.0,
                };
                ui.fill_rounded(hl, 4.0, p.accent_soft);
                ui.stroke_rounded(hl, 4.0, p.accent, 2.0);
            }
            ui.stroke_rounded(
                D2D_RECT_F {
                    left: 0.5,
                    top: 0.5,
                    right: w as f32 - 0.5,
                    bottom: height as f32 - 0.5,
                },
                6.0,
                p.card_border,
                1.0,
            );
        })
    });
    if drawn {
        return;
    }
    FillRect(d.hDC, &r, GetSysColorBrush(COLOR_3DFACE));
    VIEWS.with(|all| {
        let all = all.borrow();
        let Some(v) = all.get(&(h as usize)) else {
            return;
        };
        let w = (r.right - r.left).max(1);
        let height = (r.bottom - r.top).max(1);
        let (scale, x, y) = transform(v, w, height);
        let f = &v.frame;
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: f.width as i32,
            biHeight: -(f.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..mem::zeroed()
        };
        StretchDIBits(
            d.hDC,
            x,
            y,
            (f.width as f64 * scale).round() as i32,
            (f.height as f64 * scale).round() as i32,
            0,
            0,
            f.width as i32,
            f.height as i32,
            f.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if let Some((_, b)) = v.selected.and_then(|i| v.rows.get(i)) {
            let mut r = RECT {
                left: x + (b.left as f64 * scale) as i32 - 1,
                top: y + (b.top as f64 * scale) as i32 - 1,
                right: x + (b.right as f64 * scale).ceil() as i32 + 1,
                bottom: y + (b.bottom as f64 * scale).ceil() as i32 + 1,
            };
            let brush = CreateSolidBrush(0x000295ef);
            FrameRect(d.hDC, &r, brush);
            InflateRect(&mut r, 1, 1);
            FrameRect(d.hDC, &r, brush);
            DeleteObject(brush);
        }
    });
}
pub(super) unsafe fn repaint(h: HWND) {
    InvalidateRect(GetDlgItem(h, IMAGE), ptr::null(), 0);
}
unsafe fn active(h: HWND) -> usize {
    SendMessageW(GetDlgItem(h, VIEW), CB_GETCURSEL, 0, 0).max(0) as usize
}
unsafe fn show_view(h: HWND, id: usize) {
    if id > 3 {
        return;
    }
    let edit = GetDlgItem(h, TEXT);
    let current = content(edit, false);
    let next = VIEWS.with(|all| {
        let mut all = all.borrow_mut();
        let v = all.get_mut(&(h as usize))?;
        v.text[v.index] = current;
        v.index = id.min(2);
        Some(v.text[v.index].clone())
    });
    let Some(next) = next else { return };
    SetWindowTextW(edit, wide(&next).as_ptr());
    let rich = GetDlgItem(h, RICH);
    if id == 3 {
        let rtf = views::markdown::render(&next);
        let set = [0u32, 1252u32];
        if SendMessageW(
            rich,
            EM_SETTEXTEX,
            set.as_ptr() as usize,
            rtf.as_ptr() as isize,
        ) == 0
        {
            SetWindowTextW(rich, wide(&next).as_ptr());
        }
    }
    ShowWindow(rich, if id == 3 { SW_SHOW } else { SW_HIDE });
    ShowWindow(edit, if id == 3 { SW_HIDE } else { SW_SHOW });
    SetDlgItemTextW(
        h,
        COPY,
        wide(if id >= 2 {
            "复制 Markdown"
        } else {
            "复制文字"
        })
        .as_ptr(),
    );
}
fn span_for(rows: &[(String, Rect)], text: &str, target: usize) -> Option<std::ops::Range<usize>> {
    let mut cursor = 0;
    for (i, (row, _)) in rows.iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        let Some(p) = text[cursor..].find(row) else {
            continue;
        };
        let start = cursor + p;
        cursor = start + row.len();
        if i == target {
            return Some(start..cursor);
        }
    }
    None
}
unsafe fn select(h: HWND, range: std::ops::Range<usize>, source: &str) {
    let edit = GetDlgItem(h, TEXT);
    SendMessageW(
        edit,
        EM_SETSEL,
        source[..range.start].encode_utf16().count(),
        source[..range.end].encode_utf16().count() as isize,
    );
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
}
fn line_at(rows: &[(String, Rect)], text: &str, offset: usize) -> Option<usize> {
    let mut cursor = 0;
    for (i, (line, _)) in rows.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let Some(at) = text[cursor..].find(line) else {
            continue;
        };
        let start = cursor + at;
        cursor = start + line.len();
        if offset >= start && offset <= cursor {
            return Some(i);
        }
    }
    None
}
fn byte_position(s: &str, offset: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= offset {
            return i;
        }
        units += c.len_utf16()
    }
    s.len()
}
pub(super) unsafe fn selected(h: HWND) -> String {
    content(
        GetDlgItem(h, if active(h) == 3 { RICH } else { TEXT }),
        true,
    )
}

pub(super) unsafe fn locate_caret(h: HWND) {
    let edit = GetDlgItem(h, TEXT);
    let (mut first, mut end) = (0u32, 0u32);
    SendMessageW(
        edit,
        EM_GETSEL,
        &mut first as *mut _ as usize,
        &mut end as *mut _ as isize,
    );
    let text = content(edit, false);
    let index = byte_position(&text, first as usize);
    VIEWS.with(|all| {
        if let Some(v) = all.borrow_mut().get_mut(&(h as usize)) {
            v.selected = line_at(&v.rows, &text, index);
        }
    });
    repaint(h);
}
unsafe fn find(h: HWND, next: bool) {
    let query = content(GetDlgItem(h, SEARCH), false);
    if query.is_empty() {
        SetDlgItemTextW(h, COUNTER, wide("").as_ptr());
        return;
    }
    if active(h) == 3 {
        SendMessageW(GetDlgItem(h, VIEW), CB_SETCURSEL, 2, 0);
        show_view(h, 2);
    }
    let edit = GetDlgItem(h, TEXT);
    let text = content(edit, false);
    let Ok(re) = regex::RegexBuilder::new(&regex::escape(&query))
        .case_insensitive(true)
        .build()
    else {
        return;
    };
    let mut end = 0u32;
    SendMessageW(edit, EM_GETSEL, 0, &mut end as *mut _ as isize);
    let pos = if next {
        byte_position(&text, end as usize)
    } else {
        0
    };
    let hits: Vec<_> = re.find_iter(&text).collect();
    if hits.is_empty() {
        SetDlgItemTextW(h, COUNTER, wide("无匹配").as_ptr());
        return;
    }
    let idx = hits.iter().position(|m| m.start() >= pos).unwrap_or(0);
    select(h, hits[idx].range(), &text);
    locate_caret(h);
    SetDlgItemTextW(
        h,
        COUNTER,
        wide(&format!("{} / {}", idx + 1, hits.len())).as_ptr(),
    );
}
unsafe fn hit_image(h: HWND) {
    let child = GetDlgItem(h, IMAGE);
    let mut p: POINT = mem::zeroed();
    GetCursorPos(&mut p);
    ScreenToClient(child, &mut p);
    let mut rect = mem::zeroed();
    GetClientRect(child, &mut rect);
    let index = VIEWS.with(|all| {
        let all = all.borrow();
        let v = all.get(&(h as usize))?;
        let (scale, x, y) = transform(v, rect.right, rect.bottom);
        let px = ((p.x - x) as f64 / scale) as i32;
        let py = ((p.y - y) as f64 / scale) as i32;
        v.rows
            .iter()
            .position(|(_, b)| px >= b.left && px < b.right && py >= b.top && py < b.bottom)
    });
    if let Some(i) = index {
        let view = GetDlgItem(h, VIEW);
        SendMessageW(view, CB_SETCURSEL, 1, 0);
        show_view(h, 1);
        let text = content(GetDlgItem(h, TEXT), false);
        let r = VIEWS.with(|all| {
            let mut slots = all.borrow_mut();
            let v = slots.get_mut(&(h as usize))?;
            v.selected = Some(i);
            span_for(&v.rows, &text, i)
        });
        if let Some(r) = r {
            SetFocus(GetDlgItem(h, TEXT));
            select(h, r, &text)
        }
        repaint(h);
    }
}
pub(super) unsafe fn command(h: HWND, w: WPARAM) -> bool {
    match (w as u16 as i32, (w >> 16) as u32) {
        (VIEW, CBN_SELCHANGE) => show_view(h, active(h)),
        (SEARCH, EN_CHANGE) => find(h, false),
        (NEXT, BN_CLICKED) => find(h, true),
        (IMAGE, BN_CLICKED) => hit_image(h),
        (ZOOM, BN_CLICKED) => {
            let zoom = VIEWS.with(|v| {
                let mut slots = v.borrow_mut();
                let v = slots.get_mut(&(h as usize))?;
                v.zoom = !v.zoom;
                Some(v.zoom)
            });
            SetDlgItemTextW(
                h,
                ZOOM,
                wide(if zoom == Some(true) {
                    "适合窗口"
                } else {
                    "原图 1:1"
                })
                .as_ptr(),
            );
            repaint(h);
        }
        _ => return false,
    }
    true
}
pub(super) unsafe fn intercept(msg: &MSG) -> bool {
    if !matches!(msg.message, WM_KEYDOWN | WM_KEYUP | WM_LBUTTONUP) {
        return false;
    }
    let h = GetParent(msg.hwnd);
    if h.is_null() || !VIEWS.with(|v| v.borrow().contains_key(&(h as usize))) {
        return false;
    }
    let field = GetDlgCtrlID(msg.hwnd);
    if msg.message == WM_KEYDOWN {
        if msg.wParam == 0x46 && GetKeyState(VK_CONTROL as i32) < 0 {
            SetFocus(GetDlgItem(h, SEARCH));
            SendDlgItemMessageW(h, SEARCH, EM_SETSEL, 0, -1);
            return true;
        }
        if msg.wParam == VK_F3 as usize || (field == SEARCH && msg.wParam == VK_RETURN as usize) {
            find(h, true);
            return true;
        }
    } else if field == TEXT {
        PostMessageW(h, LOCATE, 0, 0);
    }
    false
}
