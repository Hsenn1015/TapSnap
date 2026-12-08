use crate::pixels::Frame;
use std::collections::HashSet;

const MAX_PIXELS: u64 = 64_000_000;
const MIN_CORRELATION: f64 = 0.88;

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
    frame_height: usize,
    first: Frame,
    footer: Frame,
    viewport: (usize, usize, usize, usize), // (left, top, width, height) in oriented coordinates
    previous: Frame,
    body: Frame,
    segments: u32,
    min_correlation: f64,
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
        let width = image.width as usize;
        let frame_height = image.height as usize;
        Ok(Self {
            horizontal,
            width,
            frame_height,
            first: image.clone(),
            footer: image.clone(),
            viewport: (0, 0, width, frame_height),
            previous: image.clone(),
            body: image,
            segments: 1,
            min_correlation: MIN_CORRELATION,
        })
    }

    pub fn set_min_correlation(&mut self, value: f64) {
        self.min_correlation = value.clamp(0.75, 0.96);
    }

    pub fn set_viewport(&mut self, rect: crate::pixels::Rect) -> Result<(), String> {
        if self.body.height as usize > self.viewport.3 {
            return Err("拼接开始后无法更换滚动区域".into());
        }
        let (x, y, w, h) = if self.horizontal {
            (
                rect.top - self.first.y,
                rect.left - self.first.x,
                rect.bottom - rect.top,
                rect.right - rect.left,
            )
        } else {
            (
                rect.left - self.first.x,
                rect.top - self.first.y,
                rect.right - rect.left,
                rect.bottom - rect.top,
            )
        };
        if x < 0
            || y < 0
            || w <= 16
            || h <= 32
            || (x + w) as usize > self.width
            || (y + h) as usize > self.frame_height
        {
            return Err("滚动区域太小或超出选区".into());
        }
        let vp = (x as usize, y as usize, w as usize, h as usize);
        let cropped = crop_local(&self.first, vp);
        self.viewport = vp;
        self.previous = cropped.clone();
        self.body = cropped;
        Ok(())
    }

    pub fn length(&self) -> u32 {
        (self.frame_height + self.added_rows()) as u32
    }

    pub fn segments(&self) -> u32 {
        self.segments
    }

    pub fn dimensions(&self) -> (u32, u32) {
        let len = self.length();
        if self.horizontal {
            (len, self.width as u32)
        } else {
            (self.width as u32, len)
        }
    }

    fn added_rows(&self) -> usize {
        (self.body.height as usize).saturating_sub(self.viewport.3)
    }

    /// Fast upright preview thumbnail sampler for live capture feedback without transposing
    /// or copying the full stitched canvas.
    pub fn preview_sample(&self, max_w: u32, max_h: u32) -> Frame {
        let (out_w, out_h) = self.dimensions();
        let scale = (f64::from(max_w.max(1)) / f64::from(out_w.max(1)))
            .min(f64::from(max_h.max(1)) / f64::from(out_h.max(1)))
            .min(1.0);
        let pw = (f64::from(out_w) * scale).round().max(1.0) as usize;
        let ph = (f64::from(out_h) * scale).round().max(1.0) as usize;
        let total_len = self.length() as usize;
        let (vp_l, vp_t, vp_w, vp_h) = self.viewport;
        let vp_r = vp_l + vp_w;
        let vp_b = vp_t + vp_h;
        let added = self.added_rows();
        let footer_start = vp_b + added;

        let mut bgra = vec![255u8; pw * ph * 4];
        for py in 0..ph {
            for px in 0..pw {
                let (actual_x, actual_y) = if self.horizontal {
                    (
                        (py * self.width / ph).min(self.width - 1),
                        (px * total_len / pw).min(total_len - 1),
                    )
                } else {
                    (
                        (px * self.width / pw).min(self.width - 1),
                        (py * total_len / ph).min(total_len - 1),
                    )
                };
                let dst = (py * pw + px) * 4;
                if actual_y >= footer_start {
                    let sy = (actual_y - added).min(self.frame_height - 1);
                    let src = (sy * self.width + actual_x) * 4;
                    bgra[dst..dst + 4].copy_from_slice(&self.footer.bgra[src..src + 4]);
                } else if actual_y >= vp_t && actual_x >= vp_l && actual_x < vp_r {
                    let bx = actual_x - vp_l;
                    let by = (actual_y - vp_t).min(self.body.height as usize - 1);
                    let src = (by * vp_w + bx) * 4;
                    bgra[dst..dst + 4].copy_from_slice(&self.body.bgra[src..src + 4]);
                } else if actual_y < vp_b {
                    let src = (actual_y * self.width + actual_x) * 4;
                    bgra[dst..dst + 4].copy_from_slice(&self.first.bgra[src..src + 4]);
                }
            }
        }
        Frame {
            x: self.first.x,
            y: self.first.y,
            width: pw as u32,
            height: ph as u32,
            bgra,
        }
    }

    pub fn append(&mut self, frame: Frame) -> Progress {
        let (width, height) = if self.horizontal {
            (frame.height, frame.width)
        } else {
            (frame.width, frame.height)
        };
        if width as usize != self.width
            || height as usize != self.frame_height
            || Frame::byte_len(width, height) != Some(frame.bgra.len())
        {
            return Progress::Mismatch;
        }
        let oriented = if self.horizontal {
            transpose(&frame)
        } else {
            frame
        };
        let next = if self.viewport == (0, 0, self.width, self.frame_height) {
            oriented.clone()
        } else {
            crop_local(&oriented, self.viewport)
        };
        if next.bgra == self.previous.bgra {
            return Progress::Unchanged;
        }

        let matcher = MatchImages::new(&self.previous, &next);
        let Some(matched) = matcher.find_shift() else {
            return Progress::Mismatch;
        };
        if matched.confidence < self.min_correlation {
            return Progress::Mismatch;
        }
        if matched.shift < 0 {
            return Progress::Reversed;
        }
        if matched.shift == 0 {
            self.previous = next;
            return Progress::Unchanged;
        }

        let shift = matched.shift as usize;
        let total_length = self.length() as usize + shift;
        if total_length as u64 * self.width as u64 > MAX_PIXELS {
            return Progress::Limit;
        }

        let seam = matcher.choose_seam(matched);
        let vp_w = self.viewport.2;
        let vp_h = self.viewport.3;
        let stride = vp_w * 4;
        let new_body_h = self.body.height as usize + shift;
        let retained_rows = new_body_h - (vp_h - seam);
        self.body.bgra.truncate(retained_rows * stride);
        self.body
            .bgra
            .extend_from_slice(&next.bgra[seam * stride..]);
        self.body.height = new_body_h as u32;
        self.previous = next;
        self.footer = oriented;
        self.segments = self.segments.saturating_add(1);
        Progress::Added
    }

    pub fn into_image(self) -> Frame {
        let oriented = if self.viewport == (0, 0, self.width, self.frame_height) {
            self.body
        } else {
            let total_h = self.length() as usize;
            let stride = self.width * 4;
            let mut bgra = vec![255u8; total_h * stride];
            let (vp_l, vp_t, vp_w, vp_h) = self.viewport;
            let vp_b = vp_t + vp_h;
            let first_bytes = vp_b * stride;
            bgra[..first_bytes].copy_from_slice(&self.first.bgra[..first_bytes]);
            let footer_rows = self.frame_height - vp_b;
            let footer_bytes = footer_rows * stride;
            if footer_bytes > 0 {
                let dst_start = bgra.len() - footer_bytes;
                bgra[dst_start..].copy_from_slice(&self.footer.bgra[vp_b * stride..]);
            }
            let body_stride = vp_w * 4;
            for y in 0..self.body.height as usize {
                let dst = (vp_t + y) * stride + vp_l * 4;
                let src = y * body_stride;
                bgra[dst..dst + body_stride].copy_from_slice(&self.body.bgra[src..src + body_stride]);
            }
            Frame {
                x: self.first.x,
                y: self.first.y,
                width: self.width as u32,
                height: total_h as u32,
                bgra,
            }
        };
        if self.horizontal {
            transpose(&oriented)
        } else {
            oriented
        }
    }
}

