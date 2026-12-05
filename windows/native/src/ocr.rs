use std::cmp::min;

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::Foundation::HWND;

use crate::{capture::copy_unicode, pixels::{Frame, Rect}};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

struct Line {
    text: String,
    bounds: Rect,
}

fn recognize(frame: &Frame) -> Result<Vec<Line>, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| format!("初始化 Windows 文字识别失败：{e}"))?;
    let _apartment = Apartment;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
        format!("Windows 无法启动系统 OCR。请检查已安装的 Windows 识别语言及系统支持情况。\n{e}")
    })?;
    let limit = OcrEngine::MaxImageDimension().map_err(|e| e.to_string())?;
    if limit == 0 || frame.width == 0 || frame.height == 0 {
        return Err("系统 OCR 无法处理当前选区。".into());
    }
    let mut lines = Vec::new();
    for top in (0..frame.height).step_by(limit as usize) {
        for left in (0..frame.width).step_by(limit as usize) {
            let coordinate = |origin: i32, offset: u32| {
                i32::try_from(i64::from(origin) + i64::from(offset)).map_err(|_| "选区坐标越界。")
            };
            let tile = frame.crop(Rect {
                left: coordinate(frame.x, left)?,
                top: coordinate(frame.y, top)?,
                right: coordinate(frame.x, min(frame.width, left.saturating_add(limit)))?,
                bottom: coordinate(frame.y, min(frame.height, top.saturating_add(limit)))?,
            }).ok_or("无法读取选区像素。")?;
            let buffer = CryptographicBuffer::CreateFromByteArray(&tile.bgra).map_err(|e| e.to_string())?;
            let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8,
                tile.width as i32, tile.height as i32, BitmapAlphaMode::Ignore).map_err(|e| e.to_string())?;
            let result = engine.RecognizeAsync(&bitmap).and_then(|operation| operation.get()).map_err(|e| e.to_string())?;
            for line in result.Lines().map_err(|e| e.to_string())? {
                let text = line.Text().map_err(|e| e.to_string())?.to_string();
                let mut bounds = Rect { left: i32::MAX, top: i32::MAX, right: 0, bottom: 0 };
                for word in line.Words().map_err(|e| e.to_string())? {
                    let area = word.BoundingRect().map_err(|e| e.to_string())?;
                    bounds.left = bounds.left.min(left as i32 + area.X.floor() as i32);
                    bounds.top = bounds.top.min(top as i32 + area.Y.floor() as i32);
                    bounds.right = bounds.right.max(left as i32 + (area.X + area.Width).ceil() as i32);
                    bounds.bottom = bounds.bottom.max(top as i32 + (area.Y + area.Height).ceil() as i32);
                }
                if !text.trim().is_empty() && bounds.right > bounds.left && bounds.bottom > bounds.top {
                    lines.push(Line { text, bounds });
                }
            }
        }
    }
    Ok(lines)
}

fn read_lines(frame: &Frame) -> Result<Vec<Line>, String> {
    // Blocking a WinRT async operation is supported in a multithreaded apartment.
    std::thread::scope(|scope| scope.spawn(|| recognize(frame)).join())
        .map_err(|_| "文字识别线程已退出。")?
}

pub fn read_text(frame: &Frame) -> Result<String, String> {
    let text = read_lines(frame)?.into_iter().map(|line| line.text).collect::<Vec<_>>().join("\r\n");
    if text.is_empty() { return Err("选区内没有识别到文字。".into()); }
    Ok(text)
}

pub fn copy_text(frame: &Frame, owner: HWND) -> Result<(), String> {
    copy_unicode(&read_text(frame)?, owner)
}

fn preferences() -> Result<serde_json::Value, String> {
    let settings = crate::settings::directory().and_then(|dir| crate::settings::read_json(&dir.join("recognition.json")));
    match settings {
        Ok(settings) => Ok(settings),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Value::Null),
        Err(e) => Err(format!("无法读取识别设置：{e}")),
    }
}

fn mask_lines(frame: &mut Frame, lines: Vec<Line>, settings: &serde_json::Value) -> bool {
    let mut matched = false;
    for line in lines.into_iter().filter(|line| crate::privacy::should_mask(&line.text, settings)) {
        matched = true;
        // Cover the entire OCR line so punctuation and partially segmented words are included.
        let left = (line.bounds.left - 2).clamp(0, frame.width as i32) as usize;
        let right = (line.bounds.right + 2).clamp(0, frame.width as i32) as usize;
        let top = (line.bounds.top - 2).clamp(0, frame.height as i32) as usize;
        let bottom = (line.bounds.bottom + 2).clamp(0, frame.height as i32) as usize;
        for y in top..bottom {
            let row = y * frame.width as usize;
            for pixel in frame.bgra[(row + left) * 4..(row + right) * 4].chunks_exact_mut(4) {
                pixel.copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    matched
}

pub fn redact(frame: &Frame) -> Result<Frame, String> {
    let mut output = frame.clone();
    let lines = read_lines(frame)?;
    if !mask_lines(&mut output, lines, &preferences()?) {
        return Err("当前启用的规则未识别到手机号或邮箱，可以使用手动遮盖。".into());
    }
    Ok(output)
}

pub fn review_before_output(mut frame: Frame, owner: HWND) -> Result<Option<Frame>, String> {
    let settings = preferences()?;
    if settings["ScanAutomatically"] != true { return Ok(Some(frame)); }
    let lines = read_lines(&frame)?;
    mask_lines(&mut frame, lines, &settings);
    Ok(crate::review::confirm(&frame, owner)?.then_some(frame))
}
