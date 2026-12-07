mod layout;
mod preprocess;

use layout::{order_and_dedup_lines, OcrLine};
use paddle_ocr_rs::ocr_lite::OcrLite;
use preprocess::{load_screenshot_rgb, map_back, prepare_tile};
use std::{
    env,
    error::Error,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;
const IDLE_TIMEOUT_SECS: u64 = 180;

fn resolve_model_paths(models: &Path, prefer_server: bool) -> Result<(String, String, String), Box<dyn Error>> {
    let to_str = |p: PathBuf| -> Result<String, Box<dyn Error>> {
        p.into_os_string()
            .into_string()
            .map_err(|_| "invalid model path".into())
    };

    let cls = models.join("ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx");

    let server_det = models.join("ch_PP-OCRv5_server_det.onnx");
    let server_rec = if models.join("ch_PP-OCRv5_rec_server_infer.onnx").is_file() {
        models.join("ch_PP-OCRv5_rec_server_infer.onnx")
    } else {
        models.join("ch_PP-OCRv5_rec_server.onnx")
    };

    let (det, rec) = if prefer_server && server_det.is_file() && server_rec.is_file() {
        (server_det, server_rec)
    } else {
        (
            models.join("ch_PP-OCRv5_mobile_det.onnx"),
            models.join("ch_PP-OCRv5_rec_mobile.onnx"),
        )
    };

    Ok((to_str(det)?, to_str(cls)?, to_str(rec)?))
}

fn init_engine(models: &Path, prefer_server: bool) -> Result<OcrLite, Box<dyn Error>> {
    let (det, cls, rec) = resolve_model_paths(models, prefer_server)?;
    let threads = thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 4))
        .unwrap_or(2);
    let mut engine = OcrLite::new();
    // The RapidOCR recognition model embeds its vocabulary, including its CTC indices.
    engine.init_models(&det, &cls, &rec, threads)?;
    Ok(engine)
}

fn recognize_png(engine: &mut OcrLite, bytes: &[u8]) -> Result<Vec<OcrLine>, Box<dyn Error>> {
    let image = load_screenshot_rgb(bytes)?;
    let mut lines = Vec::new();
    let single = image.width().max(image.height()) <= 2000;

    for y in tiles(image.height(), single) {
        for x in tiles(image.width(), single) {
            let raw_tile =
                image::imageops::crop_imm(&image, x.offset, y.offset, x.size, y.size).to_image();
            let prepared = prepare_tile(&raw_tile);
            let max_side = prepared
                .image
                .width()
                .max(prepared.image.height())
                .clamp(960, 2048);
            let (box_score_thresh, box_thresh, unclip_ratio) = if prepared.dark_theme {
                (0.40_f32, 0.20_f32, 1.65_f32)
            } else {
                (0.42_f32, 0.23_f32, 1.6_f32)
            };
            let result = engine.detect(
                &prepared.image,
                0,
                max_side,
                box_score_thresh,
                box_thresh,
                unclip_ratio,
                false,
                false,
            )?;
            for block in result.text_blocks {
                let text = block.text.trim();
                if text.is_empty() || block.box_points.is_empty() {
                    continue;
                }
                let raw_left = block.box_points.iter().map(|p| p.x).min().unwrap();
                let raw_top = block.box_points.iter().map(|p| p.y).min().unwrap();
                let raw_right = block
                    .box_points
                    .iter()
                    .map(|p| p.x)
                    .max()
                    .unwrap()
                    .saturating_add(1);
                let raw_bottom = block
                    .box_points
                    .iter()
                    .map(|p| p.y)
                    .max()
                    .unwrap()
                    .saturating_add(1);

                let left = map_back(raw_left, prepared.pad, prepared.scale, raw_tile.width(), false);
                let top = map_back(raw_top, prepared.pad, prepared.scale, raw_tile.height(), false);
                let right = map_back(raw_right, prepared.pad, prepared.scale, raw_tile.width(), true);
                let bottom =
                    map_back(raw_bottom, prepared.pad, prepared.scale, raw_tile.height(), true);

                if right > left && bottom > top {
                    let cx = left + (right - left) / 2;
                    let cy = top + (bottom - top) / 2;
                    if cx >= x.start && cx < x.end && cy >= y.start && cy < y.end {
                        lines.push(OcrLine::new(
                            text.to_owned(),
                            x.offset + left,
                            y.offset + top,
                            x.offset + right,
                            y.offset + bottom,
                        ));
                    }
                }
            }
        }
    }

    Ok(order_and_dedup_lines(lines))
}

