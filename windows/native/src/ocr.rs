use std::cmp::min;

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::Foundation::HWND;

use crate::pixels::{Frame, Rect};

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
    word_bounds: Vec<Rect>,
}

fn recognize(frame: &Frame, language: &str) -> Result<Vec<Line>, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .map_err(|e| format!("初始化 Windows 文字识别失败：{e}"))?;
    let _apartment = Apartment;
    let engine = if language.is_empty() {
        OcrEngine::TryCreateFromUserProfileLanguages()
    } else {
        windows::Globalization::Language::CreateLanguage(&language.into())
            .and_then(|lang| OcrEngine::TryCreateFromLanguage(&lang))
    }
    .map_err(|e| {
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
            let tile = frame
                .crop(Rect {
                    left: coordinate(frame.x, left)?,
                    top: coordinate(frame.y, top)?,
                    right: coordinate(frame.x, min(frame.width, left.saturating_add(limit)))?,
                    bottom: coordinate(frame.y, min(frame.height, top.saturating_add(limit)))?,
                })
                .ok_or("无法读取选区像素。")?;
            let buffer =
                CryptographicBuffer::CreateFromByteArray(&tile.bgra).map_err(|e| e.to_string())?;
            let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
                &buffer,
                BitmapPixelFormat::Bgra8,
                tile.width as i32,
                tile.height as i32,
                BitmapAlphaMode::Ignore,
            )
            .map_err(|e| e.to_string())?;
            let result = engine
                .RecognizeAsync(&bitmap)
                .and_then(|operation| operation.get())
                .map_err(|e| e.to_string())?;
            for line in result.Lines().map_err(|e| e.to_string())? {
                let text = line.Text().map_err(|e| e.to_string())?.to_string();
                let mut bounds = Rect {
                    left: i32::MAX,
                    top: i32::MAX,
                    right: 0,
                    bottom: 0,
                };
                let mut words = Vec::new();
                let mut word_bounds = Vec::new();
                for word in line.Words().map_err(|e| e.to_string())? {
                    let area = word.BoundingRect().map_err(|e| e.to_string())?;
                    words.push((
                        left as i32 + (area.X + area.Width / 2.0) as i32,
                        top as i32 + (area.Y + area.Height / 2.0) as i32,
                        word.Text().map_err(|e| e.to_string())?.to_string(),
                    ));
                    let rect = Rect {
                        left: left as i32 + area.X.floor() as i32,
                        top: top as i32 + area.Y.floor() as i32,
                        right: left as i32 + (area.X + area.Width).ceil() as i32,
                        bottom: top as i32 + (area.Y + area.Height).ceil() as i32,
                    };
                    bounds.left = bounds.left.min(rect.left);
                    bounds.top = bounds.top.min(rect.top);
                    bounds.right = bounds.right.max(rect.right);
                    bounds.bottom = bounds.bottom.max(rect.bottom);
                    word_bounds.push(rect);
                }
                if !text.trim().is_empty()
                    && bounds.right > bounds.left
                    && bounds.bottom > bounds.top
                {
                    lines.push(Line {
                        text,
                        bounds,
                        words,
                        word_bounds,
                    });
                }
            }
        }
    }
    Ok(lines)
}

