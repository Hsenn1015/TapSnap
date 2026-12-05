use crate::pixels::Frame;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher};

const MAX_PIXELS: u64 = 64_000_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Unchanged,
    Added,
    Mismatch,
    Reversed,
    Limit,
}

pub struct Stitcher {
    horizontal: bool,
    width: usize,
    rows: Vec<u64>,
    image: Frame,
}

fn transpose(frame: &Frame) -> Frame {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut bgra = vec![0; frame.bgra.len()];
    for row in (0..h).step_by(32) {
        for col in (0..w).step_by(32) {
            for y in row..(row + 32).min(h) {
                for x in col..(col + 32).min(w) {
                    let src = (y * w + x) * 4;
                    let dst = (x * h + y) * 4;
                    bgra[dst..dst + 4].copy_from_slice(&frame.bgra[src..src + 4]);
                }
            }
        }
    }
    Frame {
        x: frame.x,
        y: frame.y,
        width: frame.height,
        height: frame.width,
        bgra,
    }
}

fn row_hashes(frame: &Frame) -> Vec<u64> {
    let width = frame.width as usize;
    // Scrollbars near either edge change independently of document pixels.
    let inset = (width / 18).clamp(1, 24);
    frame
        .bgra
        .chunks_exact(width * 4)
        .map(|row| {
            let mut hash = DefaultHasher::new();
            hash.write(&row[4 * inset..4 * (width - inset)]);
            hash.finish()
        })
        .collect()
}

impl Stitcher {
    pub fn new(frame: &Frame, horizontal: bool) -> Result<Self, String> {
        let area = u64::from(frame.width) * u64::from(frame.height);
        let (cross, along) = if horizontal {
            (frame.height, frame.width)
        } else {
            (frame.width, frame.height)
        };
        if cross <= 16 || along <= 32 || area > MAX_PIXELS || frame.bgra.len() as u64 != area * 4 {
            return Err("请重新选择大小合适的滚动区域".into());
        }
        let image = if horizontal {
            transpose(frame)
        } else {
            frame.clone()
        };
        Ok(Self {
            horizontal,
            width: image.width as usize,
            rows: row_hashes(&image),
            image,
        })
    }

    pub fn length(&self) -> u32 {
        self.image.height
    }

    pub fn append(&mut self, frame: Frame) -> Progress {
        let (width, height) = if self.horizontal {
            (frame.height, frame.width)
        } else {
            (frame.width, frame.height)
        };
        if width as usize != self.width
            || height as usize != self.rows.len()
            || Frame::byte_len(width, height) != Some(frame.bgra.len())
        {
            return Progress::Mismatch;
        }
        let next = if self.horizontal {
            transpose(&frame)
        } else {
            frame
        };
        let rows = row_hashes(&next);
        let Some(top) = self.rows.iter().zip(&rows).position(|(a, b)| a != b) else {
            return Progress::Unchanged;
        };
        let bottom = self
            .rows
            .iter()
            .zip(&rows)
            .rposition(|(a, b)| a != b)
            .unwrap()
            + 1;
        let old = &self.rows[top..bottom];
        let new = &rows[top..bottom];
        let Some(shift) = displacement(old, new) else {
            return Progress::Mismatch;
        };
        if shift < 0 {
            return Progress::Reversed;
        }
        if shift == 0 {
            return Progress::Unchanged;
        }
        let shift = shift as usize;
        let length = self.image.height as usize + shift;
        if length as u64 * self.width as u64 > MAX_PIXELS {
            return Progress::Limit;
        }

        // Inside the overlap both images contain the same document rows. Replacing the
        // old tail here retains the first header and the latest footer exactly once.
        let seam = top + (bottom - top - shift) / 2;
        let stride = self.width * 4;
        let keep = (length - rows.len() + seam) * stride;
        self.image.bgra.truncate(keep);
        self.image
            .bgra
            .extend_from_slice(&next.bgra[seam * stride..]);
        self.image.height = length as u32;
        self.rows = rows;
        Progress::Added
    }

    pub fn into_image(self) -> Frame {
        if self.horizontal {
            transpose(&self.image)
        } else {
            self.image
        }
    }
}

