use paddle_ocr_rs::ocr_lite::OcrLite;
use std::{
    env,
    error::Error,
    io::{self, Read},
    path::PathBuf,
};

fn run() -> Result<(), Box<dyn Error>> {
    let models = PathBuf::from(env::args_os().nth(1).ok_or("missing model directory")?);
    let path = |name: &str| -> Result<String, Box<dyn Error>> {
        Ok(models
            .join(name)
            .into_os_string()
            .into_string()
            .map_err(|_| "invalid model path")?)
    };
    let mut bytes = Vec::new();
    io::stdin()
        .take(256 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 256 * 1024 * 1024 {
        return Err("OCR image exceeds 256 MiB".into());
    }
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)?.into_rgb8();
    let mut engine = OcrLite::new();
    // The RapidOCR recognition model embeds its vocabulary, including its CTC indices.
    engine.init_models(
        &path("ch_PP-OCRv5_mobile_det.onnx")?,
        &path("ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx")?,
        &path("ch_PP-OCRv5_rec_mobile.onnx")?,
        2,
    )?;
    let mut lines = Vec::new();
    let single = image.width().max(image.height()) <= 2000;
    for y in tiles(image.height(), single) {
        for x in tiles(image.width(), single) {
            let tile =
                image::imageops::crop_imm(&image, x.offset, y.offset, x.size, y.size).to_image();
            let result = engine.detect(&tile, 24, 1536, 0.45, 0.25, 1.6, false, false)?;
            for block in result.text_blocks {
                if block.text.trim().is_empty() || block.box_points.is_empty() {
                    continue;
                }
                let left = block
                    .box_points
                    .iter()
                    .map(|p| p.x)
                    .min()
                    .unwrap()
                    .min(tile.width());
                let top = block
                    .box_points
                    .iter()
                    .map(|p| p.y)
                    .min()
                    .unwrap()
                    .min(tile.height());
                let right = block
                    .box_points
                    .iter()
                    .map(|p| p.x)
                    .max()
                    .unwrap()
                    .saturating_add(1)
                    .min(tile.width());
                let bottom = block
                    .box_points
                    .iter()
                    .map(|p| p.y)
                    .max()
                    .unwrap()
                    .saturating_add(1)
                    .min(tile.height());
                if right > left && bottom > top {
                    let cx = left + (right - left) / 2;
                    let cy = top + (bottom - top) / 2;
                    if cx >= x.start && cx < x.end && cy >= y.start && cy < y.end {
                        lines.push((
                            block.text,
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
    lines.sort_by_key(|line| (line.2, line.1));
    serde_json::to_writer(io::stdout().lock(), &lines)?;
    Ok(())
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
