use image::{imageops, ImageFormat, Rgb, RgbImage, RgbaImage};
use std::error::Error;

/// Prepared tile ready for PP-OCR detection, together with coordinate mapping back
/// to the source tile pixel coordinates.
pub struct PreparedTile {
    pub image: RgbImage,
    pub pad: u32,
    pub scale: f32,
    pub dark_theme: bool,
}

/// Decodes a PNG screenshot and composites transparent regions over a contrasting
/// solid backdrop so dark text on alpha never turns black-on-black, and light text
/// on transparent overlays stays readable.
pub fn load_screenshot_rgb(png_bytes: &[u8]) -> Result<RgbImage, Box<dyn Error>> {
    let rgba = image::load_from_memory_with_format(png_bytes, ImageFormat::Png)?.into_rgba8();
    Ok(composite_alpha(&rgba))
}

pub fn composite_alpha(rgba: &RgbaImage) -> RgbImage {
    let (w, h) = rgba.dimensions();
    let mut has_alpha = false;
    let mut fg_luma_sum = 0u64;
    let mut fg_count = 0u64;

    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    for y in (0..h).step_by(step_y as usize) {
        for x in (0..w).step_by(step_x as usize) {
            let p = rgba.get_pixel(x, y).0;
            if p[3] < 250 {
                has_alpha = true;
            }
            if p[3] >= 64 {
                let luma = (u64::from(p[0]) * 77 + u64::from(p[1]) * 150 + u64::from(p[2]) * 29) >> 8;
                fg_luma_sum += luma;
                fg_count += 1;
            }
        }
    }
    if !has_alpha {
        // Fast path: check full scan for any transparency only if coarse grid missed it?
        // Still cheap to alpha-blend every pixel over white if any pixel has a < 255.
        has_alpha = rgba.pixels().any(|p| p.0[3] < 255);
    }

    let bg: [u8; 3] = if !has_alpha {
        [255, 255, 255]
    } else if fg_count > 0 && (fg_luma_sum / fg_count) >= 165 {
        // Predominantly bright foreground on transparent background -> dark slate backdrop.
        [28, 30, 36]
    } else {
        [255, 255, 255]
    };

    let mut out = RgbImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = src.0;
        if a == 255 {
            *dst = Rgb([r, g, b]);
        } else if a == 0 {
            *dst = Rgb(bg);
        } else {
            let alpha = u16::from(a);
            let inv = 255 - alpha;
            let blend = |fg: u8, bgc: u8| -> u8 {
                ((u16::from(fg) * alpha + u16::from(bgc) * inv + 127) / 255) as u8
            };
            *dst = Rgb([blend(r, bg[0]), blend(g, bg[1]), blend(b, bg[2])]);
        }
    }
    out
}

/// Detects whether a screenshot tile uses a dark UI background (e.g. dark-mode IDE,
/// terminal, or web app) so detection thresholds can preserve low-contrast gray text.
pub fn is_dark_theme(img: &RgbImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let step_x = (w / 32).max(1);
    let step_y = (h / 32).max(1);
    let mut dark = 0u32;
    let mut total = 0u32;
    for y in (0..h).step_by(step_y as usize) {
        for x in (0..w).step_by(step_x as usize) {
            let [r, g, b] = img.get_pixel(x, y).0;
            let luma = (u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8;
            if luma < 92 {
                dark += 1;
            }
            total += 1;
        }
    }
    total > 0 && dark * 100 >= total * 58
}

/// Computes the median RGB along the 1px perimeter of the tile so padding blends
/// naturally with the screenshot background instead of creating artificial hard borders.
pub fn border_median_color(img: &RgbImage) -> Rgb<u8> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Rgb([255, 255, 255]);
    }
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    let mut push = |p: Rgb<u8>| {
        rs.push(p.0[0]);
        gs.push(p.0[1]);
        bs.push(p.0[2]);
    };
    for x in (0..w).step_by(step_x as usize) {
        push(*img.get_pixel(x, 0));
        if h > 1 {
            push(*img.get_pixel(x, h - 1));
        }
    }
    for y in (1..h.saturating_sub(1)).step_by(step_y as usize) {
        push(*img.get_pixel(0, y));
        if w > 1 {
            push(*img.get_pixel(w - 1, y));
        }
    }
    if rs.is_empty() {
        return *img.get_pixel(0, 0);
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = rs.len() / 2;
    Rgb([rs[mid], gs[mid], bs[mid]])
}

