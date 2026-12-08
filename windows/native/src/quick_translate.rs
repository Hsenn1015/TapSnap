use crate::capture::copy_unicode;
use crate::ocr::TextBox;
use crate::pixels::Frame;
use crate::ui_controls::{paint_d2d, Align, ButtonTone, UiCanvas};
use crate::ui_theme::{style_window, Backdrop, CornerStyle};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    rc::Rc,
    sync::{Arc, Mutex},
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_ESCAPE, VK_SPACE},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "TapSnap.Rust.QuickTranslate";
const WM_TRANSLATE_UPDATE: u32 = WM_APP + 77;
const ENGINES: &[(&str, &str)] = &[
    ("Google", "Google"),
    ("Baidu", "百度"),
    ("DeepL", "DeepL"),
    ("Local", "本机"),
    ("DeepSeek", "DeepSeek"),
    ("Qwen", "千问"),
    ("Custom", "自定义"),
];

const CARD_STYLES: &[&str] = &[
    "分块卡片",
    "语义胶囊",
    "聚光取词",
    "双语高亮",
    "灵动岛",
];

#[derive(Clone)]
enum HitAction {
    Engine(&'static str),
    CycleCardStyle,
    ToggleOverlay,
    CopyResult,
    OpenFull,
    Close,
}

#[derive(Clone, Default)]
struct SharedState {
    generation: u64,
    status: String,
    source_text: String,
    lines: Vec<TextBox>,
    translated: String,
    translated_lines: Vec<String>,
    error: Option<String>,
    busy: bool,
}

struct WindowState {
    frame: Frame,
    shared: Arc<Mutex<SharedState>>,
    service: String,
    card_style: u8,
    overlay_mode: bool,
    peeking: bool,
    scroll_y: f32,
    hover: Option<usize>,
    hits: Vec<(D2D_RECT_F, HitAction)>,
    copied_hint: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) unsafe fn show(frame: Frame) -> Result<(), String> {
    let class = wide(CLASS);
    let existing = FindWindowW(class.as_ptr(), null());
    if !existing.is_null() {
        DestroyWindow(existing);
    }
    let instance = GetModuleHandleW(null());
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }

    let anchor = POINT {
        x: frame.x + (frame.width as i32 / 2),
        y: frame.y + (frame.height as i32 / 2),
    };
    let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let area = if GetMonitorInfoW(monitor, &mut mi) != 0 {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        }
    };
    let win_w = 540.min((area.right - area.left - 32).max(360));
    let win_h = 420.min((area.bottom - area.top - 48).max(300));
    let desired_x = if frame.x + frame.width as i32 + 12 + win_w <= area.right {
        frame.x + frame.width as i32 + 12
    } else if frame.x - 12 - win_w >= area.left {
        frame.x - 12 - win_w
    } else {
        area.left + (area.right - area.left - win_w) / 2
    };
    let desired_y = frame
        .y
        .clamp(area.top + 12, (area.bottom - win_h - 12).max(area.top + 12));

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        class.as_ptr(),
        wide("TapSnap · 截图秒译").as_ptr(),
        WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN,
        desired_x,
        desired_y,
        win_w,
        win_h,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    style_window(hwnd, CornerStyle::Round, Backdrop::None);
    crate::ui_theme::set_border_color(hwnd, 0x004a443e);

    let service = crate::translation::current_service();
    let card_style = super::floating::config()
        .ok()
        .and_then(|v| v["QuickTranslateStyle"].as_u64())
        .unwrap_or(0) as u8;
    let shared = Arc::new(Mutex::new(SharedState {
        generation: 1,
        status: "正在识别选区文字…".into(),
        busy: true,
        ..Default::default()
    }));
    let state = Rc::new(RefCell::new(WindowState {
        frame: frame.clone(),
        shared: Arc::clone(&shared),
        service: service.clone(),
        card_style,
        overlay_mode: false,
        peeking: false,
        scroll_y: 0.0,
        hover: None,
        hits: Vec::new(),
        copied_hint: false,
    }));
    let raw = Rc::into_raw(Rc::clone(&state));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);

    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    spawn_ocr_and_translate(hwnd, frame, service, shared, 1);
    Ok(())
}