fn crop_local(frame: &Frame, vp: (usize, usize, usize, usize)) -> Frame {
    let (l, t, w, h) = vp;
    let src_stride = frame.width as usize * 4;
    let dst_stride = w * 4;
    let mut bgra = vec![0u8; h * dst_stride];
    for y in 0..h {
        let src = (t + y) * src_stride + l * 4;
        let dst = y * dst_stride;
        bgra[dst..dst + dst_stride].copy_from_slice(&frame.bgra[src..src + dst_stride]);
    }
    Frame {
        x: frame.x,
        y: frame.y,
        width: w as u32,
        height: h as u32,
        bgra,
    }
}

#[derive(Clone, Copy)]
struct ShiftMatch {
    shift: isize,
    confidence: f64,
    top: usize,
    bottom: usize,
}

struct MatchImages<'a> {
    width: usize,
    height: usize,
    previous: Vec<u8>,
    next: Vec<u8>,
    orig_a: &'a Frame,
    orig_b: &'a Frame,
}

impl<'a> MatchImages<'a> {
    fn new(a: &'a Frame, b: &'a Frame) -> Self {
        let width = (a.width as usize).min(480);
        let height = a.height as usize;
        Self {
            width,
            height,
            previous: grayscale(a, width),
            next: grayscale(b, width),
            orig_a: a,
            orig_b: b,
        }
    }

