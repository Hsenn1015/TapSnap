/// Structured OCR line with bounding box and token-level word boxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrLine {
    pub text: String,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub words: Vec<(String, u32, u32, u32, u32)>,
}

impl OcrLine {
    pub fn new(text: String, left: u32, top: u32, right: u32, bottom: u32) -> Self {
        let words = split_words(&text, left, top, right, bottom);
        Self {
            text,
            left,
            top,
            right,
            bottom,
            words,
        }
    }

    fn height(&self) -> u32 {
        self.bottom.saturating_sub(self.top).max(1)
    }

    fn center_y(&self) -> f64 {
        f64::from(self.top) + f64::from(self.height()) * 0.5
    }
}

/// Estimates the proportional visual width of a Unicode scalar in typical CJK/Latin UI fonts.
fn char_visual_weight(c: char) -> f64 {
    if c.is_whitespace() {
        return 0.55;
    }
    if matches!(
        c,
        'i' | 'l' | 'I' | '1' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' | 'j' | 't' | 'f' | 'r'
    ) {
        return 0.58;
    }
    if matches!(c, 'W' | 'M' | 'm' | 'w' | '@' | '%' | '#' | '&') {
        return 1.25;
    }
    if c.is_ascii_uppercase() {
        return 1.12;
    }
    if c.is_ascii() {
        return 0.96;
    }
    // CJK Unified Ideographs, Fullwidth forms, Kana, Hangul, CJK punctuation.
    let cp = c as u32;
    if (0x2E80..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE30..=0xFE6F).contains(&cp)
        || (0xFF00..=0xFF60).contains(&cp)
        || (0x20000..=0x2FA1F).contains(&cp)
    {
        return 2.0;
    }
    1.15
}

fn is_cjk(c: char) -> bool {
    let cp = c as u32;
    (0x2E80..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2FA1F).contains(&cp)
}

/// Splits a recognized line into granular word/token boxes using proportional visual
/// character widths. Preserves CJK characters individually and groups contiguous
/// Latin/digit/identifier runs, giving both Privacy Redaction and Table CSV accurate
/// horizontal alignment even on mixed Chinese + English + numbers lines.
pub fn split_words(
    text: &str,
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
) -> Vec<(String, u32, u32, u32, u32)> {
    if text.trim().is_empty() || right <= left || bottom <= top {
        return Vec::new();
    }
    let chars: Vec<(char, f64)> = text.chars().map(|c| (c, char_visual_weight(c))).collect();
    let total_weight: f64 = chars.iter().map(|(_, w)| *w).sum();
    if total_weight <= 0.0 {
        return vec![(text.trim().to_owned(), left, top, right, bottom)];
    }

    let width = f64::from(right - left);
    let mut result = Vec::new();
    let mut acc = 0.0_f64;
    let mut i = 0;

    while i < chars.len() {
        let (ch, w) = chars[i];
        if ch.is_whitespace() {
            acc += w;
            i += 1;
            continue;
        }

        let start_w = acc;
        let mut token = String::new();
        if is_cjk(ch) {
            token.push(ch);
            acc += w;
            i += 1;
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '+' | '@' | '.' | '/' | ':') {
            while i < chars.len() {
                let (c2, w2) = chars[i];
                if c2.is_whitespace() || is_cjk(c2) {
                    break;
                }
                if !(c2.is_ascii_alphanumeric()
                    || matches!(c2, '_' | '-' | '+' | '@' | '.' | '/' | ':'))
                {
                    break;
                }
                token.push(c2);
                acc += w2;
                i += 1;
            }
        } else {
            token.push(ch);
            acc += w;
            i += 1;
        }

        let end_w = acc;
        let wl = left + ((start_w / total_weight) * width).floor() as u32;
        let wr = (left + ((end_w / total_weight) * width).ceil() as u32)
            .max(wl.saturating_add(1))
            .min(right);
        let wl = wl.min(wr.saturating_sub(1));
        if !token.is_empty() && wr > wl {
            result.push((token, wl, top, wr, bottom));
        }
    }

    if result.is_empty() {
        result.push((text.trim().to_owned(), left, top, right, bottom));
    }
    result
}

