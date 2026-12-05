use crate::capture::{choose_output_type, copy_file, snapshot_recording};
use crate::pixels::Rect;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};
use windows_sys::w;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[path = "recording_audio.rs"]
mod audio;
#[path = "recording_camera.rs"]
mod camera;
#[path = "recording_gif.rs"]
mod gif_export;
#[path = "recording_ink.rs"]
mod ink;
#[path = "recording_mouse.rs"]
mod mouse;
#[path = "recording_review.rs"]
mod review;
#[path = "recording_studio.rs"]
mod studio;
#[path = "recording_trim.rs"]
mod trim;
#[path = "video.rs"]
mod video;
#[path = "recording_zoom.rs"]
mod zoom;

const IDLE: u8 = 0;
const RECORDING: u8 = 1;
const SAVE: u8 = 2;
const COPY: u8 = 3;
const CANCEL: u8 = 4;
const REVIEW: u8 = 5;
static STATE: AtomicU8 = AtomicU8::new(IDLE);
static PAUSED: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    STATE.load(Ordering::Acquire) != IDLE
}

pub fn stop_if_active() -> bool {
    match STATE.compare_exchange(RECORDING, SAVE, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(current) => current != IDLE,
    }
}

#[derive(Clone, Copy)]
struct Preferences {
    cursor: bool,
    camera: bool,
    mouse: mouse::Options,
    fps: u32,
    audio_filter: u32,
}

impl Preferences {
    fn load() -> Self {
        let data = crate::settings::directory()
            .and_then(|dir| crate::settings::read_json(&dir.join("settings.json")))
            .unwrap_or_default();
        let system = data["RecordSystemAudio"].as_bool().unwrap_or(false);
        let mic = data["RecordMicrophone"].as_bool().unwrap_or(false);
        Self {
            mouse: mouse::Options::from_settings(&data),
            camera: data["RecordCamera"].as_bool().unwrap_or(false),
            cursor: data["RecordCursor"].as_bool().unwrap_or(true),
            fps: if data["RecordFrameRate"].as_u64().unwrap_or(30) >= 60 {
                60
            } else {
                30
            },
            audio_filter: 1 + u32::from(system) + 2 * u32::from(mic),
        }
    }
}

