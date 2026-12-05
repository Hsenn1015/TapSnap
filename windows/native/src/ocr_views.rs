use crate::{pixels::Frame, privacy::document::Source, table::Grid};
#[path = "markdown_preview.rs"]
pub(crate) mod markdown;
pub(super) struct Views {
    pub(super) frame: Frame,
    pub(super) rows: Vec<(String, crate::pixels::Rect)>,
    pub(super) selected: Option<usize>,
    pub(super) zoom: bool,
    pub(super) text: [String; 3],
    pub(super) index: usize,
}
fn join_lines(previous: &str, next: &str) -> &'static str {
    if previous
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && next
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        " "
    } else {
        ""
    }
}
pub(super) fn format(frame: Frame, lines: &[Source]) -> Views {
    let by_line = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\r\n");
    let mut paragraphs = String::new();
    let mut prev = None::<&Source>;
    for line in lines {
        if let Some(p) = prev {
            let h = (p.bounds.bottom - p.bounds.top)
                .max(line.bounds.bottom - line.bounds.top)
                .max(1);
            let gap = line.bounds.top - p.bounds.bottom;
            let aligned = (line.bounds.left - p.bounds.left).abs() <= h * 2;
            if (!aligned || gap > h || gap < -h / 2)
                || p.text
                    .trim_end()
                    .ends_with(['。', '！', '？', '.', '!', '?'])
            {
                paragraphs.push_str("\r\n\r\n")
            } else {
                paragraphs.push_str(join_lines(&p.text, &line.text))
            }
        }
        paragraphs.push_str(&line.text);
        prev = Some(line);
    }
    let literal = by_line
        .lines()
        .any(|l| l.trim_start().starts_with(['#', '|', '>', '-', '*', '`']));
    let mut markdown = if literal {
        by_line.clone()
    } else {
        paragraphs.clone()
    };
    let has_pipe = by_line
        .lines()
        .any(|l| l.contains('|') && l.contains("---"));
    if !has_pipe {
        if let Some(grid) = Grid::detect(&frame) {
            let bounds = grid.bounds();
            let inside = |x: i32, y: i32| {
                x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom
            };
            let partial = lines.iter().any(|l| {
                l.words.iter().any(|w| inside(w.0, w.1))
                    && l.words.iter().any(|w| !inside(w.0, w.1))
            });
            if !partial {
                let cells = grid.cells(lines.iter().flat_map(|l| l.words.iter().cloned()));
                if cells.iter().flatten().any(|s| !s.is_empty()) {
                    let mut out = Vec::new();
                    let mut emitted = false;
                    for line in lines {
                        if line.words.iter().any(|w| inside(w.0, w.1)) {
                            if !emitted {
                                for (i, row) in cells.iter().enumerate() {
                                    let values = row
                                        .iter()
                                        .map(|s| {
                                            s.replace('\\', "\\\\")
                                                .replace('|', "\\|")
                                                .replace(['\r', '\n'], " ")
                                        })
                                        .collect::<Vec<_>>();
                                    out.push(format!("| {} |", values.join(" | ")));
                                    if i == 0 {
                                        out.push(format!(
                                            "| {} |",
                                            vec!["---"; row.len()].join(" | ")
                                        ))
                                    }
                                }
                                emitted = true;
                            }
                        } else {
                            out.push(line.text.clone())
                        }
                    }
                    markdown = out.join("\r\n");
                }
            }
        }
    }
    Views {
        frame,
        rows: lines.iter().map(|l| (l.text.clone(), l.bounds)).collect(),
        selected: None,
        zoom: false,
        text: [paragraphs, by_line, markdown],
        index: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Rect;
    #[test]
    fn markdown_keeps_title_and_cells_in_their_columns() {
        let mut f = Frame {
            x: 0,
            y: 0,
            width: 130,
            height: 100,
            bgra: vec![255; 130 * 100 * 4],
        };
        for y in 21..=94 {
            for x in 5..=124 {
                if [5, 64, 124].contains(&x) || [21, 56, 94].contains(&y) {
                    let off = (y * 130 + x) * 4;
                    f.bgra[off..off + 3].fill(0)
                }
            }
        }
        let l = |txt: &str, x: i32, y: i32| Source {
            text: txt.into(),
            bounds: Rect {
                left: x - 3,
                top: y - 4,
                right: x + 3,
                bottom: y + 4,
            },
            words: vec![(x, y, txt.into())],
            word_bounds: vec![],
        };
        let doc = format(
            f,
            &[
                l("# 清单", 12, 8),
                l("名称", 28, 33),
                l("数量", 88, 34),
                l("合计", 28, 72),
                l("3", 88, 74),
            ],
        );
        assert_eq!(
            doc.text[2],
            "# 清单\r\n| 名称 | 数量 |\r\n| --- | --- |\r\n| 合计 | 3 |"
        );
    }
}