fn read_lines(frame: &Frame) -> Result<Vec<Line>, String> {
    let settings = preferences()?;
    let mode = settings["OcrEngine"].as_u64().unwrap_or(0);
    let language = settings["OcrLanguages"].as_str().unwrap_or("").trim();
    if mode <= 1 {
        match crate::rapid::recognize(frame, &settings) {
            Ok(Some(lines)) => {
                return Ok(lines
                    .into_iter()
                    .map(|line| {
                        let words = line
                            .words
                            .iter()
                            .map(|(w, r)| {
                                (
                                    r.left + (r.right - r.left) / 2,
                                    r.top + (r.bottom - r.top) / 2,
                                    w.clone(),
                                )
                            })
                            .collect();
                        let word_bounds = line.words.into_iter().map(|(_, r)| r).collect();
                        Line {
                            text: line.text,
                            bounds: line.bounds,
                            words,
                            word_bounds,
                        }
                    })
                    .collect())
            }
            Ok(None) if mode == 1 => {
                return Err("尚未安装高精度 OCR 组件。请右键系统托盘 →「识别与隐私设置」→ 点击「一键安装高精度 OCR 组件」。".into())
            }
            Err(e) if mode == 1 => return Err(e),
            _ => {}
        }
    }
    if mode != 3 {
        // WinRT async operations can block safely in this worker's MTA.
        let system = std::thread::scope(|scope| scope.spawn(|| recognize(frame, language)).join())
            .map_err(|_| "Windows OCR 线程已退出。")?;
        match system {
            Ok(lines) => return Ok(lines),
            Err(err) => {
                return tesseract::recognize(frame, language).map_err(|e| format!("{err}\n{e}"))
            }
        }
    }
    tesseract::recognize(frame, language)
}

#[path = "tesseract.rs"]
mod tesseract;

#[derive(Clone, Debug)]
pub struct TextBox {
    pub text: String,
    pub bounds: Rect,
}

pub fn read_text_boxes(frame: &Frame) -> Result<Vec<TextBox>, String> {
    let lines = read_lines(frame)?;
    let mut out = Vec::new();
    for line in lines {
        if !line.word_bounds.is_empty() && line.word_bounds.len() == line.words.len() {
            for ((_, _, word), bounds) in line.words.into_iter().zip(line.word_bounds.into_iter()) {
                let trimmed = word.trim();
                if !trimmed.is_empty() && bounds.right > bounds.left && bounds.bottom > bounds.top {
                    out.push(TextBox {
                        text: trimmed.to_owned(),
                        bounds,
                    });
                }
            }
        } else if !line.text.trim().is_empty()
            && line.bounds.right > line.bounds.left
            && line.bounds.bottom > line.bounds.top
        {
            out.push(TextBox {
                text: line.text.trim().to_owned(),
                bounds: line.bounds,
            });
        }
    }
    Ok(out)
}

pub fn read_line_boxes(frame: &Frame) -> Result<Vec<TextBox>, String> {
    let lines = read_lines(frame)?;
    Ok(lines
        .into_iter()
        .filter(|l| {
            !l.text.trim().is_empty() && l.bounds.right > l.bounds.left && l.bounds.bottom > l.bounds.top
        })
        .map(|l| TextBox {
            text: l.text.trim().to_owned(),
            bounds: l.bounds,
        })
        .collect())
}

pub fn read_text(frame: &Frame) -> Result<String, String> {
    let text = read_lines(frame)?
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\r\n");
    if text.is_empty() {
        return Err("选区内没有识别到文字。".into());
    }
    Ok(text)
}

pub fn table_csv(frame: &Frame) -> Result<String, String> {
    let grid = crate::table::Grid::detect(frame).ok_or("没有检测到表格线，试试框选得更紧一些。")?;
    let lines = read_lines(frame)?;
    if lines.is_empty() {
        return Err("表格中没有识别到文字。".into());
    }
    Ok(grid.csv(lines.into_iter().flat_map(|line| line.words)))
}

pub fn barcode_text(frame: &Frame) -> Result<String, String> {
    let codes = rxing::helpers::detect_multiple_in_luma(
        crate::table::luminance(frame),
        frame.width,
        frame.height,
    )
    .map_err(|_| "选区内没有识别到二维码或条形码。")?;
    if codes.is_empty() {
        return Err("选区内没有识别到二维码或条形码。".into());
    }
    Ok(codes
        .iter()
        .map(|c| c.getText())
        .collect::<Vec<_>>()
        .join("\r\n"))
}