pub fn start(rect: Rect, owner: HWND) -> Result<bool, String> {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return Err("录屏区域为空。".into());
    }
    if is_active() {
        return Err("请先结束当前录屏。".into());
    }
    let prefs = Preferences::load();
    let filter = "MP4 视频（无声）\0*.mp4\0MP4 视频（系统声音）\0*.mp4\0MP4 视频（麦克风）\0*.mp4\0MP4 视频（系统声音与麦克风）\0*.mp4\0GIF 动图\0*.gif\0\0";
    let Some((path, choice)) =
        choose_output_type(owner, "TapSnap-录屏", filter, "mp4", prefs.audio_filter)?
    else {
        return Ok(false);
    };
    let gif = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("mp4") => false,
        Some(ext) if ext.eq_ignore_ascii_case("gif") => true,
        _ => return Err("请选择 MP4 或 GIF 文件。".into()),
    };
    let audio = match choice {
        2 if !gif => audio::Mode::System,
        3 if !gif => audio::Mode::Microphone,
        4 if !gif => audio::Mode::Both,
        _ => audio::Mode::Silent,
    };
    STATE
        .compare_exchange(IDLE, RECORDING, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "请先结束当前录屏。")?;
    PAUSED.store(false, Ordering::Release);
    let overlay = owner as usize;
    if let Err(error) = std::thread::Builder::new()
        .name("tapsnap-recorder".into())
        .spawn(move || {
            let result = record(rect, &path, gif, audio, prefs, overlay as HWND);
            STATE.store(IDLE, Ordering::Release);
            if let Err(error) = result {
                let message: Vec<u16> = error.encode_utf16().chain([0]).collect();
                unsafe {
                    MessageBoxW(
                        null_mut(),
                        message.as_ptr(),
                        w!("TapSnap 录屏"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        })
    {
        STATE.store(IDLE, Ordering::Release);
        return Err(error.to_string());
    }
    Ok(true)
}

fn record(
    rect: Rect,
    path: &Path,
    gif: bool,
    audio: audio::Mode,
    prefs: Preferences,
    overlay: HWND,
) -> Result<(), String> {
    let timeout = Instant::now() + Duration::from_secs(2);
    while unsafe { IsWindowVisible(overlay) } != 0 {
        if Instant::now() > timeout {
            return Err("截图窗口仍在屏幕上，无法开始录屏。".into());
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let staging = tempfile::Builder::new()
        .prefix(".tapsnap-recording-")
        .suffix(if gif { ".gif" } else { ".mp4" })
        .tempfile_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(|e| e.to_string())?
        .into_temp_path();
    let controls = Controls::new(rect)?;
    let width = rect.right.abs_diff(rect.left);
    let height = rect.bottom.abs_diff(rect.top);
    let fps = if gif { 15 } else { prefs.fps };
    let mut encoder = match video::Encoder::new(&staging, width, height, gif, audio, fps) {
        Err(error) if audio != audio::Mode::Silent => {
            let message: Vec<u16> =
                format!("{error}\n请检查音频设备和麦克风权限。是否改为无声录制？")
                    .encode_utf16()
                    .chain([0])
                    .collect();
            if unsafe {
                MessageBoxW(
                    controls.0,
                    message.as_ptr(),
                    w!("TapSnap 录屏"),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                )
            } != IDYES
            {
                return Ok(());
            }
            video::Encoder::new(&staging, width, height, false, audio::Mode::Silent, fps)?
        }
        result => result?,
    };
    // Device setup and its permission dialogs are outside the captured timeline.
    encoder.set_paused(true, Duration::ZERO)?;
    let camera = if prefs.camera {
        match camera::Camera::start() {
            Ok(camera) => Some(camera),
            Err(error) => {
                let message: Vec<u16> = format!("无法打开摄像头：{error}\n是否继续只录屏幕？")
                    .encode_utf16()
                    .chain([0])
                    .collect();
                if unsafe {
                    MessageBoxW(
                        controls.0,
                        message.as_ptr(),
                        w!("TapSnap 录屏"),
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                    )
                } != IDYES
                {
                    return Ok(());
                }
                None
            }
        }
    } else {
        None
    };
    let _windows = crate::capture_windows::CaptureWindows::prepare();
    let mut mouse = mouse::Mouse::start(controls.0, prefs.mouse)?;
    let mut graphics = crate::graphics_capture::Capture::monitor(rect, prefs.cursor).ok();
    let mut capture_frame = |mouse: &mut mouse::Mouse| -> Result<_, String> {
        let mut frame = match graphics.as_mut().map(|g| g.frame()) {
            Some(Ok(image)) => image,
            _ => {
                graphics = None;
                snapshot_recording(rect, prefs.cursor)?
            }
        };
        if let Some(camera) = &camera {
            camera.draw(&mut frame);
        }
        mouse.paint(&mut frame);
        Ok(frame)
    };
    let mut last = capture_frame(&mut mouse)?;
    encoder.set_paused(false, Duration::ZERO)?;
    let start = Instant::now();
    let mut last_time = Duration::ZERO;
    let interval = Duration::from_secs_f64(1.0 / fps as f64);
    let mut next = start + interval;
    let mut shown_seconds = u64::MAX;
    let mut paused_at = None::<Instant>;
    let mut paused_total = Duration::ZERO;
    let outcome = loop {
        let at = paused_at
            .unwrap_or_else(Instant::now)
            .duration_since(start)
            .saturating_sub(paused_total)
            .as_secs_f64();
        controls.dispatch(&mut mouse, rect, at);
        let state = STATE.load(Ordering::Acquire);
        if state == CANCEL {
            return Ok(());
        }
        if state != RECORDING {
            break state;
        }
        let now = Instant::now();
        let requested = PAUSED.load(Ordering::Acquire);
        if requested && paused_at.is_none() {
            let at = (now - start).saturating_sub(paused_total);
            encoder.push(
                &last,
                last_time,
                at.saturating_sub(last_time).max(Duration::from_millis(1)),
            )?;
            last_time = at;
            encoder.set_paused(true, at)?;
            paused_at = Some(now);
            unsafe {
                SetWindowTextW(controls.0, w!("TapSnap 录屏 · 已暂停"));
            }
        } else if !requested {
            if let Some(since) = paused_at.take() {
                paused_total += now - since;
                encoder.set_paused(false, last_time)?;
                last = capture_frame(&mut mouse)?;
                next = now + interval;
                shown_seconds = u64::MAX;
            }
        }
        if paused_at.is_some() {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let elapsed = start.elapsed().saturating_sub(paused_total).as_secs();
        if elapsed != shown_seconds {
            let title: Vec<u16> = format!("TapSnap 录屏   {:02}:{:02}", elapsed / 60, elapsed % 60)
                .encode_utf16()
                .chain([0])
                .collect();
            unsafe {
                SetWindowTextW(controls.0, title.as_ptr());
            }
            shown_seconds = elapsed;
        }
        if Instant::now() < next {
            std::thread::sleep(
                next.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(12)),
            );
            continue;
        }
        let current = capture_frame(&mut mouse)?;
        let stamp = start.elapsed().saturating_sub(paused_total);
        encoder.push(&last, last_time, stamp - last_time)?;
        last_time = stamp;
        last = current;
        next = start + stamp + paused_total + interval;
    };
    let clicks = std::mem::take(&mut mouse.clicks);
    drop(mouse);
    drop(camera);
    encoder.push(
        &last,
        last_time,
        paused_at
            .unwrap_or_else(Instant::now)
            .duration_since(start)
            .saturating_sub(paused_total)
            .saturating_sub(last_time)
            .max(Duration::from_millis(1)),
    )?;
    let audio_warning = encoder.finish()?;
    if let Some(warning) = audio_warning {
        let message: Vec<u16> = warning.encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                controls.0,
                message.as_ptr(),
                w!("TapSnap 录屏"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    if outcome == REVIEW {
        unsafe {
            ShowWindow(controls.0, SW_HIDE);
        }
        return match review::show(&staging, path, gif, &clicks) {
            Ok(()) => Ok(()),
            Err(error) => {
                let original = staging
                    .keep()
                    .map_err(|e| format!("{error}；保留录屏临时文件失败：{e}"))?;
                Err(format!(
                    "{error}\n录制的原文件已保留在 {}。",
                    original.display()
                ))
            }
        };
    }
    staging
        .persist(path)
        .map_err(|e| format!("保存录屏失败：{e}"))?;
    if outcome == COPY {
        copy_file(path, controls.0).map_err(|e| format!("录屏已保存到 {}。{e}", path.display()))?;
    }
    Ok(())
}

struct Controls(HWND);
impl Drop for Controls {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

impl Controls {
    fn new(rect: Rect) -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = w!("TapSnapNativeRecordingControls");
            let registration = WNDCLASSW {
                lpfnWndProc: Some(control_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class,
                hbrBackground: (windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE + 1) as _,
                ..std::mem::zeroed()
            };
            if RegisterClassW(&registration) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let width = 575;
            let height = 85;
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let far_x = vx + GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let far_y = vy + GetSystemMetrics(SM_CYVIRTUALSCREEN);
            let x = rect.left.clamp(vx, (far_x - width).max(vx));
            let y = if rect.bottom.saturating_add(height + 8) <= far_y {
                rect.bottom + 8
            } else {
                (rect.top - height - 8).max(vy)
            };
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class,
                w!("TapSnap 录屏"),
                WS_CAPTION | WS_SYSMENU,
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
            let controls = Self(hwnd);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            for (i, label) in ["停止并保存", "保存并复制", "取消录制", "预览与裁剪", "暂停"]
                .iter()
                .enumerate()
            {
                let label: Vec<u16> = label.encode_utf16().chain([0]).collect();
                let button = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    label.as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    6 + i as i32 * 115,
                    7,
                    109,
                    30,
                    hwnd,
                    (i + 1) as HMENU,
                    instance,
                    null(),
                );
                if button.is_null() {
                    return Err(std::io::Error::last_os_error().to_string());
                }
            }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(controls)
        }
    }

    fn dispatch(&self, mouse: &mut mouse::Mouse, rect: Rect, at: f64) {
        unsafe {
            let mut event = std::mem::zeroed();
            while PeekMessageW(&mut event, null_mut(), 0, 0, PM_REMOVE) != 0 {
                mouse.receive(&event, !PAUSED.load(Ordering::Acquire), rect, at);
                TranslateMessage(&event);
                DispatchMessageW(&event);
            }
        }
    }
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let action = match msg {
        WM_COMMAND => match wparam & 0xffff {
            1 => SAVE,
            2 => COPY,
            3 => CANCEL,
            4 => REVIEW,
            5 => {
                let was_paused = PAUSED.fetch_xor(true, Ordering::AcqRel);
                SetWindowTextW(
                    GetDlgItem(hwnd, 5),
                    if was_paused {
                        w!("暂停")
                    } else {
                        w!("继续")
                    },
                );
                return 0;
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        },
        WM_CLOSE => SAVE,
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    };
    let _ = STATE.compare_exchange(RECORDING, action, Ordering::AcqRel, Ordering::Acquire);
    0
}