fn iou(a: &OcrLine, b: &OcrLine) -> f64 {
    let ix1 = a.left.max(b.left);
    let iy1 = a.top.max(b.top);
    let ix2 = a.right.min(b.right);
    let iy2 = a.bottom.min(b.bottom);
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let inter = f64::from(ix2 - ix1) * f64::from(iy2 - iy1);
    let area_a = f64::from(a.right - a.left) * f64::from(a.bottom - a.top);
    let area_b = f64::from(b.right - b.left) * f64::from(b.bottom - b.top);
    let union = area_a + area_b - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// Deduplicates overlapping tile boxes and clusters detections into visual rows so
/// two segments on the same row are always ordered left-to-right even when their `top`
/// coordinates differ by a few pixels.
pub fn order_and_dedup_lines(mut lines: Vec<OcrLine>) -> Vec<OcrLine> {
    // 1. Deduplicate near-identical boxes across overlapping tiles.
    let mut unique: Vec<OcrLine> = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        let duplicate = unique.iter().any(|existing| {
            iou(existing, &line) > 0.65 && existing.text.trim() == line.text.trim()
        });
        if !duplicate {
            unique.push(line);
        }
    }

    // 2. Sort roughly top-to-bottom by vertical center, then greedily group into visual rows.
    unique.sort_by(|a, b| {
        a.center_y()
            .total_cmp(&b.center_y())
            .then_with(|| a.left.cmp(&b.left))
    });

    struct Row {
        top: u32,
        bottom: u32,
        center_sum: f64,
        items: Vec<OcrLine>,
    }

    let mut rows: Vec<Row> = Vec::new();
    for item in unique {
        let cy = item.center_y();
        let h = item.height();
        let matched = rows.iter_mut().find(|row| {
            let row_h = row.bottom.saturating_sub(row.top).max(1);
            let min_h = h.min(row_h) as f64;
            let overlap = item.bottom.min(row.bottom).saturating_sub(item.top.max(row.top)) as f64;
            let row_cy = row.center_sum / row.items.len() as f64;
            overlap >= min_h * 0.45 || (cy - row_cy).abs() <= min_h * 0.45
        });

        if let Some(row) = matched {
            row.top = row.top.min(item.top);
            row.bottom = row.bottom.max(item.bottom);
            row.center_sum += cy;
            row.items.push(item);
        } else {
            rows.push(Row {
                top: item.top,
                bottom: item.bottom,
                center_sum: cy,
                items: vec![item],
            });
        }
    }

    rows.sort_by(|a, b| {
        let ay = a.center_sum / a.items.len() as f64;
        let by = b.center_sum / b.items.len() as f64;
        ay.total_cmp(&by)
    });

    let mut ordered = Vec::new();
    for mut row in rows {
        row.items.sort_by_key(|item| item.left);
        ordered.extend(row.items);
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_same_visual_row_even_when_right_box_is_higher() {
        let left = OcrLine::new("左侧字段".into(), 10, 12, 100, 32);
        let right = OcrLine::new("右侧数值".into(), 220, 10, 310, 30);
        let below = OcrLine::new("第二行".into(), 10, 48, 80, 68);
        let ordered = order_and_dedup_lines(vec![below, right, left]);
        let texts: Vec<&str> = ordered.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, vec!["左侧字段", "右侧数值", "第二行"]);
    }

    #[test]
    fn splits_mixed_cjk_and_phone_proportionally() {
        let line = OcrLine::new("手机号: 13812345678（张三）".into(), 0, 0, 260, 24);
        let phone = line
            .words
            .iter()
            .find(|(w, ..)| w == "13812345678")
            .expect("phone token");
        // "手机号:" occupies ~6.6 visual units out of ~24.8 total -> starts near x=69
        assert!(phone.1 >= 55 && phone.1 <= 90, "phone left={}", phone.1);
        assert!(phone.3 >= 160 && phone.3 <= 205, "phone right={}", phone.3);
    }

    #[test]
    fn splits_multi_column_row_into_distinct_word_centers() {
        let line = OcrLine::new("Alice   12345   Beijing".into(), 0, 0, 300, 24);
        assert_eq!(line.words.len(), 3);
        assert_eq!(line.words[0].0, "Alice");
        assert_eq!(line.words[1].0, "12345");
        assert_eq!(line.words[2].0, "Beijing");
        assert!(line.words[0].3 < line.words[1].1);
        assert!(line.words[1].3 < line.words[2].1);
    }
}
