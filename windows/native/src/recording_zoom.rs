#[derive(Clone, Copy, Debug)]
pub struct Click {
    pub at: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub start: f64,
    pub end: f64,
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Easing {
    #[default]
    Cinema,
    Snappy,
    Spring,
}
impl Easing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cinema => "电影缓动",
            Self::Snappy => "快速缓动",
            Self::Spring => "弹性缓动",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Cinema => Self::Snappy,
            Self::Snappy => Self::Spring,
            Self::Spring => Self::Cinema,
        }
    }
    fn weight(self, t: f64) -> f64 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Cinema => t.powi(3) * (t * (t * 6. - 15.) + 10.),
            Self::Snappy if t < 0.5 => 4. * t.powi(3),
            Self::Snappy => 1. - (-2. * t + 2.).powi(3) / 2.,
            Self::Spring => (1. + 2.4 * (t - 1.).powi(3) + 1.4 * (t - 1.).powi(2)).clamp(0., 1.06),
        }
    }
}

pub fn automatic(clicks: &[Click], duration: f64, scale: f64) -> Vec<Shot> {
    let mut out: Vec<Shot> = Vec::new();
    if duration < 0.6 {
        return out;
    }
    let mut i = 0;
    while i < clicks.len() {
        let mut end = i + 1;
        while end < clicks.len() {
            let (a, b) = (clicks[end - 1], clicks[end]);
            if b.at - a.at > 1.35 || (b.x - a.x).hypot(b.y - a.y) > 0.28 {
                break;
            }
            end += 1;
        }
        let group = &clicks[i..end];
        i = end;
        let mut start = (group[0].at - 0.35).max(0.);
        let mut stop = (group.last().unwrap().at + 0.85)
            .max(start + 1.45)
            .min(duration);
        if stop - start < 0.8 {
            stop = (start + 0.8).min(duration);
            start = (stop - 0.8).max(0.);
        }
        let x = (group.iter().map(|c| c.x).sum::<f64>() / group.len() as f64).clamp(0.12, 0.88);
        let y = (group.iter().map(|c| c.y).sum::<f64>() / group.len() as f64).clamp(0.12, 0.88);
        if let Some(last) = out.last_mut().filter(|s| start < s.end + 0.35) {
            let mid = (last.end + start) / 2.;
            if mid - last.start >= 0.7 && stop - mid >= 0.7 {
                last.end = (mid - 0.08).max(last.start + 0.6);
                start = (mid + 0.08).min(stop - 0.6);
            } else {
                last.end = last.end.max(stop);
                last.x = (last.x + x) / 2.;
                last.y = (last.y + y) / 2.;
                continue;
            }
        }
        if stop - start >= 0.45 {
            out.push(Shot {
                start,
                end: stop,
                scale,
                x,
                y,
            });
        }
    }
    out
}

pub fn manual(
    at: f64,
    duration: f64,
    existing: &[Shot],
    scale: f64,
    x: f64,
    y: f64,
) -> Result<Shot, String> {
    let mut ordered = existing.to_vec();
    ordered.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut start = 0.;
    let mut slots = Vec::new();
    for shot in ordered {
        if shot.start - 0.08 - start >= 0.45 {
            slots.push((start, shot.start - 0.08));
        }
        start = shot.end + 0.08;
    }
    if duration - start >= 0.45 {
        slots.push((start, duration));
    }
    let (a, b) = slots
        .into_iter()
        .min_by(|(a, b), (c, d)| {
            (at - at.clamp(*a, *b))
                .abs()
                .total_cmp(&(at - at.clamp(*c, *d)).abs())
        })
        .ok_or("没有足够的空余时间可插入缩放镜头。")?;
    let span = (duration * 0.22).clamp(0.7, 1.8).min(b - a);
    let from = (at - span / 2.).clamp(a, (b - span).max(a));
    Ok(Shot {
        start: from,
        end: from + span,
        scale,
        x: x.clamp(0.08, 0.92),
        y: y.clamp(0.08, 0.92),
    })
}

// Input is already annotated, including privacy masks. Zoom only samples those
// composited pixels, so the unmasked source can never enter a magnified frame.
pub fn render(
    data: &mut Vec<u8>,
    width: u32,
    height: u32,
    shots: &[Shot],
    at: f64,
    easing: Easing,
) {
    render_with_blur(data, width, height, shots, at, easing, false);
}

