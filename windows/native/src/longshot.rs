use crate::capture::{copy_image, save_image, snapshot_region};
use crate::pixels::{Frame, Rect};
use crate::stitching::{Progress, Stitcher};
use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const FINISH: usize = 1;
const CANCEL: usize = 2;
const COPY: usize = 3;
const SAVE: usize = 4;
const PIN: usize = 5;
const AUTO: usize = 6;
const SPEED: usize = 8;
const TIMER: usize = 1;
#[path = "longshot_review.rs"]
mod review;

struct Session {
    stitcher: RefCell<Option<Stitcher>>,
    review: RefCell<Option<review::Review>>,
    live_preview: RefCell<Option<Frame>>,
    status_text: RefCell<String>,
    rect: Rect,
    horizontal: bool,
    outside: bool,
    speed: Cell<u8>, // 0 = 慢, 1 = 标准, 2 = 快
    finished: Cell<bool>,
    was_mismatch: Cell<bool>,
    automatic: Cell<bool>,
    target: Cell<HWND>,
    stationary: Cell<u8>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

pub fn start(first: &Frame, horizontal: bool) -> Result<(), String> {
    let mut stitcher = Stitcher::new(first, horizontal)?;
    let overlap_mode = crate::settings::directory()
        .ok()
        .and_then(|d| std::fs::read_to_string(d.join("settings.json")).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["LongShotOverlap"].as_u64())
        .unwrap_or(1);
    let min_corr = match overlap_mode {
        0 => 0.82, // 宽松
        2 => 0.93, // 严格
        _ => 0.88, // 标准
    };
    stitcher.set_min_correlation(min_corr);
    let rect = Rect {
        left: first.x,
        top: first.y,
        right: first
            .x
            .checked_add(first.width as i32)
            .ok_or("选区超出屏幕范围")?,
        bottom: first
            .y
            .checked_add(first.height as i32)
            .ok_or("选区超出屏幕范围")?,
    };
    if let Some(vp) = unsafe { detect_uia_viewport(rect, horizontal) } {
        let _ = stitcher.set_viewport(vp);
    }
    unsafe {
        let class = wide("TapSnap.Rust.LongShot");
        if !FindWindowW(class.as_ptr(), null()).is_null() {
            return Err("请先完成或取消正在进行的长截图".into());
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let (x, y, width, height, outside) = position(rect, style, ex)?;
        let hwnd = CreateWindowExW(
            ex,
            class.as_ptr(),
            wide("TapSnap 长截图").as_ptr(),
            style,
            x,
            y,
            width,
            height,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        crate::ui_theme::style_window(
            hwnd,
            crate::ui_theme::CornerStyle::RoundSmall,
            crate::ui_theme::Backdrop::None,
        );
        let initial_preview = stitcher.preview_sample(300, 310);
        let direction_label = if horizontal { "向右" } else { "向下" };
        let session = Rc::new(Session {
            stitcher: RefCell::new(Some(stitcher)),
            review: RefCell::new(None),
            live_preview: RefCell::new(Some(initial_preview)),
            status_text: RefCell::new(format!("请在选区内缓慢{direction_label}滚动")),
            rect,
            horizontal,
            outside,
            speed: Cell::new(1),
            finished: Cell::new(false),
            was_mismatch: Cell::new(false),
            automatic: Cell::new(false),
            target: Cell::new(null_mut()),
            stationary: Cell::new(0),
        });
        let state = Rc::into_raw(Rc::clone(&session));
        SetLastError(0);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        if GetLastError() != 0 {
            let error = std::io::Error::last_os_error().to_string();
            drop(Rc::from_raw(state));
            DestroyWindow(hwnd);
            return Err(error);
        }
        for (id, label, left, btn_w) in [
            (FINISH, "完成", 8, 68),
            (CANCEL, "取消", 82, 62),
            (AUTO, "自动滚动", 150, 84),
            (SPEED, "标准", 240, 56),
            (COPY, "复制", 8, 84),
            (SAVE, "另存为", 98, 84),
            (PIN, "贴图", 188, 84),
        ] {
            let button = CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD
                    | if matches!(id, FINISH | CANCEL | AUTO | SPEED) {
                        WS_VISIBLE
                    } else {
                        0
                    },
                left,
                5,
                btn_w,
                28,
                hwnd,
                id as HMENU,
                instance,
                null(),
            );
            if button.is_null() {
                let error = std::io::Error::last_os_error().to_string();
                DestroyWindow(hwnd);
                return Err(error);
            }
        }
        let direction = if horizontal { "向右" } else { "向下" };
        crate::ui_theme::modernize_dialog(hwnd);
        title(hwnd, &format!("请在选区内缓慢{direction}滚动"));
        if outside {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            // There is no space for a toolbar beside a full-screen selection. Keep our
            // window completely hidden until the last frame has been captured.
            let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            if RegisterHotKey(hwnd, FINISH as i32, modifiers, VK_RETURN as u32) == 0
                || RegisterHotKey(hwnd, CANCEL as i32, modifiers, VK_ESCAPE as u32) == 0
                || RegisterHotKey(hwnd, AUTO as i32, modifiers, VK_SPACE as u32) == 0
            {
                DestroyWindow(hwnd);
                return Err("全屏长截图快捷键已被占用，请缩小选区以显示控制栏".into());
            }
            let hint = format!("请在选区内缓慢{direction}滚动。\nCtrl+Alt+空格 自动滚动或暂停\nCtrl+Alt+Enter 完成，Ctrl+Alt+Esc 取消");
            MessageBoxW(
                null_mut(),
                wide(&hint).as_ptr(),
                wide("TapSnap 全屏长截图").as_ptr(),
                MB_OK,
            );
            if IsWindow(hwnd) == 0 {
                return Ok(());
            }
        }
        if SetTimer(hwnd, TIMER, 250, None) == 0 {
            DestroyWindow(hwnd);
            return Err("无法启动长截图采集".into());
        }
    }
    Ok(())
}

unsafe fn position(
    region: Rect,
    style: u32,
    ex: u32,
) -> Result<(i32, i32, i32, i32, bool), String> {
    let bounds = RECT {
        left: region.left,
        top: region.top,
        right: region.right,
        bottom: region.bottom,
    };
    let monitor = MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut size = RECT {
        left: 0,
        top: 0,
        right: 308,
        bottom: 380,
    };
    if AdjustWindowRectEx(&mut size, style, 0, ex) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let (w, h) = (size.right - size.left, size.bottom - size.top);
    let primary = info.rcWork;
    let mut areas = vec![primary];
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        param: LPARAM,
    ) -> BOOL {
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            (*(param as *mut Vec<RECT>)).push(info.rcWork);
        }
        1
    }
    EnumDisplayMonitors(
        null_mut(),
        null(),
        Some(collect),
        (&mut areas as *mut Vec<RECT>) as isize,
    );
    for area in &areas {
        if let Some((left, top)) = toolbar_position(region, *area, w, h) {
            return Ok((left, top, w, h, true));
        }
    }
    // Fall back to compact control strip if a tall live preview panel doesn't fit beside the selection.
    let mut compact = RECT {
        left: 0,
        top: 0,
        right: 308,
        bottom: 38,
    };
    if AdjustWindowRectEx(&mut compact, style, 0, ex) != 0 {
        let (cw, ch) = (compact.right - compact.left, compact.bottom - compact.top);
        for area in &areas {
            if let Some((left, top)) = toolbar_position(region, *area, cw, ch) {
                return Ok((left, top, cw, ch, true));
            }
        }
    }
    let x = region
        .left
        .clamp(primary.left, (primary.right - w).max(primary.left));
    let y = region
        .top
        .clamp(primary.top, (primary.bottom - h).max(primary.top));
    Ok((x, y, w, h, false))
}

