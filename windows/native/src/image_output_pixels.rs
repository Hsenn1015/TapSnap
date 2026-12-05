use crate::pixels::Frame;

const MAX_PIXELS: u64 = 64_000_000;
#[derive(Clone, Copy)]
pub(super) enum Axis {
    Width,
    Height,
    Longest,
}
pub(super) fn dimensions(frame: &Frame, axis: Axis, target: u32) -> Result<(u32, u32), String> {
    let reference = match axis {
        Axis::Width => frame.width,
        Axis::Height => frame.height,
        Axis::Longest => frame.width.max(frame.height),
    };
    if target == 0 || reference == 0 {
        return Err("请输入正整数像素尺寸。".into());
    }
    let scaled = |n: u32| {
        u32::try_from(
            ((u64::from(n) * u64::from(target) + u64::from(reference) / 2) / u64::from(reference))
                .max(1),
        )
        .map_err(|_| "输出尺寸过大。")
    };
    let size = (scaled(frame.width)?, scaled(frame.height)?);
    limit(size)?;
    Ok(size)
}
fn limit((w, h): (u32, u32)) -> Result<(), String> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        Err("输出画布上限为 6400 万像素。".into())
    } else {
        Ok(())
    }
}
fn blank((width, height): (u32, u32)) -> Result<Frame, String> {
    limit((width, height))?;
    let len = Frame::byte_len(width, height).ok_or("图像尺寸越界。")?;
    let mut bgra = Vec::new();
    bgra.try_reserve_exact(len)
        .map_err(|_| "没有足够的内存创建图片。")?;
    bgra.resize(len, 0);
    Ok(Frame {
        x: 0,
        y: 0,
        width,
        height,
        bgra,
    })
}
// The source interval and its weights for one destination coordinate. Downscaling
// averages pixel coverage. Upscaling interpolates adjacent source pixel centres.
#[derive(Clone, Copy)]
struct Filter {
    start: u32,
    end: u32,
    lo: f64,
    hi: f64,
    shrinking: bool,
}
impl Filter {
    fn new(pos: u32, src: u32, dst: u32) -> Self {
        if src > dst {
            let ratio = f64::from(src) / f64::from(dst);
            let lo = f64::from(pos) * ratio;
            let hi = f64::from(pos + 1) * ratio;
            Self {
                start: lo.floor() as u32,
                end: (hi.ceil() as u32).min(src),
                lo,
                hi,
                shrinking: true,
            }
        } else {
            let center = ((f64::from(pos) + 0.5) * f64::from(src) / f64::from(dst) - 0.5)
                .clamp(0.0, f64::from(src - 1));
            Self {
                start: center.floor() as u32,
                end: (center.ceil() as u32 + 1).min(src),
                lo: center,
                hi: center,
                shrinking: false,
            }
        }
    }
    fn weight(self, p: u32) -> f64 {
        if self.shrinking {
            self.hi.min(f64::from(p + 1)) - self.lo.max(f64::from(p))
        } else {
            1.0 - (f64::from(p) - self.lo).abs()
        }
    }
}
pub(super) fn resize(
    source: &Frame,
    size: (u32, u32),
    valid: impl Fn() -> bool,
) -> Result<Frame, String> {
    if source.width == 0
        || source.height == 0
        || Frame::byte_len(source.width, source.height) != Some(source.bgra.len())
    {
        return Err("源图片像素无效。".into());
    }
    let mut out = blank(size)?;
    if size == (source.width, source.height) {
        out.bgra.copy_from_slice(&source.bgra);
        return Ok(out);
    }
    for y in 0..out.height {
        if !valid() {
            return Err("已取消更新。".into());
        }
        let fy = Filter::new(y, source.height, out.height);
        for x in 0..out.width {
            let fx = Filter::new(x, source.width, out.width);
            let (mut colors, mut alpha, mut total) = ([0.0; 3], 0.0, 0.0);
            for sy in fy.start..fy.end {
                let wy = fy.weight(sy);
                for sx in fx.start..fx.end {
                    let w = wy * fx.weight(sx);
                    let p = 4 * (sy as usize * source.width as usize + sx as usize);
                    let aw = w * f64::from(source.bgra[p + 3]);
                    total += w;
                    alpha += aw;
                    for (c, acc) in colors.iter_mut().enumerate() {
                        *acc += aw * f64::from(source.bgra[p + c]);
                    }
                }
            }
            let i = 4 * (y as usize * out.width as usize + x as usize);
            if alpha > 0. {
                for (dst, acc) in out.bgra[i..i + 3].iter_mut().zip(colors) {
                    *dst = (acc / alpha).round() as u8
                }
            }
            out.bgra[i + 3] = (alpha / total).round() as u8;
        }
    }
    Ok(out)
}
pub(super) fn joined_size(a: &Frame, b: &Frame, vertical: bool) -> Result<(u32, u32), String> {
    let dim = if vertical {
        (
            a.width.max(b.width),
            a.height.checked_add(b.height).ok_or("图片高度越界。")?,
        )
    } else {
        (
            a.width.checked_add(b.width).ok_or("图片宽度越界。")?,
            a.height.max(b.height),
        )
    };
    limit(dim)?;
    Ok(dim)
}
pub(super) fn join(a: &Frame, b: &Frame, vertical: bool) -> Result<Frame, String> {
    let mut out = blank(joined_size(a, b, vertical)?)?;
    for (f, x, y) in [
        (a, 0, 0),
        (
            b,
            if vertical { 0 } else { a.width },
            if vertical { a.height } else { 0 },
        ),
    ] {
        if f.width == 0 || f.height == 0 || Frame::byte_len(f.width, f.height) != Some(f.bgra.len())
        {
            return Err("源图片像素无效。".into());
        }
        for row in 0..f.height {
            let src = (row as usize) * f.width as usize * 4;
            let dst = ((y + row) as usize * out.width as usize + x as usize) * 4;
            let len = f.width as usize * 4;
            out.bgra[dst..dst + len].copy_from_slice(&f.bgra[src..src + len]);
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn frame(w: u32, h: u32, color: [u8; 4]) -> Frame {
        Frame {
            x: -400,
            y: 50,
            width: w,
            height: h,
            bgra: color.repeat((w * h) as usize),
        }
    }
    #[test]
    fn dimension_modes_round_half_up_and_enforce_the_legacy_canvas_limit() {
        let f = frame(5, 2, [0; 4]);
        assert_eq!(dimensions(&f, Axis::Width, 10).unwrap(), (10, 4));
        assert_eq!(dimensions(&f, Axis::Height, 3).unwrap(), (8, 3));
        assert_eq!(dimensions(&f, Axis::Longest, 2).unwrap(), (2, 1));
        assert!(dimensions(&f, Axis::Height, u32::MAX).is_err());
        let tall = frame(2, 5, [0; 4]);
        assert_eq!(dimensions(&tall, Axis::Longest, 10).unwrap(), (4, 10));
        assert!(dimensions(&tall, Axis::Width, 0).is_err());
    }
    #[test]
    fn transparent_hidden_rgb_never_bleeds_into_resampling() {
        let mut f = frame(2, 1, [255, 0, 0, 0]);
        f.bgra[4..].copy_from_slice(&[0, 0, 255, 255]);
        assert_eq!(resize(&f, (1, 1), || true).unwrap().bgra, [0, 0, 255, 128]);
        let larger = resize(&f, (4, 2), || true).unwrap();
        assert_eq!(&larger.bgra[4..8], &[0, 0, 255, 64]);
        assert_eq!(&larger.bgra[8..12], &[0, 0, 255, 191]);
        assert!(resize(&f, (4, 2), || false).is_err());
    }
    #[test]
    fn horizontal_vertical_and_swapped_joins_keep_pixels_and_transparent_padding() {
        let a = frame(2, 1, [2, 3, 4, 255]);
        let b = frame(1, 2, [5, 6, 7, 92]);
        let h = join(&a, &b, false).unwrap();
        assert_eq!((h.width, h.height), (3, 2));
        assert_eq!(&h.bgra[8..12], &b.bgra[..4]);
        assert_eq!(&h.bgra[12..20], &[0; 8]);
        let v = join(&b, &a, true).unwrap();
        assert_eq!((v.width, v.height), (2, 3));
        assert_eq!(&v.bgra[4..8], &[0; 4]);
        assert_eq!(&v.bgra[16..], &a.bgra);
    }
}