    fn minimum_overlap(visible_height: usize) -> usize {
        (visible_height / 6).clamp(24, 96)
    }

    fn find_shift(&self) -> Option<ShiftMatch> {
        if self.previous == self.next {
            let max_shift = self
                .height
                .saturating_sub(Self::minimum_overlap(self.height)) as isize;
            if let (Some(exact), 1) = self.unique_exact_overlap(0, self.height, max_shift) {
                return Some(exact);
            }
            return Some(ShiftMatch {
                shift: 0,
                confidence: 1.0,
                top: 0,
                bottom: self.height,
            });
        }

        // Trim static headers and footers (or frozen left/right columns on horizontal captures).
        let mut top = 0;
        let mut bottom = self.height;
        while top < bottom && self.same_row(top) {
            top += 1;
        }
        while bottom > top && self.same_row(bottom - 1) {
            bottom -= 1;
        }
        let visible_height = bottom.saturating_sub(top);
        if visible_height <= 32 {
            return None;
        }

        let minimum_overlap = Self::minimum_overlap(visible_height);
        if visible_height <= minimum_overlap {
            return None;
        }
        let max_shift = (visible_height - minimum_overlap) as isize;
        let span = (2 * max_shift + 1) as usize;
        let mut scores = vec![-2.0_f64; span];
        let mut best_shift = 0isize;
        let mut best = -2.0_f64;

        if max_shift <= 48 {
            for shift in -max_shift..=max_shift {
                let overlap = visible_height - shift.unsigned_abs();
                let score = self.correlation(top, shift, overlap, (overlap / 80).max(1));
                scores[(shift + max_shift) as usize] = score;
                if score > best {
                    best = score;
                    best_shift = shift;
                }
            }
        } else {
            // 4x vertical box-filter pyramid coarse search (~20x faster on large frames).
            const FACTOR: usize = 4;
            let inset = (self.width / 32).max(1);
            let col_span = self.width.saturating_sub(2 * inset).max(1);
            let pyr_x_step = (col_span / 48).max(1);
            let pyr_w = (col_span + pyr_x_step - 1) / pyr_x_step;
            let pyr_h = visible_height / FACTOR;
            let pyr_max_shift = (max_shift / FACTOR as isize).max(1);

            let mut pyr_a = vec![0u8; pyr_w * pyr_h];
            let mut pyr_b = vec![0u8; pyr_w * pyr_h];
            for py in 0..pyr_h {
                let base_row = top + py * FACTOR;
                let dst_row = py * pyr_w;
                let mut px = 0;
                let mut x = inset;
                while x < self.width - inset && px < pyr_w {
                    let (mut sa, mut sb) = (0u32, 0u32);
                    for dy in 0..FACTOR {
                        let idx = (base_row + dy) * self.width + x;
                        sa += u32::from(self.previous[idx]);
                        sb += u32::from(self.next[idx]);
                    }
                    pyr_a[dst_row + px] = (sa / FACTOR as u32) as u8;
                    pyr_b[dst_row + px] = (sb / FACTOR as u32) as u8;
                    x += pyr_x_step;
                    px += 1;
                }
            }

            let mut coarse_peaks: Vec<(isize, f64)> = Vec::with_capacity(12);
            for p_shift in -pyr_max_shift..=pyr_max_shift {
                let s_a = p_shift.max(0) as usize;
                let s_b = (-p_shift).max(0) as usize;
                let ov = pyr_h - p_shift.unsigned_abs();
                if ov < 6 {
                    continue;
                }
                let p_score =
                    pyramid_correlation(&pyr_a, &pyr_b, pyr_w, s_a, s_b, ov, (ov / 48).max(1));
                let full_shift = (p_shift * FACTOR as isize).clamp(-max_shift, max_shift);
                if p_score > -1.0 {
                    if coarse_peaks.len() < 10 {
                        coarse_peaks.push((full_shift, p_score));
                    } else if let Some((min_idx, _)) = coarse_peaks
                        .iter()
                        .enumerate()
                        .min_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
                    {
                        if p_score > coarse_peaks[min_idx].1 {
                            coarse_peaks[min_idx] = (full_shift, p_score);
                        }
                    }
                }
            }

            let mut refine_centers: HashSet<isize> =
                [0, max_shift, -max_shift].into_iter().collect();
            for &(shift, _) in &coarse_peaks {
                refine_centers.insert(shift);
            }

            let mut refined = vec![false; span];
            for center in refine_centers {
                let lo = (-max_shift).max(center - FACTOR as isize);
                let hi = max_shift.min(center + FACTOR as isize);
                for shift in lo..=hi {
                    let idx = (shift + max_shift) as usize;
                    if refined[idx] {
                        continue;
                    }
                    refined[idx] = true;
                    let overlap = visible_height - shift.unsigned_abs();
                    let score = self.correlation(top, shift, overlap, (overlap / 80).max(1));
                    scores[idx] = score;
                    if score > best {
                        best = score;
                        best_shift = shift;
                    }
                }
            }

            // Low-SNR fallback: scan remaining shifts so genuine matches are never missed.
            if best < MIN_CORRELATION {
                for shift in -max_shift..=max_shift {
                    let idx = (shift + max_shift) as usize;
                    if refined[idx] {
                        continue;
                    }
                    let overlap = visible_height - shift.unsigned_abs();
                    let score = self.correlation(top, shift, overlap, (overlap / 80).max(1));
                    scores[idx] = score;
                    if score > best {
                        best = score;
                        best_shift = shift;
                    }
                }
            }
        }

        if best < MIN_CORRELATION {
            return None;
        }

        for shift in -max_shift..=max_shift {
            if (shift - best_shift).abs() > 2 && best - scores[(shift + max_shift) as usize] < 0.02 {
                return self.resolve_ambiguous_overlap(top, bottom, max_shift, &scores, best);
            }
        }

        let verified = self.correlation(top, best_shift, visible_height - best_shift.unsigned_abs(), 1);
        Some(ShiftMatch {
            shift: best_shift,
            confidence: best.min(verified),
            top,
            bottom,
        })
    }

