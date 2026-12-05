use crate::pixels::Frame;

pub fn luminance(frame: &Frame) -> Vec<u8> {
    frame
        .bgra
        .chunks_exact(4)
        .map(|p| ((u32::from(p[2]) * 77 + u32::from(p[1]) * 150 + u32::from(p[0]) * 29) >> 8) as u8)
        .collect()
}

pub struct Grid {
    rows: Vec<usize>,
    columns: Vec<usize>,
}

impl Grid {
    pub fn detect(frame: &Frame) -> Option<Self> {
        let (width, height) = (frame.width as usize, frame.height as usize);
        if width <= 32
            || height <= 32
            || Frame::byte_len(frame.width, frame.height)? != frame.bgra.len()
        {
            return None;
        }
        let gray = luminance(frame);
        let mut histogram = [0usize; 256];
        for &v in &gray {
            histogram[v as usize] += 1;
        }
        let total: usize = histogram
            .iter()
            .enumerate()
            .map(|(tone, count)| tone * count)
            .sum();
        let mut split = 128;
        let (mut count, mut sum, mut best) = (0, 0, -1.0);
        for (tone, &n) in histogram.iter().enumerate() {
            count += n;
            sum += tone * n;
            let remaining = gray.len() - count;
            if remaining == 0 {
                break;
            }
            if count == 0 {
                continue;
            }
            let delta = sum as f64 / count as f64 - (total - sum) as f64 / remaining as f64;
            let variance = count as f64 * remaining as f64 * delta * delta;
            if variance > best {
                best = variance;
                split = tone;
            }
        }
        let inverted = histogram[..=split].iter().sum::<usize>() > gray.len() / 2;
        let lines = |horizontal: bool| {
            let (outer, inner) = if horizontal {
                (height, width)
            } else {
                (width, height)
            };
            let mut found = Vec::new();
            for pos in 0..outer {
                if found.last().is_some_and(|prev| pos - prev <= 3) {
                    continue;
                }
                let mut run = 0;
                for step in 0..inner {
                    let index = if horizontal {
                        pos * width + step
                    } else {
                        step * width + pos
                    };
                    if (gray[index] as usize <= split) == inverted {
                        run = 0;
                    } else {
                        run += 1;
                    }
                    if run >= inner * 2 / 5 {
                        found.push(pos);
                        break;
                    }
                }
            }
            found
        };
        let (rows, columns) = (lines(true), lines(false));
        (rows.len() >= 2 && columns.len() >= 2).then_some(Self { rows, columns })
    }

    pub fn bounds(&self) -> crate::pixels::Rect {
        crate::pixels::Rect {
            left: self.columns[0] as i32,
            top: self.rows[0] as i32,
            right: *self.columns.last().unwrap() as i32,
            bottom: *self.rows.last().unwrap() as i32,
        }
    }

    pub fn cells(&self, words: impl Iterator<Item = (i32, i32, String)>) -> Vec<Vec<String>> {
        let mut cells = vec![vec![String::new(); self.columns.len() - 1]; self.rows.len() - 1];
        let cell = |x: i32, edges: &[usize]| {
            let x = usize::try_from(x).ok()?;
            edges
                .windows(2)
                .position(|pair| pair[0] <= x && x < pair[1])
        };
        for (x, y, text) in words {
            if let (Some(row), Some(col)) = (cell(y, &self.rows), cell(x, &self.columns)) {
                let value = &mut cells[row][col];
                if !value.is_empty() {
                    value.push(' ');
                }
                value.push_str(&text);
            }
        }
        cells
    }

    pub fn csv(&self, words: impl Iterator<Item = (i32, i32, String)>) -> String {
        self.cells(words)
            .into_iter()
            .map(|row| row.into_iter().map(csv_field).collect::<Vec<_>>().join(","))
            .collect::<Vec<_>>()
            .join("\r\n")
    }
}

fn csv_field(mut value: String) -> String {
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        value.insert(0, '\'');
    }
    if value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dark_and_light_tables_match_and_preserve_spreadsheet_literals() {
        for white in [true, false] {
            let mut frame = Frame {
                x: 0,
                y: 0,
                width: 80,
                height: 60,
                bgra: Vec::new(),
            };
            for y in 0..60 {
                for x in 0..80 {
                    let line = [2, 40, 77].contains(&x) || [2, 28, 57].contains(&y);
                    let v = if line == white { 0 } else { 255 };
                    frame.bgra.extend([v, v, v, 255]);
                }
            }
            let grid = Grid::detect(&frame).unwrap();
            assert_eq!(
                grid.csv([(5, 5, "=1".into()), (50, 35, "a,b".into())].into_iter()),
                "'=1,\r\n,\"a,b\""
            );
        }
    }
}