pub fn formula(frame: &Frame) -> Result<String, String> {
    use std::{path::PathBuf, process::Command, time::Duration};
    let settings = preferences()?;
    let python = match settings["FormulaPython"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        Some(path) => PathBuf::from(path),
        None => crate::settings::directory()
            .map_err(|e| e.to_string())?
            .join("formula-runtime/Scripts/python.exe"),
    };
    if !python.is_absolute() || !python.is_file() {
        return Err("请先运行 Recognition 目录中的 Install-Formula.ps1，安装本机公式模型。".into());
    }
    let bytes = crate::capture::encode_png(frame)?;
    let mut command = Command::new(python);
    command
        .args([
            "-c",
            include_str!("../../shared/Recognition/formula_recognize.py"),
        ])
        .env("PYTHONUTF8", "1");
    let bytes =
        crate::recognition_process::run(&mut command, bytes, "公式模型", Duration::from_secs(120))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "公式模型未返回有效数据。")?;
    value["latex"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "公式模型未返回 LaTeX。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
    #[test]
    fn reads_qr_on_a_nonsquare_screenshot() {
        let qr = MultiFormatWriter
            .encode("TapSnap-123", &BarcodeFormat::QR_CODE, 120, 120)
            .unwrap();
        let mut frame = Frame {
            x: 0,
            y: 0,
            width: 180,
            height: 140,
            bgra: Vec::new(),
        };
        for y in 0..140 {
            for x in 0..180 {
                let black =
                    (20..140).contains(&x) && (10..130).contains(&y) && qr.get(x - 20, y - 10);
                let v = if black { 0 } else { 255 };
                frame.bgra.extend([v, v, v, 255]);
            }
        }
        assert_eq!(barcode_text(&frame).unwrap(), "TapSnap-123");
    }
}

pub(crate) fn preferences() -> Result<serde_json::Value, String> {
    let settings = crate::settings::directory()
        .and_then(|dir| crate::settings::read_json(&dir.join("recognition.json")));
    match settings {
        Ok(settings)
            if settings.is_object()
                && (settings["Modes"].is_null() || settings["Modes"].is_object())
                && (settings["CustomRules"].is_null()
                    || settings["CustomRules"]
                        .as_array()
                        .is_some_and(|items| items.iter().all(|item| item.is_object()))) =>
        {
            Ok(settings)
        }
        Ok(_) => Err("识别设置文件格式错误。".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(e) => Err(format!("无法读取识别设置：{e}")),
    }
}

pub(crate) fn privacy_document(
    frame: &Frame,
) -> Result<Vec<crate::privacy::document::Source>, String> {
    Ok(read_lines(frame)?
        .into_iter()
        .map(|l| crate::privacy::document::Source {
            text: l.text,
            bounds: l.bounds,
            words: l.words,
            word_bounds: l.word_bounds,
        })
        .collect())
}

pub(crate) fn privacy_candidates(
    frame: &Frame,
    settings: &serde_json::Value,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<crate::privacy::Candidate>, String> {
    let mut candidates = Vec::new();
    if crate::privacy::needs_text(settings) {
        let lines = read_lines(frame)?;
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("已取消隐私扫描。".into());
        }
        let text: Vec<_> = lines
            .iter()
            .map(|l| crate::privacy::TextLine {
                text: &l.text,
                bounds: l.bounds,
                words: &l.words,
                word_bounds: &l.word_bounds,
            })
            .collect();
        candidates = crate::privacy::scan_text(&text, settings)?;
    }
    candidates.extend(crate::privacy::visual::collect(frame, settings, cancel)?);
    Ok(crate::privacy::prepare(
        candidates,
        frame.width,
        frame.height,
    ))
}

pub fn redact(frame: Frame, owner: HWND) -> Result<Option<Frame>, String> {
    crate::review::review(frame, preferences()?, owner, true)
}

pub fn review_before_output(frame: Frame, owner: HWND) -> Result<Option<Frame>, String> {
    let settings = preferences()?;
    if settings["ScanAutomatically"] == true {
        crate::review::review(frame, settings, owner, false)
    } else {
        Ok(Some(frame))
    }
}