    fn resolve_ambiguous_overlap(
        &self,
        top: usize,
        bottom: usize,
        max_shift: isize,
        scores: &[f64],
        best: f64,
    ) -> Option<ShiftMatch> {
        let (exact, count) = self.unique_exact_overlap(top, bottom, max_shift);
        if count == 1 {
            return exact;
        }
        if count > 1 {
            return None;
        }
        self.resolve_tolerant_interior_overlap(top, bottom, max_shift, scores, best)
    }

    fn unique_exact_overlap(
        &self,
        top: usize,
        bottom: usize,
        max_shift: isize,
    ) -> (Option<ShiftMatch>, usize) {
        let stride = self.orig_a.width as usize * 4;
        let mut found = None;
        let mut count = 0usize;
        for shift in -max_shift..=max_shift {
            let rows = bottom - top - shift.unsigned_abs();
            let a = (top + shift.max(0) as usize) * stride;
            let b = (top + (-shift).max(0) as usize) * stride;
            let last_row = (rows - 1) * stride;
            if self.orig_a.bgra[a + last_row..a + last_row + stride]
                != self.orig_b.bgra[b + last_row..b + last_row + stride]
            {
                continue;
            }
            if self.orig_a.bgra[a..a + rows * stride] != self.orig_b.bgra[b..b + rows * stride] {
                continue;
            }
            count += 1;
            if count > 1 {
                return (None, count);
            }
            found = Some(ShiftMatch {
                shift,
                confidence: 1.0,
                top,
                bottom,
            });
        }
        (found, count)
    }

