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
    words: Vec<(i32, i32, String)>,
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
                let mut words = Vec::new();
                for word in line.Words().map_err(|e| e.to_string())? {
                    let area = word.BoundingRect().map_err(|e| e.to_string())?;
                    words.push((left as i32 + (area.X + area.Width/2.0) as i32,
                        top as i32 + (area.Y + area.Height/2.0) as i32, word.Text().map_err(|e| e.to_string())?.to_string()));
                    bounds.left = bounds.left.min(left as i32 + area.X.floor() as i32);
                    bounds.top = bounds.top.min(top as i32 + area.Y.floor() as i32);
                    bounds.right = bounds.right.max(left as i32 + (area.X + area.Width).ceil() as i32);
                    bounds.bottom = bounds.bottom.max(top as i32 + (area.Y + area.Height).ceil() as i32);
                }
                if !text.trim().is_empty() && bounds.right > bounds.left && bounds.bottom > bounds.top {
                    lines.push(Line { text, bounds, words });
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

pub fn table_csv(frame: &Frame) -> Result<String, String> {
    let grid = crate::table::Grid::detect(frame).ok_or("没有检测到表格线，试试框选得更紧一些。")?;
    let lines = read_lines(frame)?;
    if lines.is_empty() { return Err("表格中没有识别到文字。".into()); }
    Ok(grid.csv(lines.into_iter().flat_map(|line| line.words)))
}

pub fn barcode_text(frame: &Frame) -> Result<String, String> {
    let codes = rxing::helpers::detect_multiple_in_luma(crate::table::luminance(frame), frame.width, frame.height)
        .map_err(|_| "选区内没有识别到二维码或条形码。")?;
    if codes.is_empty() { return Err("选区内没有识别到二维码或条形码。".into()); }
    Ok(codes.iter().map(|c| c.getText()).collect::<Vec<_>>().join("\r\n"))
}

pub fn formula(frame: &Frame) -> Result<String, String> {
    use std::{io::{Read, Write}, os::windows::process::CommandExt, path::PathBuf, process::{Command, Stdio}, time::{Duration,Instant}};
    let settings = preferences()?;
    let python = match settings["FormulaPython"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(path) => PathBuf::from(path),
        None => crate::settings::directory().map_err(|e| e.to_string())?.join("formula-runtime/Scripts/python.exe"),
    };
    if !python.is_absolute() || !python.is_file() { return Err("请先运行 Recognition 目录中的 Install-Formula.ps1，安装本机公式模型。".into()); }
    let bytes = crate::capture::encode_png(frame)?;
    let mut child = Command::new(python)
        .args(["-c", include_str!("../../TapSnap.Windows/Recognition/formula_recognize.py")])
        .env("PYTHONUTF8","1").creation_flags(0x08000000)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("无法启动本机公式模型：{e}"))?;
    let mut input = child.stdin.take().ok_or("无法连接公式模型。")?;
    let output = child.stdout.take().ok_or("无法读取公式结果。")?;
    let start = Instant::now();
    std::thread::scope(|scope| {
        let write = scope.spawn(move || input.write_all(&bytes));
        let read = scope.spawn(move || {
            let mut json = String::new();
            output.take(1024*1024).read_to_string(&mut json).map(|_| json)
        });
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < Duration::from_secs(120) => std::thread::sleep(Duration::from_millis(40)),
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(other.err().map_or_else(|| "公式识别超时。".into(), |e| e.to_string()));
                }
            }
        };
        if !status.success() { return Err("本机公式模型未返回结果，请检查模型安装。".into()); }
        write.join().map_err(|_| "输入公式图片失败。")?.map_err(|e| e.to_string())?;
        let json = read.join().map_err(|_| "读取公式结果失败。")?.map_err(|e| e.to_string())?;
        let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        value["latex"].as_str().filter(|s| !s.is_empty()).map(str::to_owned).ok_or_else(|| "公式模型未返回 LaTeX。".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
    #[test]
    fn reads_qr_on_a_nonsquare_screenshot() {
        let qr = MultiFormatWriter.encode("TapSnap-123", &BarcodeFormat::QR_CODE, 120, 120).unwrap();
        let mut frame = Frame{x:0,y:0,width:180,height:140,bgra:Vec::new()};
        for y in 0..140 { for x in 0..180 {
            let black = (20..140).contains(&x) && (10..130).contains(&y) && qr.get(x-20,y-10);
            let v = if black {0} else {255};
            frame.bgra.extend([v,v,v,255]);
        }}
        assert_eq!(barcode_text(&frame).unwrap(), "TapSnap-123");
    }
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