pub fn render_with_blur(
    data: &mut Vec<u8>,
    width: u32,
    height: u32,
    shots: &[Shot],
    at: f64,
    easing: Easing,
    motion_blur: bool,
) {
    let Some(shot) = shots.iter().find(|s| s.start <= at && at < s.end) else {
        return;
    };
    let ramp = (0.38f64).min((shot.end - shot.start) * 0.32);
    let fraction = ((at - shot.start).min(shot.end - at) / ramp).clamp(0., 1.);
    let zoom = 1. + (shot.scale - 1.) * easing.weight(fraction);
    if zoom <= 1.00001 {
        return;
    }
    let w = f64::from(width) / zoom;
    let h = f64::from(height) / zoom;
    let x0 = (shot.x * f64::from(width) - w / 2.).clamp(0., f64::from(width) - w);
    let y0 = (shot.y * f64::from(height) - h / 2.).clamp(0., f64::from(height) - h);
    let xs: Vec<_> = (0..width)
        .map(|x| (x0 + f64::from(x) / zoom) as usize * 4)
        .collect();
    let mut out = Vec::with_capacity(data.len());
    for y in 0..height {
        let row = (y0 + f64::from(y) / zoom) as usize * width as usize * 4;
        for x in &xs {
            out.extend_from_slice(&data[row + x..row + x + 4]);
        }
    }
    // Apply lightweight 3-tap radial motion blur during active camera push/pull transitions.
    if motion_blur && fraction > 0.04 && fraction < 0.92 && width >= 16 && height >= 16 {
        let strength = ((1.0 - (fraction * 2.0 - 1.0).abs()) * 0.018 * (shot.scale - 1.0))
            .clamp(0.0, 0.035);
        if strength > 0.002 {
            let cx = shot.x * f64::from(width);
            let cy = shot.y * f64::from(height);
            let mut blurred = out.clone();
            let iw = width as usize;
            let ih = height as usize;
            for y in 0..ih {
                let dy = y as f64 - cy;
                for x in 0..iw {
                    let dx = x as f64 - cx;
                    let sx1 = ((x as f64 - dx * strength).round() as isize).clamp(0, iw as isize - 1) as usize;
                    let sy1 = ((y as f64 - dy * strength).round() as isize).clamp(0, ih as isize - 1) as usize;
                    let sx2 = ((x as f64 + dx * strength).round() as isize).clamp(0, iw as isize - 1) as usize;
                    let sy2 = ((y as f64 + dy * strength).round() as isize).clamp(0, ih as isize - 1) as usize;
                    let i0 = (y * iw + x) * 4;
                    let i1 = (sy1 * iw + sx1) * 4;
                    let i2 = (sy2 * iw + sx2) * 4;
                    for c in 0..3 {
                        blurred[i0 + c] = ((u16::from(out[i0 + c]) * 2
                            + u16::from(out[i1 + c])
                            + u16::from(out[i2 + c]))
                            / 4) as u8;
                    }
                }
            }
            *data = blurred;
            return;
        }
    }
    *data = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_clusters_and_manual_shots_have_distinct_bounded_intervals() {
        let clicks = [
            Click {
                at: 0.5,
                x: 0.1,
                y: 0.4,
            },
            Click {
                at: 0.8,
                x: 0.2,
                y: 0.4,
            },
            Click {
                at: 5.,
                x: 0.9,
                y: 0.6,
            },
        ];
        let mut shots = automatic(&clicks, 8.0, 1.8);
        assert_eq!(shots.len(), 2);
        assert!((shots[0].x - 0.15).abs() < 0.001);
        assert!(shots[0].start < 0.5 && shots[0].end > 0.8 && shots[0].end < shots[1].start);
        let third = manual(3.4, 8.0, &shots, 2., 0.4, 0.7).unwrap();
        assert!(shots
            .iter()
            .all(|s| s.end <= third.start || third.end <= s.start));
        shots.push(third);
        assert!(automatic(&[], 8.0, 1.5).is_empty());
        assert!(manual(0.1, 0.3, &[], 1.5, 0.5, 0.5).is_err());
    }
    #[test]
    fn easing_moves_focus_without_exposing_a_burned_mask() {
        let mut pixels = [230, 22, 12, 255].repeat(100 * 40);
        for y in 0..40 {
            for x in 60..80 {
                pixels[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        let shot = Shot {
            start: 0.0,
            end: 1.5,
            scale: 2.,
            x: 0.7,
            y: 0.5,
        };
        for curve in [Easing::Cinema, Easing::Snappy, Easing::Spring] {
            let mut still = pixels.clone();
            render(&mut still, 100, 40, &[shot], 0., curve);
            assert_eq!(still, pixels);
            render(&mut still, 100, 40, &[shot], 0.75, curve);
            assert_eq!(
                &still[(20 * 100 + 50) * 4..(20 * 100 + 50) * 4 + 4],
                &[0, 0, 0, 255]
            );
            assert_eq!(
                &still[(20 * 100 + 95) * 4..(20 * 100 + 95) * 4 + 4],
                &[230, 22, 12, 255]
            );
            assert!(curve.weight(0.2) > 0. && curve.weight(1.) >= 0.99);
        }
    }
}