    fn resolve_tolerant_interior_overlap(
        &self,
        top: usize,
        bottom: usize,
        max_shift: isize,
        scores: &[f64],
        best: f64,
    ) -> Option<ShiftMatch> {
        let threshold = best - 0.03;
        let mut candidates: Vec<(isize, f64)> = Vec::new();
        let mut shift = -max_shift;
        while shift <= max_shift {
            if scores[(shift + max_shift) as usize] < threshold {
                shift += 1;
                continue;
            }
            let mut peak_shift = shift;
            let mut peak_score = scores[(shift + max_shift) as usize];
            shift += 1;
            while shift <= max_shift && scores[(shift + max_shift) as usize] >= threshold {
                let s = scores[(shift + max_shift) as usize];
                if s > peak_score {
                    peak_score = s;
                    peak_shift = shift;
                }
                shift += 1;
            }
            candidates.push((peak_shift, peak_score));
        }
        if candidates.len() < 2 {
            return None;
        }

        let orig_w = self.orig_a.width as usize;
        let right_inset = if orig_w > 80 {
            (orig_w / 12).min(24)
        } else {
            0
        };
        let interior_width = orig_w.saturating_sub(right_inset);
        if interior_width <= 16 {
            return None;
        }

        let mut ranked: Vec<(isize, f64, usize, usize)> = Vec::with_capacity(candidates.len());
        for &(cand_shift, cand_score) in &candidates {
            let rows = bottom - top - cand_shift.unsigned_abs();
            if rows == 0 {
                continue;
            }
            let total_pixels = rows * interior_width;
            let cap = ((total_pixels as f64 * 0.05) as usize).max(64);
            let mismatches =
                self.interior_strong_mismatches(top, bottom, cand_shift, interior_width, cap);
            ranked.push((cand_shift, cand_score, mismatches, total_pixels));
        }
        if ranked.len() < 2 {
            return None;
        }

        ranked.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| b.1.total_cmp(&a.1)));
        let winner = ranked[0];
        if winner.2 as f64 > winner.3 as f64 * 0.015 {
            return None;
        }
        let runner_up = ranked.iter().find(|c| (c.0 - winner.0).abs() > 2)?;
        if runner_up.2 < (winner.2 * 4).max(12) {
            return None;
        }
        let verified = self.correlation(top, winner.0, bottom - top - winner.0.unsigned_abs(), 1);
        if verified < MIN_CORRELATION {
            return None;
        }
        Some(ShiftMatch {
            shift: winner.0,
            confidence: winner.1.min(verified),
            top,
            bottom,
        })
    }

    fn interior_strong_mismatches(
        &self,
        top: usize,
        bottom: usize,
        shift: isize,
        interior_width: usize,
        cap: usize,
    ) -> usize {
        let rows = bottom - top - shift.unsigned_abs();
        let stride = self.orig_a.width as usize * 4;
        let row_a_start = top + shift.max(0) as usize;
        let row_b_start = top + (-shift).max(0) as usize;
        let interior_bytes = interior_width * 4;
        let a = &self.orig_a.bgra;
        let b = &self.orig_b.bgra;
        let mut mismatches = 0usize;

        for y in 0..rows {
            let off_a = (row_a_start + y) * stride;
            let off_b = (row_b_start + y) * stride;
            let mut x = 0;
            while x < interior_bytes {
                let db = a[off_a + x].abs_diff(b[off_b + x]);
                let dg = a[off_a + x + 1].abs_diff(b[off_b + x + 1]);
                let dr = a[off_a + x + 2].abs_diff(b[off_b + x + 2]);
                if db > 16 || dg > 16 || dr > 16 {
                    mismatches += 1;
                    if mismatches >= cap {
                        return mismatches;
                    }
                }
                x += 4;
            }
        }
        mismatches
    }

    fn choose_seam(&self, matched: ShiftMatch) -> usize {
        let shift = matched.shift as usize;
        let rows = matched.bottom.saturating_sub(matched.top).saturating_sub(shift);
        if rows == 0 {
            return matched.top;
        }
        let mut old_cost = vec![0i64; rows];
        let mut new_cost = vec![0i64; rows];

        for row in 0..rows {
            let new_y = matched.top + row;
            let old_y = new_y + shift;
            if new_y == 0 || old_y >= self.height - 1 {
                continue;
            }
            for x in 1..self.width.saturating_sub(1) {
                let old_idx = old_y * self.width + x;
                let new_idx = new_y * self.width + x;
                let old_val = i32::from(self.previous[old_idx]);
                let new_val = i32::from(self.next[new_idx]);
                let diff = (old_val - new_val).abs();
                if diff <= 2 {
                    continue;
                }
                let old_stable = (old_val - i32::from(self.next[old_idx])).abs() <= 1;
                let new_stable = (new_val - i32::from(self.previous[new_idx])).abs() <= 1;
                let old_overlay = old_stable && (!new_stable || self.has_detail(&self.previous, old_idx));
                let new_overlay = new_stable && (!old_stable || self.has_detail(&self.next, new_idx));
                if !old_overlay && !new_overlay {
                    continue;
                }
                let lo = row.saturating_sub(2);
                let hi = (row + 2).min(rows - 1);
                for neighbor in lo..=hi {
                    if old_overlay {
                        old_cost[neighbor] += i64::from(diff);
                    }
                    if new_overlay {
                        new_cost[neighbor] += i64::from(diff);
                    }
                }
            }
        }

        let mut cost: i64 = new_cost.iter().sum();
        let mut best_cost = cost;
        let mut seam = 0usize;
        let mid = rows / 2;
        for boundary in 1..=rows {
            cost += old_cost[boundary - 1] - new_cost[boundary - 1];
            if cost < best_cost
                || (cost == best_cost && boundary.abs_diff(mid) < seam.abs_diff(mid))
            {
                best_cost = cost;
                seam = boundary;
            }
        }
        matched.top + seam
    }

    fn same_row(&self, y: usize) -> bool {
        let start = y * self.width;
        let mut diff = 0usize;
        for x in 0..self.width {
            diff += usize::from(self.previous[start + x].abs_diff(self.next[start + x]));
        }
        diff * 2 < self.width
    }

    fn has_detail(&self, values: &[u8], i: usize) -> bool {
        let v = values[i];
        v.abs_diff(values[i - 1]) > 1
            || v.abs_diff(values[i + 1]) > 1
            || v.abs_diff(values[i - self.width]) > 1
            || v.abs_diff(values[i + self.width]) > 1
    }

    fn correlation(&self, top: usize, shift: isize, rows: usize, row_step: usize) -> f64 {
        let start_a = top + shift.max(0) as usize;
        let start_b = top + (-shift).max(0) as usize;
        let inset = (self.width / 32).max(1);
        let col_step = (self.width / 80).max(1);
        let (mut sum_a, mut sum_b, mut sq_a, mut sq_b, mut cross) = (0i64, 0i64, 0i64, 0i64, 0i64);
        let mut count = 0i64;
        let mut y = 0;
        while y < rows {
            let row_a = (start_a + y) * self.width;
            let row_b = (start_b + y) * self.width;
            let mut x = inset;
            while x < self.width - inset {
                let a = i64::from(self.previous[row_a + x]);
                let b = i64::from(self.next[row_b + x]);
                sum_a += a;
                sum_b += b;
                sq_a += a * a;
                sq_b += b * b;
                cross += a * b;
                count += 1;
                x += col_step;
            }
            y += row_step;
        }
        if count <= 1 {
            return -2.0;
        }
        let c = count as f64;
        let var_a = sq_a as f64 - (sum_a as f64 * sum_a as f64) / c;
        let var_b = sq_b as f64 - (sum_b as f64 * sum_b as f64) / c;
        if var_a <= c || var_b <= c {
            return -2.0;
        }
        (cross as f64 - (sum_a as f64 * sum_b as f64) / c) / (var_a * var_b).sqrt()
    }
}