/// Prepares a cropped screenshot tile for high-accuracy desktop text recognition:
/// - 2× Catmull-Rom upscaling for small / low-DPI crops (makes 10–13px UI & code text crisp)
/// - Adaptive edge-median border padding (prevents edge characters from being clipped)
pub fn prepare_tile(tile: &RgbImage) -> PreparedTile {
    let (w, h) = tile.dimensions();
    let dark_theme = is_dark_theme(tile);
    let should_upscale = w > 0
        && h > 0
        && (w.min(h) < 520 || w.max(h) < 920)
        && w.saturating_mul(2) <= 2200
        && h.saturating_mul(2) <= 2200;

    let (working, scale) = if should_upscale {
        (
            imageops::resize(tile, w * 2, h * 2, imageops::FilterType::CatmullRom),
            2.0_f32,
        )
    } else {
        (tile.clone(), 1.0_f32)
    };

    let pad = if should_upscale { 32 } else { 24 };
    let bg = border_median_color(&working);
    let (ww, wh) = working.dimensions();
    let mut padded = RgbImage::from_pixel(ww + pad * 2, wh + pad * 2, bg);
    imageops::replace(&mut padded, &working, i64::from(pad), i64::from(pad));

    PreparedTile {
        image: padded,
        pad,
        scale,
        dark_theme,
    }
}

/// Maps a point detected inside `PreparedTile` back into original source-tile coordinates.
pub fn map_back(coord: u32, pad: u32, scale: f32, limit: u32, ceil: bool) -> u32 {
    let unpadded = coord.saturating_sub(pad) as f32 / scale;
    let mapped = if ceil {
        unpadded.ceil()
    } else {
        unpadded.floor()
    };
    (mapped.max(0.0) as u32).min(limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn dark_text_on_transparent_composites_over_white() {
        let mut rgba = RgbaImage::from_pixel(20, 20, Rgba([0, 0, 0, 0]));
        for x in 4..16 {
            rgba.put_pixel(x, 10, Rgba([20, 20, 20, 255]));
        }
        let rgb = composite_alpha(&rgba);
        assert_eq!(*rgb.get_pixel(0, 0), Rgb([255, 255, 255]));
        assert_eq!(*rgb.get_pixel(8, 10), Rgb([20, 20, 20]));
    }

    #[test]
    fn light_text_on_transparent_composites_over_dark() {
        let mut rgba = RgbaImage::from_pixel(20, 20, Rgba([0, 0, 0, 0]));
        for x in 4..16 {
            rgba.put_pixel(x, 10, Rgba([245, 245, 245, 255]));
        }
        let rgb = composite_alpha(&rgba);
        assert_eq!(*rgb.get_pixel(0, 0), Rgb([28, 30, 36]));
        assert_eq!(*rgb.get_pixel(8, 10), Rgb([245, 245, 245]));
    }

    #[test]
    fn prepares_small_dark_tile_with_upscale_and_edge_padding() {
        let tile = RgbImage::from_pixel(200, 60, Rgb([30, 34, 42]));
        let prepared = prepare_tile(&tile);
        assert!(prepared.dark_theme);
        assert_eq!(prepared.scale, 2.0);
        assert_eq!(prepared.pad, 32);
        assert_eq!(prepared.image.dimensions(), (464, 184));
        assert_eq!(*prepared.image.get_pixel(0, 0), Rgb([30, 34, 42]));
        assert_eq!(map_back(32 + 20, 32, 2.0, 200, false), 10);
        assert_eq!(map_back(32 + 21, 32, 2.0, 200, true), 11);
    }

    #[test]
    fn skips_upscale_for_large_tiles() {
        let tile = RgbImage::from_pixel(1400, 1200, Rgb([250, 250, 250]));
        let prepared = prepare_tile(&tile);
        assert!(!prepared.dark_theme);
        assert_eq!(prepared.scale, 1.0);
        assert_eq!(prepared.pad, 24);
        assert_eq!(prepared.image.dimensions(), (1448, 1248));
    }
}