fn spawn_ocr_and_translate(
    hwnd: HWND,
    frame: Frame,
    service: String,
    shared: Arc<Mutex<SharedState>>,
    generation: u64,
) {
    let target = hwnd as usize;
    let _ = std::thread::Builder::new()
        .name("tapsnap-quick-translate".into())
        .spawn(move || {
            let notify = || unsafe {
                let h = target as HWND;
                if IsWindow(h) != 0 {
                    PostMessageW(h, WM_TRANSLATE_UPDATE, 0, 0);
                }
            };
            let lines = match crate::ocr::read_line_boxes(&frame) {
                Ok(l) if !l.is_empty() => l,
                Ok(_) => {
                    if let Ok(mut g) = shared.lock() {
                        if g.generation == generation {
                            g.busy = false;
                            g.error = Some("选区内未识别到可翻译的文字。".into());
                            g.status = "未识别到文字".into();
                        }
                    }
                    notify();
                    return;
                }
                Err(e) => {
                    if let Ok(mut g) = shared.lock() {
                        if g.generation == generation {
                            g.busy = false;
                            g.error = Some(e);
                            g.status = "识别失败".into();
                        }
                    }
                    notify();
                    return;
                }
            };
            let joined = lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Ok(mut g) = shared.lock() {
                if g.generation != generation {
                    return;
                }
                g.source_text = joined.clone();
                g.lines = lines;
                g.status = format!("正在通过 {service} 翻译…");
            }
            notify();
            run_translation_only(target, joined, service, shared, generation);
        });
}

fn run_translation_only(
    target_hwnd: usize,
    source_text: String,
    service: String,
    shared: Arc<Mutex<SharedState>>,
    generation: u64,
) {
    let notify = || unsafe {
        let h = target_hwnd as HWND;
        if IsWindow(h) != 0 {
            PostMessageW(h, WM_TRANSLATE_UPDATE, 0, 0);
        }
    };
    let result = crate::translation::prepare_service(&service).and_then(|profile| {
        let mut live = String::new();
        profile.translate_streaming(&source_text, |delta| {
            live.push_str(delta);
            if let Ok(mut g) = shared.lock() {
                if g.generation == generation {
                    g.translated = live.clone();
                    g.status = format!("{service} · 流式译文中…");
                }
            }
            notify();
        })
    });
    if let Ok(mut g) = shared.lock() {
        if g.generation != generation {
            return;
        }
        g.busy = false;
        match result {
            Ok(out) => {
                g.translated_lines = out
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                g.translated = out;
                g.error = None;
                g.status = format!("{service} · 译文就绪");
            }
            Err(e) => {
                g.error = Some(e);
                g.status = format!("{service} 翻译失败");
            }
        }
    }
    notify();
}

unsafe fn trigger_retranslate(hwnd: HWND, state: &mut WindowState, service: &str) {
    state.service = service.to_owned();
    state.copied_hint = false;
    let (generation, source_text, has_source) = {
        let Ok(mut g) = state.shared.lock() else {
            return;
        };
        g.generation += 1;
        g.busy = true;
        g.error = None;
        g.status = format!("正在切换至 {service} 翻译…");
        (g.generation, g.source_text.clone(), !g.source_text.is_empty())
    };
    InvalidateRect(hwnd, null(), 0);
    if has_source {
        let shared = Arc::clone(&state.shared);
        let svc = service.to_owned();
        let target = hwnd as usize;
        let _ = std::thread::Builder::new()
            .name("tapsnap-retranslate".into())
            .spawn(move || {
                run_translation_only(target, source_text, svc, shared, generation);
            });
    } else {
        spawn_ocr_and_translate(
            hwnd,
            state.frame.clone(),
            service.to_owned(),
            Arc::clone(&state.shared),
            generation,
        );
    }
}