fn pyramid_correlation(
    a: &[u8],
    b: &[u8],
    pyr_w: usize,
    start_a: usize,
    start_b: usize,
    rows: usize,
    row_step: usize,
) -> f64 {
    let (mut sum_a, mut sum_b, mut sq_a, mut sq_b, mut cross) = (0i64, 0i64, 0i64, 0i64, 0i64);
    let mut count = 0i64;
    let mut y = 0;
    while y < rows {
        let row_a = (start_a + y) * pyr_w;
        let row_b = (start_b + y) * pyr_w;
        for x in 0..pyr_w {
            let va = i64::from(a[row_a + x]);
            let vb = i64::from(b[row_b + x]);
            sum_a += va;
            sum_b += vb;
            sq_a += va * va;
            sq_b += vb * vb;
            cross += va * vb;
            count += 1;
        }
        y += row_step;
    }
    if count <= 1 {
        return -2.0;
    }
    let c = count as f64;
    let var_a = sq_a as f64 - (sum_a as f64 * sum_a as f64) / c;
    let var_b = sq_b as f64 - (sum_b as f64 * sum_b as f64) / c;
    if var_a <= c || var_b <= c {
        return -2.0;
    }
    (cross as f64 - (sum_a as f64 * sum_b as f64) / c) / (var_a * var_b).sqrt()
}

