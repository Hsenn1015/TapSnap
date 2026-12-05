use super::{Candidate, Kind, Mode};
use crate::pixels::{Frame, Rect};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::FaceAnalysis::FaceDetector;
use windows::Security::Cryptography::CryptographicBuffer;

pub(crate) fn collect(
    frame: &Frame,
    settings: &Value,
    cancel: &AtomicBool,
) -> Result<Vec<Candidate>, String> {
    let barcode = Kind::Barcode.mode(settings);
    let face = Kind::Face.mode(settings);
    if face == Mode::Off && barcode == Mode::Off {
        return Ok(Vec::new());
    }
    let mut candidates = Vec::new();
    // Overlap tiles so symbols and faces near a tile boundary can be detected in full.
    let size = 1700u32;
    let step = 1612;
    for y in (0..frame.height).step_by(step) {
        for x in (0..frame.width).step_by(step) {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消隐私扫描。".into());
            }
            let width = (frame.width - x).min(size);
            let height = (frame.height - y).min(size);
            let left = frame.x.checked_add(x as i32).ok_or("图像坐标越界。")?;
            let top = frame.y.checked_add(y as i32).ok_or("图像坐标越界。")?;
            let tile = frame
                .crop(Rect {
                    left,
                    top,
                    right: left.checked_add(width as i32).ok_or("图像坐标越界。")?,
                    bottom: top.checked_add(height as i32).ok_or("图像坐标越界。")?,
                })
                .ok_or("无法读取图像像素。")?;
            let lum = crate::table::luminance(&tile);
            if face != Mode::Off {
                let boxes = crate::capture::imaging_worker(|| {
                    if !FaceDetector::IsSupported()?
                        || !FaceDetector::IsBitmapPixelFormatSupported(BitmapPixelFormat::Gray8)?
                    {
                        return Err(windows::core::Error::new(
                            windows::core::HRESULT(0x80004001u32 as i32),
                            "当前系统未提供本机人脸检测。",
                        ));
                    }
                    let buffer = CryptographicBuffer::CreateFromByteArray(&lum)?;
                    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
                        &buffer,
                        BitmapPixelFormat::Gray8,
                        width as i32,
                        height as i32,
                    )?;
                    let detector = FaceDetector::CreateAsync()?.get()?;
                    let faces = detector.DetectFacesAsync(&bitmap)?.get()?;
                    let mut result = Vec::new();
                    for i in 0..faces.Size()? {
                        result.push(faces.GetAt(i)?.FaceBox()?)
                    }
                    Ok(result)
                })
                .map_err(|e| format!("本机人脸检测未完成：{e}"))?;
                for b in boxes {
                    candidates.push(Candidate {
                        label: Kind::Face.label().into(),
                        selected: face == Mode::Automatic,
                        bounds: Rect {
                            left: (x + b.X) as i32,
                            top: (y + b.Y) as i32,
                            right: (x + b.X + b.Width) as i32,
                            bottom: (y + b.Y + b.Height) as i32,
                        },
                    })
                }
            }
            if barcode != Mode::Off {
                let codes = match rxing::helpers::detect_multiple_in_luma(lum, width, height) {
                    Ok(codes) => codes,
                    Err(rxing::Exceptions::NotFoundException(_)) => Vec::new(),
                    Err(_) => return Err("本机二维码和条形码检测未完成。".into()),
                };
                for code in codes {
                    let p = code.getPoints();
                    if p.is_empty() {
                        return Err("识别到条码，但无法确定遮盖位置。请手动检查。".into());
                    }
                    let (mut l, mut t, mut r, mut b) = (
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    );
                    for point in p {
                        l = l.min(point.x);
                        t = t.min(point.y);
                        r = r.max(point.x);
                        b = b.max(point.y)
                    }
                    let (dx, dy) = if *code.getBarcodeFormat() == rxing::BarcodeFormat::QR_CODE
                        && p.len() >= 3
                    {
                        (8f32.max((r - l) * 0.35), 8f32.max((b - t) * 0.35))
                    } else {
                        (
                            10f32.max((r - l) * 0.08),
                            20f32.max((r - l).max(b - t) * 0.35),
                        )
                    };
                    candidates.push(Candidate {
                        label: Kind::Barcode.label().into(),
                        selected: barcode == Mode::Automatic,
                        bounds: Rect {
                            left: (l - dx).floor() as i32 + x as i32,
                            right: (r + dx).ceil() as i32 + x as i32,
                            top: (t - dy).floor() as i32 + y as i32,
                            bottom: (b + dy).ceil() as i32 + y as i32,
                        },
                    });
                }
            }
            if x + width >= frame.width {
                break;
            }
        }
        if y.saturating_add(size) >= frame.height {
            break;
        }
    }
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
    #[test]
    fn qr_pixels_are_covered_only_after_approval() {
        let qr = MultiFormatWriter
            .encode("TapSnap-106", &BarcodeFormat::QR_CODE, 100, 100)
            .unwrap();
        let mut frame = Frame {
            x: -800,
            y: 96,
            width: 180,
            height: 140,
            bgra: vec![255; 180 * 140 * 4],
        };
        for y in 0..100 {
            for x in 0..100 {
                if qr.get(x, y) {
                    let i = 4 * ((y as usize + 20) * 180 + x as usize + 42);
                    frame.bgra[i..i + 3].fill(0);
                }
            }
        }
        let no = AtomicBool::new(false);
        let cfg = serde_json::json!({"Modes":{"Barcode":"Review","Face":"Off"}});
        let mut found = crate::privacy::prepare(
            collect(&frame, &cfg, &no).unwrap(),
            frame.width,
            frame.height,
        );
        assert_eq!(found.len(), 1);
        assert!(!found[0].selected);
        assert!(found[0].bounds.left < 55 && found[0].bounds.right > 126);
        assert_eq!(crate::ocr::barcode_text(&frame).unwrap(), "TapSnap-106");
        found[0].selected = true;
        crate::privacy::apply(&mut frame, &found);
        assert!(crate::ocr::barcode_text(&frame).is_err());
        assert_eq!(&frame.bgra[..4], &[255; 4]);
    }
}