unsafe fn paint(hwnd: HWND, state: &mut WindowState) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    let dpi = GetDpiForWindow(hwnd).max(96);
    let snapshot = state
        .shared
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    let mut new_hits = Vec::new();
    let card_style = state.card_style % (CARD_STYLES.len() as u8);
    let overlay_mode = state.overlay_mode;
    let peeking = state.peeking;
    let active_service = state.service.clone();
    let hover = state.hover;
    let copied_hint = state.copied_hint;
    let scroll_y = state.scroll_y;
    let frame = &state.frame;

    paint_d2d(dc, client, dpi, |ui: &UiCanvas<'_>| {
        let mut p = ui.palette;
        if card_style == 4 {
            // 灵动岛气泡：深邃纯黑高对比玻璃质感
            p.canvas = crate::ui_controls::rgba(11, 12, 16, 1.0);
            p.sidebar = crate::ui_controls::rgba(16, 18, 24, 1.0);
            p.card = crate::ui_controls::rgba(22, 24, 32, 1.0);
            p.text = crate::ui_controls::rgba(248, 250, 252, 0.98);
            p.muted = crate::ui_controls::rgba(160, 170, 188, 0.92);
        } else if card_style == 2 {
            // 聚光取词：高亮聚光焦点色
            p.accent = crate::ui_controls::rgba(245, 158, 11, 1.0);
        }
        let w = client.right.max(1) as f32;
        let h = client.bottom.max(1) as f32;

        // Background + outer rim
        ui.fill_rect(
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            },
            p.canvas,
        );

        // Header bar (draggable)
        let header_h = ui.dp(42.0);
        ui.fill_rect(
            D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: header_h,
            },
            p.sidebar,
        );
        ui.draw_text(
            "TapSnap · 秒译",
            D2D_RECT_F {
                left: ui.dp(12.0),
                top: 0.0,
                right: ui.dp(130.0),
                bottom: header_h,
            },
            13.0,
            1,
            Align::Left,
            p.text,
            false,
        );

        // Action buttons on right side of header
        let btn_h = ui.dp(26.0);
        let btn_y = (header_h - btn_h) * 0.5;
        let close_r = D2D_RECT_F {
            left: w - ui.dp(32.0),
            top: btn_y,
            right: w - ui.dp(8.0),
            bottom: btn_y + btn_h,
        };
        let full_r = D2D_RECT_F {
            left: close_r.left - ui.dp(62.0),
            top: btn_y,
            right: close_r.left - ui.dp(5.0),
            bottom: btn_y + btn_h,
        };
        let style_r = D2D_RECT_F {
            left: full_r.left - ui.dp(74.0),
            top: btn_y,
            right: full_r.left - ui.dp(5.0),
            bottom: btn_y + btn_h,
        };
        let mode_r = D2D_RECT_F {
            left: style_r.left - ui.dp(74.0),
            top: btn_y,
            right: style_r.left - ui.dp(5.0),
            bottom: btn_y + btn_h,
        };
        let copy_r = D2D_RECT_F {
            left: mode_r.left - ui.dp(74.0),
            top: btn_y,
            right: mode_r.left - ui.dp(5.0),
            bottom: btn_y + btn_h,
        };

        let mut push_btn = |r: D2D_RECT_F, label: &str, tone: ButtonTone, act: HitAction| {
            let idx = new_hits.len();
            ui.draw_button(r, label, tone, hover == Some(idx), false);
            new_hits.push((r, act));
        };
        push_btn(
            copy_r,
            if copied_hint { "已复制 ✓" } else { "复制译文" },
            ButtonTone::Primary,
            HitAction::CopyResult,
        );
        push_btn(
            mode_r,
            if overlay_mode { "卡片对照" } else { "原图覆译" },
            ButtonTone::Secondary,
            HitAction::ToggleOverlay,
        );
        push_btn(
            style_r,
            CARD_STYLES[card_style as usize],
            ButtonTone::Subtle,
            HitAction::CycleCardStyle,
        );
        push_btn(full_r, "完整窗", ButtonTone::Subtle, HitAction::OpenFull);
        push_btn(close_r, "✕", ButtonTone::Subtle, HitAction::Close);

        // Engine switcher strip
        let strip_y = header_h + ui.dp(8.0);
        let strip_h = ui.dp(26.0);
        let mut ex = ui.dp(12.0);
        for &(id, label) in ENGINES {
            let bw = ui.dp((label.chars().count() as f32 * 10.0 + 20.0).max(52.0));
            if ex + bw > w - ui.dp(12.0) {
                break;
            }
            let r = D2D_RECT_F {
                left: ex,
                top: strip_y,
                right: ex + bw,
                bottom: strip_y + strip_h,
            };
            let selected = active_service.eq_ignore_ascii_case(id);
            let idx = new_hits.len();
            ui.draw_button(
                r,
                label,
                if selected {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Subtle
                },
                hover == Some(idx),
                false,
            );
            new_hits.push((r, HitAction::Engine(id)));
            ex += bw + ui.dp(6.0);
        }

        // Main content area
        let body_top = strip_y + strip_h + ui.dp(10.0);
        let footer_h = ui.dp(28.0);
        let body_bottom = (h - footer_h - ui.dp(6.0)).max(body_top + ui.dp(80.0));
        let pad = ui.dp(12.0);

        if overlay_mode {
            let stage = D2D_RECT_F {
                left: pad,
                top: body_top,
                right: w - pad,
                bottom: body_bottom,
            };
            ui.draw_card(stage, ui.dp(10.0));
            let avail_w = (stage.right - stage.left - ui.dp(12.0)).max(1.0);
            let avail_h = (stage.bottom - stage.top - ui.dp(12.0)).max(1.0);
            let fit = (avail_w / frame.width.max(1) as f32)
                .min(avail_h / frame.height.max(1) as f32)
                .min(1.0);
            let img_w = frame.width as f32 * fit;
            let img_h = frame.height as f32 * fit;
            let img_l = stage.left + (stage.right - stage.left - img_w) * 0.5;
            let img_t = stage.top + (stage.bottom - stage.top - img_h) * 0.5;
            let img_r = D2D_RECT_F {
                left: img_l,
                top: img_t,
                right: img_l + img_w,
                bottom: img_t + img_h,
            };
            ui.draw_bgra(img_r, frame.width, frame.height, &frame.bgra);

            if !peeking && !snapshot.translated_lines.is_empty() && !snapshot.lines.is_empty() {
                for (i, line_box) in snapshot.lines.iter().enumerate() {
                    let Some(tr) = snapshot
                        .translated_lines
                        .get(i)
                        .or_else(|| snapshot.translated_lines.last())
                    else {
                        continue;
                    };
                    let b = line_box.bounds;
                    let pill = D2D_RECT_F {
                        left: img_l + b.left as f32 * fit - 2.0,
                        top: img_t + b.top as f32 * fit - 2.0,
                        right: (img_l + b.right as f32 * fit + 4.0).min(stage.right - 6.0),
                        bottom: (img_t + b.bottom as f32 * fit + 2.0).min(stage.bottom - 6.0),
                    };
                    let bg = if p.dark {
                        crate::ui_controls::rgba(18, 22, 30, 0.92)
                    } else {
                        crate::ui_controls::rgba(255, 255, 255, 0.94)
                    };
                    ui.fill_rounded(pill, 4.0, bg);
                    ui.stroke_rounded(pill, 4.0, p.accent_soft, 1.0);
                    let font_sz = ((pill.bottom - pill.top) * 0.66).clamp(10.0, 16.0) / ui.scale;
                    ui.draw_text(
                        tr,
                        D2D_RECT_F {
                            left: pill.left + 4.0,
                            top: pill.top,
                            right: pill.right - 4.0,
                            bottom: pill.bottom,
                        },
                        font_sz,
                        0,
                        Align::Left,
                        p.text,
                        false,
                    );
                }
            }
        } else {
            let body_h = body_bottom - body_top;
            let src_h = (body_h * 0.34).clamp(ui.dp(68.0), ui.dp(120.0));
            let src_card = D2D_RECT_F {
                left: pad,
                top: body_top,
                right: w - pad,
                bottom: body_top + src_h,
            };
            ui.draw_card(src_card, ui.dp(10.0));
            ui.draw_text(
                "原文",
                D2D_RECT_F {
                    left: src_card.left + ui.dp(12.0),
                    top: src_card.top + ui.dp(8.0),
                    right: src_card.right - ui.dp(12.0),
                    bottom: src_card.top + ui.dp(24.0),
                },
                11.0,
                1,
                Align::Left,
                p.muted,
                false,
            );
            let src_display = if snapshot.source_text.is_empty() {
                "正在识别文字…"
            } else {
                &snapshot.source_text
            };
            ui.draw_text(
                src_display,
                D2D_RECT_F {
                    left: src_card.left + ui.dp(12.0),
                    top: src_card.top + ui.dp(26.0),
                    right: src_card.right - ui.dp(12.0),
                    bottom: src_card.bottom - ui.dp(8.0),
                },
                12.0,
                0,
                Align::Left,
                p.muted,
                true,
            );

            let dst_card = D2D_RECT_F {
                left: pad,
                top: src_card.bottom + ui.dp(10.0),
                right: w - pad,
                bottom: body_bottom,
            };
            ui.draw_card(dst_card, ui.dp(10.0));
            ui.draw_text(
                "译文",
                D2D_RECT_F {
                    left: dst_card.left + ui.dp(12.0),
                    top: dst_card.top + ui.dp(8.0),
                    right: dst_card.right - ui.dp(12.0),
                    bottom: dst_card.top + ui.dp(24.0),
                },
                11.0,
                1,
                Align::Left,
                p.accent,
                false,
            );
            let dst_display = if let Some(err) = snapshot.error.as_deref() {
                err
            } else if snapshot.busy && snapshot.translated.is_empty() {
                &snapshot.status
            } else {
                &snapshot.translated
            };
            let dst_color = if snapshot.error.is_some() {
                p.danger
            } else {
                p.text
            };
            ui.draw_text(
                dst_display,
                D2D_RECT_F {
                    left: dst_card.left + ui.dp(12.0),
                    top: dst_card.top + ui.dp(28.0) - scroll_y,
                    right: dst_card.right - ui.dp(12.0),
                    bottom: dst_card.bottom - ui.dp(8.0),
                },
                13.5,
                0,
                Align::Left,
                dst_color,
                true,
            );
        }

        // Footer status bar
        let hint = if overlay_mode {
            if peeking {
                "正在透视原图 · 松开 Space 恢复译文".to_owned()
            } else {
                format!("{} · 按住 Space 透视原图 · Esc 关闭", snapshot.status)
            }
        } else {
            format!("{} · Ctrl+C 复制 · Esc 关闭", snapshot.status)
        };
        ui.draw_text(
            &hint,
            D2D_RECT_F {
                left: pad,
                top: body_bottom + ui.dp(4.0),
                right: w - pad,
                bottom: h - ui.dp(4.0),
            },
            11.0,
            0,
            Align::Left,
            p.muted,
            false,
        );
    });

    state.hits = new_hits;
    EndPaint(hwnd, &ps);
}