fn grayscale(frame: &Frame, width: usize) -> Vec<u8> {
    let orig_w = frame.width as usize;
    let h = frame.height as usize;
    let mut gray = vec![0u8; width * h];
    for y in 0..h {
        let dst_row = y * width;
        let src_row = y * orig_w;
        for x in 0..width {
            let idx = (src_row + x * orig_w / width) * 4;
            let b = u32::from(frame.bgra[idx]);
            let g = u32::from(frame.bgra[idx + 1]);
            let r = u32::from(frame.bgra[idx + 2]);
            gray[dst_row + x] = ((29 * b + 150 * g + 77 * r) >> 8) as u8;
        }
    }
    gray
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Rect;

    fn page() -> Frame {
        let mut bgra = Vec::new();
        for y in 0..240_u32 {
            for x in 0..240_u32 {
                // High-entropy deterministic texture so NCC has strong unique peaks.
                let hash = x
                    .wrapping_mul(2654435761)
                    .wrapping_add(y.wrapping_mul(2246822519));
                let r = ((hash >> 16) & 0xff) as u8;
                let g = ((hash >> 8) & 0xff) as u8;
                let b = (hash & 0xff) as u8;
                bgra.extend_from_slice(&[b, g, r, 255]);
            }
        }
        Frame {
            x: 0,
            y: 0,
            width: 240,
            height: 240,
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
                    right: left + 120,
                    bottom: top + 120,
                })
                .unwrap()
            };
            let mut stitcher = Stitcher::new(&view(0), horizontal).unwrap();
            assert_eq!(stitcher.append(view(0)), Progress::Unchanged);
            assert_eq!(stitcher.append(view(36)), Progress::Added);
            assert_eq!(stitcher.append(view(18)), Progress::Reversed);
            assert_eq!(stitcher.append(view(72)), Progress::Added);
            let (w, h) = if horizontal { (192, 120) } else { (120, 192) };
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
                    right: 120,
                    bottom: offset + 120,
                })
                .unwrap();
            image.bgra[..12 * 120 * 4].fill(30);
            image.bgra[108 * 120 * 4..].fill(210);
            image
        };
        let mut stitcher = Stitcher::new(&view(0), false).unwrap();
        assert_eq!(stitcher.append(view(30)), Progress::Added);
        let image = stitcher.into_image();
        let mut expected = page
            .crop(Rect {
                left: 0,
                top: 0,
                right: 120,
                bottom: 150,
            })
            .unwrap();
        expected.bgra[..12 * 120 * 4].fill(30);
        expected.bgra[138 * 120 * 4..].fill(210);
        assert_eq!(expected.bgra, image.bgra);
    }

    #[test]
    fn handles_subpixel_jitter_and_moving_scrollbar() {
        let page = page();
        let first = page
            .crop(Rect {
                left: 0,
                top: 0,
                right: 140,
                bottom: 140,
            })
            .unwrap();
        let mut second = page
            .crop(Rect {
                left: 0,
                top: 40,
                right: 140,
                bottom: 180,
            })
            .unwrap();
        // Simulate +/- 2 RGB ClearType subpixel jitter across the entire frame + a moving scrollbar.
        for chunk in second.bgra.chunks_exact_mut(4) {
            chunk[0] = chunk[0].saturating_add(1);
            chunk[1] = chunk[1].saturating_sub(1);
        }
        for y in 20..70 {
            for x in 132..140 {
                let off = (y * 140 + x) * 4;
                second.bgra[off..off + 4].copy_from_slice(&[200, 200, 200, 255]);
            }
        }
        let mut stitcher = Stitcher::new(&first, false).unwrap();
        assert_eq!(stitcher.append(second), Progress::Added);
        assert_eq!(stitcher.length(), 180);
    }

    #[test]
    fn rejects_unrelated_and_ambiguous_frames() {
        let mut stitcher = Stitcher::new(&page(), false).unwrap();
        let mut other = page();
        other.bgra.fill(88);
        assert_eq!(stitcher.append(other), Progress::Mismatch);

        // Strictly periodic horizontal stripes have multiple equally valid shifts.
        let stripe = |offset: u32| {
            let mut bgra = Vec::with_capacity(120 * 120 * 4);
            for y in 0..120_u32 {
                let v = if ((y + offset) % 16) < 8 { 40 } else { 220 };
                for _x in 0..120 {
                    bgra.extend_from_slice(&[v, v, v, 255]);
                }
            }
            Frame {
                x: 0,
                y: 0,
                width: 120,
                height: 120,
                bgra,
            }
        };
        let mut periodic = Stitcher::new(&stripe(0), false).unwrap();
        assert_eq!(periodic.append(stripe(4)), Progress::Mismatch);
    }

    #[test]
    fn size_limit_keeps_the_last_matching_frame() {
        let page = page();
        let first = page
            .crop(Rect {
                left: 0,
                top: 0,
                right: 120,
                bottom: 120,
            })
            .unwrap();
        let next = page
            .crop(Rect {
                left: 0,
                top: 30,
                right: 120,
                bottom: 150,
            })
            .unwrap();
        let mut stitcher = Stitcher::new(&first, false).unwrap();
        stitcher.body.height = (MAX_PIXELS / 120) as u32;
        assert_eq!(stitcher.append(next.clone()), Progress::Limit);
        assert_eq!(stitcher.body.bgra, first.bgra);
        stitcher.body.height = 120;
        assert_eq!(stitcher.append(next), Progress::Added);
    }

    #[test]
    fn viewport_preserves_fixed_sidebar_and_renders_upright_preview() {
        let page = page();
        // Vertical capture with a 30px fixed left sidebar and 100px scrolling body.
        let view = |offset| {
            let mut f = page
                .crop(Rect {
                    left: 0,
                    top: offset,
                    right: 130,
                    bottom: offset + 120,
                })
                .unwrap();
            for y in 0..120 {
                for x in 0..30 {
                    let off = (y * 130 + x) * 4;
                    f.bgra[off..off + 4].copy_from_slice(&[50, 60, 70, 255]);
                }
            }
            f
        };
        let mut stitcher = Stitcher::new(&view(0), false).unwrap();
        stitcher
            .set_viewport(Rect {
                left: 30,
                top: 0,
                right: 130,
                bottom: 120,
            })
            .unwrap();
        assert_eq!(stitcher.append(view(36)), Progress::Added);
        let preview = stitcher.preview_sample(65, 100);
        assert!(preview.width <= 65 && preview.height <= 100);
        let final_img = stitcher.into_image();
        assert_eq!((final_img.width, final_img.height), (130, 156));
        // Top of fixed sidebar retained once; region below first-frame sidebar is clean white.
        assert_eq!(&final_img.bgra[0..4], &[50, 60, 70, 255]);
        let below_sidebar = (140 * 130 + 10) * 4;
        assert_eq!(&final_img.bgra[below_sidebar..below_sidebar + 4], &[255, 255, 255, 255]);
    }
}