fn serve(models: &Path, prefer_server: bool) -> Result<(), Box<dyn Error>> {
    let mut engine = init_engine(models, prefer_server)?;
    let (tx, rx) = mpsc::channel::<Result<Option<Vec<u8>>, String>>();

    // Dedicated stdin reader thread so the main worker thread can enforce an idle timeout
    // and automatically exit to release ONNX Runtime memory when unused.
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut header = [0u8; 4];
        loop {
            match stdin.read_exact(&mut header) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    let _ = tx.send(Ok(None));
                    return;
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    return;
                }
            }
            let len = u32::from_be_bytes(header) as usize;
            if len == 0 {
                let _ = tx.send(Ok(None));
                return;
            }
            if len > MAX_IMAGE_BYTES {
                let _ = tx.send(Err("OCR image exceeds 256 MiB".into()));
                return;
            }
            let mut payload = vec![0u8; len];
            if let Err(e) = stdin.read_exact(&mut payload) {
                let _ = tx.send(Err(e.to_string()));
                return;
            }
            if tx.send(Ok(Some(payload))).is_err() {
                return;
            }
        }
    });

    let mut stdout = io::stdout().lock();
    // Signal readiness after models are loaded.
    writeln!(stdout, "{{\"ready\":true}}")?;
    stdout.flush()?;

    loop {
        match rx.recv_timeout(Duration::from_secs(IDLE_TIMEOUT_SECS)) {
            Ok(Ok(Some(bytes))) => {
                let response = match recognize_png(&mut engine, &bytes) {
                    Ok(lines) => {
                        let json_lines: Vec<serde_json::Value> = lines
                            .into_iter()
                            .map(|l| {
                                serde_json::json!({
                                    "text": l.text,
                                    "box": [l.left, l.top, l.right, l.bottom],
                                    "words": l.words,
                                })
                            })
                            .collect();
                        serde_json::json!({ "ok": true, "lines": json_lines })
                    }
                    Err(err) => serde_json::json!({ "ok": false, "error": err.to_string() }),
                };
                serde_json::to_writer(&mut stdout, &response)?;
                writeln!(stdout)?;
                stdout.flush()?;
            }
            Ok(Ok(None)) | Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
            Ok(Err(err)) => {
                return Err(err.into());
            }
        }
    }
    Ok(())
}

fn run_oneshot(models: &Path, prefer_server: bool) -> Result<(), Box<dyn Error>> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("OCR image exceeds 256 MiB".into());
    }
    let mut engine = init_engine(models, prefer_server)?;
    let lines = recognize_png(&mut engine, &bytes)?;
    let legacy: Vec<(String, u32, u32, u32, u32)> = lines
        .into_iter()
        .map(|l| (l.text, l.left, l.top, l.right, l.bottom))
        .collect();
    serde_json::to_writer(io::stdout().lock(), &legacy)?;
    Ok(())
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut serve_mode = false;
    let mut prefer_server = false;
    let mut models: Option<PathBuf> = None;
    for arg in env::args_os().skip(1) {
        if let Some(s) = arg.to_str() {
            if s == "--serve" {
                serve_mode = true;
                continue;
            }
            if s == "--tier=server" {
                prefer_server = true;
                continue;
            }
            if s == "--tier=mobile" {
                prefer_server = false;
                continue;
            }
        }
        models = Some(PathBuf::from(arg));
    }
    let models = models.ok_or("missing model directory")?;
    if serve_mode {
        serve(&models, prefer_server)
    } else {
        run_oneshot(&models, prefer_server)
    }
}

#[derive(Clone, Copy)]
struct Tile {
    offset: u32,
    size: u32,
    start: u32,
    end: u32,
}

// The overlaps and centre acceptance match the existing Windows screenshot OCR.
fn tiles(length: u32, single: bool) -> Vec<Tile> {
    if single {
        return vec![Tile {
            offset: 0,
            size: length,
            start: 0,
            end: length,
        }];
    }
    let mut result = Vec::new();
    for offset in (0..length).step_by(1700 - 88) {
        let size = (length - offset).min(1700);
        if offset != 0 && size <= 44 {
            break;
        }
        let last = offset + size == length;
        result.push(Tile {
            offset,
            size,
            start: if offset == 0 { 0 } else { 44 },
            end: if last { size } else { size - 44 },
        });
        if last {
            break;
        }
    }
    result
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