fn displacement(old: &[u64], new: &[u64]) -> Option<isize> {
    let len = old.len();
    let minimum = (len / 6).clamp(24, 96);
    if len <= minimum {
        return None;
    }
    // Downweight recurring background rows. Long runs of whitespace alone are
    // weak evidence for a shift, even when they occupy most of the selection.
    let mut occurrences = HashMap::<u64, usize>::new();
    for &row in old.iter().chain(new) {
        *occurrences.entry(row).or_default() += 1;
    }
    let weights = |rows: &[u64]| -> Vec<f64> {
        rows.iter()
            .map(|r| 1.0 / (occurrences[r] as f64).sqrt())
            .collect()
    };
    let (a, b) = (weights(old), weights(new));
    let score = |shift: isize, step: usize| {
        let n = len - shift.unsigned_abs();
        let i = shift.max(0) as usize;
        let j = (-shift).max(0) as usize;
        let (mut same, mut total) = (0.0, 0.0);
        for k in (0..n).step_by(step) {
            let weight = a[i + k].max(b[j + k]);
            total += weight;
            if old[i + k] == new[j + k] {
                same += weight;
            }
        }
        same / total
    };
    let max_shift = (len - minimum) as isize;
    let mut best: (f64, isize) = (0.0, 0);
    let mut runner_up: f64 = 0.0;
    for shift in -max_shift..=max_shift {
        let step = ((len - shift.unsigned_abs()) / 72).max(1);
        if score(shift, step) < 0.82 {
            continue;
        }
        let verified = score(shift, 1);
        if verified > best.0 {
            runner_up = best.0;
            best = (verified, shift);
        } else {
            runner_up = runner_up.max(verified);
        }
        if runner_up == 1.0 {
            return None;
        }
    }
    (best.0 >= 0.90 && best.0 - runner_up >= 0.025).then_some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Rect;

    fn page() -> Frame {
        let mut bgra = Vec::new();
        for y in 0..160_u32 {
            for x in 0..160_u32 {
                bgra.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8, 255]);
            }
        }
        Frame {
            x: 0,
            y: 0,
            width: 160,
            height: 160,
            bgra,
        }
    }

    #[test]
    fn stitches_both_axes_pixel_for_pixel() {
        let page = page();
        for horizontal in [false, true] {
            let view = |offset| {
                let (left, top) = if horizontal { (offset, 0) } else { (0, offset) };
                page.crop(Rect {
                    left,
                    top,
                    right: left + 80,
                    bottom: top + 80,
                })
                .unwrap()
            };
            let mut stitcher = Stitcher::new(&view(0), horizontal).unwrap();
            assert_eq!(stitcher.append(view(0)), Progress::Unchanged);
            assert_eq!(stitcher.append(view(24)), Progress::Added);
            assert_eq!(stitcher.append(view(12)), Progress::Reversed);
            assert_eq!(stitcher.append(view(48)), Progress::Added);
            let (w, h) = if horizontal { (128, 80) } else { (80, 128) };
            assert_eq!(
                stitcher.into_image().bgra,
                page.crop(Rect {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h
                })
                .unwrap()
                .bgra
            );
        }
    }

    #[test]
    fn fixed_header_and_footer_appear_once() {
        let page = page();
        let view = |offset| {
            let mut image = page
                .crop(Rect {
                    left: 0,
                    top: offset,
                    right: 80,
                    bottom: offset + 80,
                })
                .unwrap();
            image.bgra[..8 * 80 * 4].fill(30);
            image.bgra[72 * 80 * 4..].fill(210);
            image
        };
        let mut stitcher = Stitcher::new(&view(0), false).unwrap();
        assert_eq!(stitcher.append(view(20)), Progress::Added);
        let image = stitcher.into_image();
        let mut expected = page
            .crop(Rect {
                left: 0,
                top: 0,
                right: 80,
                bottom: 100,
            })
            .unwrap();
        expected.bgra[..8 * 80 * 4].fill(30);
        expected.bgra[92 * 80 * 4..].fill(210);
        assert_eq!(expected.bgra, image.bgra);
    }

    #[test]
    fn rejects_unrelated_and_ambiguous_frames() {
        let mut stitcher = Stitcher::new(&page(), false).unwrap();
        let mut other = page();
        other.bgra.fill(88);
        assert_eq!(stitcher.append(other), Progress::Mismatch);
        let repeated: Vec<_> = (0..120).map(|i| i % 8).collect();
        let shifted: Vec<_> = (0..120).map(|i| (i + 2) % 8).collect();
        assert!(displacement(&repeated, &shifted).is_none());
    }

    #[test]
    fn size_limit_keeps_the_last_matching_frame() {
        let page = page();
        let first = page
            .crop(Rect {
                left: 0,
                top: 0,
                right: 80,
                bottom: 80,
            })
            .unwrap();
        let next = page
            .crop(Rect {
                left: 0,
                top: 24,
                right: 80,
                bottom: 104,
            })
            .unwrap();
        let mut stitcher = Stitcher::new(&first, false).unwrap();
        // Exercise the limit before allocating hundreds of megabytes for a test image.
        stitcher.image.height = (MAX_PIXELS / 80) as u32;
        assert_eq!(stitcher.append(next.clone()), Progress::Limit);
        assert_eq!(stitcher.image.bgra, first.bgra);
        stitcher.image.height = 80;
        assert_eq!(stitcher.append(next), Progress::Added);
    }
}