fn toolbar_position(region: Rect, area: RECT, width: i32, height: i32) -> Option<(i32, i32)> {
    let x = region
        .left
        .clamp(area.left, (area.right - width).max(area.left));
    let y = region
        .top
        .clamp(area.top, (area.bottom - height).max(area.top));
    for (left, top) in [
        (x, region.bottom + 5),
        (x, region.top - height - 5),
        (region.right + 5, y),
        (region.left - width - 5, y),
        (x, y),
    ] {
        let right = left + width;
        let bottom = top + height;
        let intersects = left < region.right
            && right > region.left
            && top < region.bottom
            && bottom > region.top;
        if !intersects
            && left >= area.left
            && top >= area.top
            && right <= area.right
            && bottom <= area.bottom
        {
            return Some((left, top));
        }
    }
    None
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Session;
    if raw.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    if msg == WM_NCDESTROY {
        crate::webview_host::detach(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Rc::from_raw(raw));
        return DefWindowProcW(hwnd, msg, w, l);
    }
    Rc::increment_strong_count(raw);
    let session = Rc::from_raw(raw);
    match msg {
        WM_TIMER if w == TIMER && !session.finished.get() => {
            sample(hwnd, &session);
            if session.automatic.get() {
                scroll_once(hwnd, &session);
            }
        }
        WM_COMMAND | WM_HOTKEY => match w & 0xffff {
            FINISH if !session.finished.get() => {
                session.automatic.set(false);
                sample(hwnd, &session);
                session.finished.set(true);
                KillTimer(hwnd, TIMER);
                UnregisterHotKey(hwnd, FINISH as i32);
                UnregisterHotKey(hwnd, CANCEL as i32);
                UnregisterHotKey(hwnd, AUTO as i32);
                for id in [FINISH, CANCEL, COPY, SAVE, PIN, AUTO, SPEED] {
                    ShowWindow(
                        GetDlgItem(hwnd, id as i32),
                        if matches!(id, FINISH | CANCEL | AUTO | SPEED) {
                            SW_HIDE
                        } else {
                            SW_SHOW
                        },
                    );
                }
                let Some(stitcher) = session.stitcher.borrow_mut().take() else {
                    return 0;
                };
                let result = review::Review::new(stitcher.into_image(), session.horizontal);
                *session.review.borrow_mut() = Some(result);
                if let Err(error) = review::show(hwnd, session.horizontal) {
                    crate::desktop::report(hwnd, &error);
                }
                review::refresh(hwnd, &session);
                if session.was_mismatch.get() {
                    crate::desktop::report(hwnd, "已保留成功匹配的部分。");
                }
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
            CANCEL => {
                DestroyWindow(hwnd);
            }
            AUTO if !session.finished.get() => {
                if session.automatic.get() {
                    pause(hwnd, &session, "自动滚动已暂停");
                } else {
                    start_auto(hwnd, &session);
                }
            }
            SPEED if !session.finished.get() => {
                let next = (session.speed.get() + 1) % 3;
                session.speed.set(next);
                let label = ["慢速", "标准", "快速"][next as usize];
                SetWindowTextW(GetDlgItem(hwnd, SPEED as i32), wide(label).as_ptr());
            }
            action @ (COPY | SAVE | PIN | review::EDIT) if session.finished.get() => {
                let image = match session.review.borrow().as_ref().unwrap().output() {
                    Ok(image) => image,
                    Err(e) => {
                        crate::desktop::report(hwnd, &e);
                        return 0;
                    }
                };
                let result = match action {
                    COPY => copy_image(&image, hwnd).map(|_| true),
                    SAVE => save_image(&image, hwnd),
                    PIN => crate::pin::show(&image).map(|_| true),
                    _ => crate::desktop::edit_image((*image).clone()).map(|_| true),
                };
                match result {
                    Ok(true) => {
                        DestroyWindow(hwnd);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        MessageBoxW(
                            hwnd,
                            wide(&error).as_ptr(),
                            wide("TapSnap").as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            id if session.finished.get() => {
                review::command(hwnd, &session, id, w >> 16);
            }
            _ => {}
        },
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
            if let Some(res) = crate::ui_controls::handle_ctlcolor(msg, w) {
                return res;
            }
        }
        WM_ERASEBKGND => {
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            crate::ui_controls::erase_canvas(w as HDC, client);
            return 1;
        }
        WM_SIZE if crate::webview_host::has_host(hwnd) => {
            crate::webview_host::resize(hwnd);
        }
        WM_PAINT if session.finished.get() && crate::webview_host::has_host(hwnd) => {
            let mut ps: PAINTSTRUCT = zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
        }
        WM_PAINT if session.finished.get() => review::paint(hwnd, &session),
        WM_PAINT if !session.finished.get() => paint_live(hwnd, &session),
        WM_MOUSEWHEEL if session.finished.get() => review::scroll(hwnd, &session, (w >> 16) as i16),
        WM_KEYDOWN if w == VK_ESCAPE as usize => {
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER);
            UnregisterHotKey(hwnd, FINISH as i32);
            UnregisterHotKey(hwnd, CANCEL as i32);
            UnregisterHotKey(hwnd, AUTO as i32);
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

unsafe fn sample(hwnd: HWND, session: &Session) {
    let rect = session.rect;
    let mut panel: RECT = zeroed();
    if IsWindowVisible(hwnd) != 0
        && GetWindowRect(hwnd, &mut panel) != 0
        && panel.left < rect.right
        && panel.right > rect.left
        && panel.top < rect.bottom
        && panel.bottom > rect.top
    {
        session.was_mismatch.set(true);
        pause(hwnd, session, "请把控制栏移出截图选区");
        return;
    }
    let progress = match snapshot_region(rect) {
        Ok(next) => match session.stitcher.borrow_mut().as_mut() {
            Some(s) => s.append(next),
            None => return,
        },
        Err(error) => {
            session.was_mismatch.set(true);
            pause(hwnd, session, &error);
            return;
        }
    };
    match progress {
        Progress::Unchanged => {
            if session.automatic.get() && session.stationary.get() >= 5 {
                let msg = if session.horizontal {
                    "画面已停止移动（若应用不支持横向滚轮，可按住 Shift+滚轮或拖动滚动条）"
                } else {
                    "画面已停止移动，可以完成或继续手动滚动"
                };
                pause(hwnd, session, msg);
            }
        }
        Progress::Added => {
            session.was_mismatch.set(false);
            session.stationary.set(0);
            let (length, preview) = {
                let guard = session.stitcher.borrow();
                let s = guard.as_ref().unwrap();
                (s.length(), s.preview_sample(284, 290))
            };
            *session.live_preview.borrow_mut() = Some(preview);
            let direction = if session.horizontal {
                "向右"
            } else {
                "向下"
            };
            let msg = format!("{length} px · 继续{direction}滚动");
            *session.status_text.borrow_mut() = msg.clone();
            title(hwnd, &msg);
            if session.outside {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        Progress::Reversed | Progress::Mismatch => {
            session.was_mismatch.set(true);
            pause(hwnd, session, "未匹配 · 请回到上次位置后缓慢滚动");
        }
        Progress::Limit => {
            session.was_mismatch.set(true);
            KillTimer(hwnd, TIMER);
            pause(hwnd, session, "已到达图像大小上限，请完成");
        }
    }
}

unsafe fn start_auto(hwnd: HWND, session: &Session) {
    let r = session.rect;
    let rect = RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mon = MonitorFromRect(&rect, MONITOR_DEFAULTTONULL);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if mon.is_null() || GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let area = mi.rcMonitor;
    let (left, top) = (r.left.max(area.left), r.top.max(area.top));
    let (right, bottom) = (r.right.min(area.right), r.bottom.min(area.bottom));
    let point = POINT {
        x: left + (right - left) / 2,
        y: top + (bottom - top) / 2,
    };
    let target = GetAncestor(WindowFromPoint(point), GA_ROOT);
    if target.is_null() || target == hwnd || SetCursorPos(point.x, point.y) == 0 {
        title(hwnd, "未找到可滚动的窗口");
        return;
    }
    session.stationary.set(0);
    session.target.set(target);
    session.automatic.set(true);
    SetWindowTextW(GetDlgItem(hwnd, AUTO as i32), wide("暂停滚动").as_ptr());
    title(hwnd, "正在自动滚动 · 移出选区可暂停");
}

unsafe fn pause(hwnd: HWND, session: &Session, status: &str) {
    if session.automatic.replace(false) {
        SetWindowTextW(GetDlgItem(hwnd, AUTO as i32), wide("自动滚动").as_ptr());
    }
    *session.status_text.borrow_mut() = status.to_owned();
    title(hwnd, status);
    if session.outside {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn paint_live(hwnd: HWND, session: &Session) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut client: RECT = zeroed();
    GetClientRect(hwnd, &mut client);
    if !dc.is_null() && client.bottom > 56 {
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96);
        let (dims, segs) = session
            .stitcher
            .borrow()
            .as_ref()
            .map(|s| (s.dimensions(), s.segments()))
            .unwrap_or(((0, 0), 1));
        let status_copy = session.status_text.borrow().clone();
        let preview = session.live_preview.borrow();
        let _ = crate::ui_controls::paint_d2d(dc, client, dpi, |ui| {
            use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
            let p = ui.palette;
            let w = client.right as f32;
            let h = client.bottom as f32;
            ui.fill_rect(
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                p.canvas,
            );
            // Status header card
            let card = D2D_RECT_F {
                left: 8.0,
                top: 40.0,
                right: w - 8.0,
                bottom: 84.0,
            };
            ui.draw_card(card, 8.0);
            let dim_text = format!("{} × {} px", dims.0, dims.1);
            ui.draw_text(
                &dim_text,
                D2D_RECT_F {
                    left: card.left + 10.0,
                    top: card.top + 4.0,
                    right: card.right - 74.0,
                    bottom: card.top + 22.0,
                },
                12.0,
                1,
                crate::ui_controls::Align::Left,
                p.text,
                false,
            );
            let badge_bg = if session.automatic.get() {
                p.accent_soft
            } else {
                p.success_soft
            };
            let badge_fg = if session.automatic.get() {
                p.accent
            } else {
                p.success
            };
            ui.draw_badge(
                D2D_RECT_F {
                    left: card.right - 66.0,
                    top: card.top + 5.0,
                    right: card.right - 8.0,
                    bottom: card.top + 21.0,
                },
                &format!("{segs} 段"),
                badge_bg,
                badge_fg,
            );
            ui.draw_text(
                &status_copy,
                D2D_RECT_F {
                    left: card.left + 10.0,
                    top: card.top + 23.0,
                    right: card.right - 10.0,
                    bottom: card.bottom - 3.0,
                },
                10.8,
                0,
                crate::ui_controls::Align::Left,
                p.muted,
                false,
            );
            // Live stitched thumbnail viewport
            let vp = D2D_RECT_F {
                left: 8.0,
                top: 92.0,
                right: w - 8.0,
                bottom: h - 8.0,
            };
            if vp.bottom > vp.top + 24.0 {
                ui.draw_card(vp, 8.0);
                if let Some(img) = preview.as_ref() {
                    let avail_w = (vp.right - vp.left - 12.0).max(1.0);
                    let avail_h = (vp.bottom - vp.top - 12.0).max(1.0);
                    let s = (avail_w / img.width.max(1) as f32)
                        .min(avail_h / img.height.max(1) as f32)
                        .min(1.0);
                    let dw = img.width as f32 * s;
                    let dh = img.height as f32 * s;
                    let left = vp.left + 6.0 + (avail_w - dw) * 0.5;
                    let top = vp.top + 6.0 + (avail_h - dh) * 0.5;
                    ui.draw_bgra(
                        D2D_RECT_F {
                            left,
                            top,
                            right: left + dw,
                            bottom: top + dh,
                        },
                        img.width,
                        img.height,
                        &img.bgra,
                    );
                }
            }
        });
    }
    EndPaint(hwnd, &ps);
}

unsafe fn detect_uia_viewport(selection: Rect, horizontal: bool) -> Option<Rect> {
    use windows::Win32::{
        Foundation::POINT as WinPoint,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationScrollPattern, UIA_ScrollPatternId,
        },
    };
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let uia: IUIAutomation =
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let cx = selection.left + (selection.right - selection.left) / 2;
    let cy = selection.top + (selection.bottom - selection.top) / 2;
    let mut el = uia.ElementFromPoint(WinPoint { x: cx, y: cy }).ok()?;
    let walker = uia.ControlViewWalker().ok()?;
    for _ in 0..12 {
        if let Ok(pattern) =
            el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
        {
            let scrollable = if horizontal {
                pattern
                    .CurrentHorizontallyScrollable()
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
            } else {
                pattern
                    .CurrentVerticallyScrollable()
                    .map(|b| b.as_bool())
                    .unwrap_or(false)
            };
            if scrollable {
                if let Ok(bounds) = el.CurrentBoundingRectangle() {
                    let vp = Rect {
                        left: bounds.left.max(selection.left),
                        top: bounds.top.max(selection.top),
                        right: bounds.right.min(selection.right),
                        bottom: bounds.bottom.min(selection.bottom),
                    };
                    let (w, h) = (vp.right - vp.left, vp.bottom - vp.top);
                    let valid = if horizontal {
                        w > 32 && h > 16
                    } else {
                        w > 16 && h > 32
                    };
                    if valid && vp != selection {
                        return Some(vp);
                    }
                }
                break;
            }
        }
        el = walker.GetParentElement(&el).ok()?;
    }
    None
}

unsafe fn try_uia_scroll(point: POINT, horizontal: bool, speed: u8) -> bool {
    use windows::Win32::{
        Foundation::POINT as WinPoint,
        System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED},
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationScrollPattern, ScrollAmount_LargeIncrement,
            ScrollAmount_NoAmount, ScrollAmount_SmallIncrement, UIA_ScrollPatternId,
        },
    };
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let Ok(uia): Result<IUIAutomation, _> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else {
        return false;
    };
    let Ok(mut el) = uia.ElementFromPoint(WinPoint { x: point.x, y: point.y }) else {
        return false;
    };
    let Ok(walker) = uia.ControlViewWalker() else {
        return false;
    };
    let amount = if speed >= 2 {
        ScrollAmount_LargeIncrement
    } else {
        ScrollAmount_SmallIncrement
    };
    for _ in 0..12 {
        if let Ok(pattern) = el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) {
            let can_scroll = if horizontal {
                pattern.CurrentHorizontallyScrollable().map(|b| b.as_bool()).unwrap_or(false)
            } else {
                pattern.CurrentVerticallyScrollable().map(|b| b.as_bool()).unwrap_or(false)
            };
            if can_scroll {
                let (h_amt, v_amt) = if horizontal {
                    (amount, ScrollAmount_NoAmount)
                } else {
                    (ScrollAmount_NoAmount, amount)
                };
                if pattern.Scroll(h_amt, v_amt).is_ok() {
                    return true;
                }
            }
        }
        let Ok(parent) = walker.GetParentElement(&el) else {
            break;
        };
        el = parent;
    }
    false
}

unsafe fn scroll_once(hwnd: HWND, session: &Session) {
    let mut cursor: POINT = zeroed();
    let r = session.rect;
    if GetCursorPos(&mut cursor) == 0
        || cursor.x < r.left
        || cursor.x >= r.right
        || cursor.y < r.top
        || cursor.y >= r.bottom
        || GetAncestor(WindowFromPoint(cursor), GA_ROOT) != session.target.get()
        || GetAsyncKeyState(VK_LBUTTON as i32) < 0
        || GetAsyncKeyState(VK_RBUTTON as i32) < 0
    {
        pause(hwnd, session, "自动滚动已暂停");
        return;
    }
    if [VK_CONTROL, VK_MENU, VK_SHIFT]
        .iter()
        .any(|&k| GetAsyncKeyState(k as i32) < 0)
    {
        return;
    }
    let speed_factor = match session.speed.get() {
        0 => 0.65_f64,
        2 => 1.45_f64,
        _ => 1.0_f64,
    };
    if try_uia_scroll(cursor, session.horizontal, session.speed.get()) {
        session
            .stationary
            .set(session.stationary.get().saturating_add(1));
        return;
    }
    let extent = if session.horizontal {
        (r.right - r.left).max(120)
    } else {
        (r.bottom - r.top).max(120)
    };
    let delta = ((f64::from(extent) * 0.25 * speed_factor).round() as i32).clamp(90, 360);
    let mut input: INPUT = zeroed();
    input.r#type = INPUT_MOUSE;
    input.Anonymous.mi.dwFlags = if session.horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    input.Anonymous.mi.mouseData = if session.horizontal {
        delta as u32
    } else {
        (-delta) as u32
    };
    if SendInput(1, &input, size_of::<INPUT>() as i32) == 1 {
        session
            .stationary
            .set(session.stationary.get().saturating_add(1));
    } else {
        pause(hwnd, session, "无法控制目标窗口，请手动滚动");
    }
}

unsafe fn title(hwnd: HWND, status: &str) {
    SetWindowTextW(hwnd, wide(&format!("TapSnap 长截图 · {status}")).as_ptr());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolbar_can_use_a_second_monitor_with_negative_coordinates() {
        let selected = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let same = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let other = RECT {
            left: -1280,
            top: -240,
            right: 0,
            bottom: 740,
        };
        assert!(toolbar_position(selected, same, 340, 72).is_none());
        let (x, y) = toolbar_position(selected, other, 340, 72).unwrap();
        assert!(x >= -1280 && x + 340 <= 0 && y >= -240 && y + 72 <= 740);
    }
}