fn hit_index(state: &WindowState, x: f32, y: f32) -> Option<usize> {
    state.hits.iter().position(|(r, _)| {
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    })
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<WindowState>;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(raw);
    let rc = Rc::from_raw(raw);
    match msg {
        WM_ERASEBKGND => return 1,
        WM_TRANSLATE_UPDATE => {
            InvalidateRect(hwnd, null(), 0);
        }
        WM_PAINT => {
            if let Ok(mut state) = rc.try_borrow_mut() {
                paint(hwnd, &mut state);
            }
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (l & 0xffff) as i16 as i32,
                y: ((l >> 16) & 0xffff) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let dpi = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            let on_btn = rc
                .try_borrow()
                .ok()
                .is_some_and(|s| hit_index(&s, pt.x as f32, pt.y as f32).is_some());
            if !on_btn && (pt.y as f32) <= 42.0 * dpi {
                return HTCAPTION as LRESULT;
            }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_MOUSEMOVE => {
            let x = (l & 0xffff) as i16 as f32;
            let y = ((l >> 16) & 0xffff) as i16 as f32;
            if let Ok(mut s) = rc.try_borrow_mut() {
                let next = hit_index(&s, x, y);
                if next != s.hover {
                    s.hover = next;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        WM_LBUTTONDOWN => {
            let x = (l & 0xffff) as i16 as f32;
            let y = ((l >> 16) & 0xffff) as i16 as f32;
            let action = rc
                .try_borrow()
                .ok()
                .and_then(|s| hit_index(&s, x, y).map(|i| s.hits[i].1.clone()));
            if let Some(act) = action {
                match act {
                    HitAction::Close => {
                        DestroyWindow(hwnd);
                    }
                    HitAction::CycleCardStyle => {
                        if let Ok(mut s) = rc.try_borrow_mut() {
                            s.card_style = (s.card_style + 1) % (CARD_STYLES.len() as u8);
                            let next = s.card_style;
                            let _ = super::floating::update_settings(|m| {
                                m.insert(
                                    "QuickTranslateStyle".to_owned(),
                                    serde_json::Value::from(next),
                                );
                            });
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                    HitAction::ToggleOverlay => {
                        if let Ok(mut s) = rc.try_borrow_mut() {
                            s.overlay_mode = !s.overlay_mode;
                            s.peeking = false;
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                    HitAction::CopyResult => {
                        let text = rc
                            .try_borrow()
                            .ok()
                            .and_then(|s| s.shared.lock().ok().map(|g| g.translated.clone()))
                            .unwrap_or_default();
                        if !text.is_empty() && copy_unicode(&text, hwnd).is_ok() {
                            if let Ok(mut s) = rc.try_borrow_mut() {
                                s.copied_hint = true;
                            }
                            InvalidateRect(hwnd, null(), 0);
                        }
                    }
                    HitAction::OpenFull => {
                        let frame = rc.try_borrow().ok().map(|s| s.frame.clone());
                        DestroyWindow(hwnd);
                        if let Some(f) = frame {
                            let _ = super::text_reader::start(super::text_reader::Task::Translation, f);
                        }
                    }
                    HitAction::Engine(svc) => {
                        if let Ok(mut s) = rc.try_borrow_mut() {
                            trigger_retranslate(hwnd, &mut s, svc);
                        }
                    }
                }
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((w >> 16) as i16) as f32;
            if let Ok(mut s) = rc.try_borrow_mut() {
                if !s.overlay_mode {
                    s.scroll_y = (s.scroll_y - delta * 0.25).clamp(0.0, 1200.0);
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        WM_KEYDOWN => {
            let vk = w as u16;
            if vk == VK_ESCAPE {
                DestroyWindow(hwnd);
            } else if vk == VK_SPACE {
                if let Ok(mut s) = rc.try_borrow_mut() {
                    if s.overlay_mode && !s.peeking {
                        s.peeking = true;
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            } else if w == b'C' as usize && GetKeyState(VK_CONTROL as i32) < 0 {
                let text = rc
                    .try_borrow()
                    .ok()
                    .and_then(|s| s.shared.lock().ok().map(|g| g.translated.clone()))
                    .unwrap_or_default();
                if !text.is_empty() && copy_unicode(&text, hwnd).is_ok() {
                    if let Ok(mut s) = rc.try_borrow_mut() {
                        s.copied_hint = true;
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        WM_KEYUP if w as u16 == VK_SPACE => {
            if let Ok(mut s) = rc.try_borrow_mut() {
                if s.peeking {
                    s.peeking = false;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}
