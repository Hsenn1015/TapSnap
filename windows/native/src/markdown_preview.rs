use std::fmt::Write;
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.encode_utf16() {
        match c {
            92 | 123 | 125 => {
                out.push('\\');
                out.push(char::from_u32(c as u32).unwrap());
            }
            9 => out.push_str(r"\tab "),
            32..=126 => out.push(c as u8 as char),
            _ => write!(out, r"\u{}?", c as i16).unwrap(),
        }
    }
    out
}
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut text = text;
    while !text.is_empty() {
        let next = [
            ("**", r"\b "),
            ("__", r"\b "),
            ("`", r"\f1 "),
            ("*", r"\i "),
        ]
        .iter()
        .filter_map(|(token, format)| text.find(token).map(|i| (i, *token, *format)))
        .min_by_key(|(at, delim, _)| (*at, std::cmp::Reverse(delim.len())));
        let Some((at, token, format)) = next else {
            out += &escape(text);
            break;
        };
        out += &escape(&text[..at]);
        text = &text[at + token.len()..];
        if let Some(end) = text.find(token) {
            out.push('{');
            out += format;
            out += &escape(&text[..end]);
            out.push('}');
            text = &text[end + token.len()..];
        } else {
            out += &escape(token);
        }
    }
    out
}
fn cells(line: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut cell = String::new();
    let mut slash = false;
    for c in line
        .trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .chars()
    {
        if slash {
            cell.push(c);
            slash = false
        } else if c == '\\' {
            slash = true
        } else if c == '|' {
            result.push(cell.trim().to_owned());
            cell.clear()
        } else {
            cell.push(c)
        }
    }
    result.push(cell.trim().into());
    result
}
pub(crate) fn render(source: &str) -> String {
    let mut r = String::from(
        r"{\rtf1\ansi\deff0\uc1{\fonttbl{\f0 Segoe UI;}{\f1 Consolas;}}{\colortbl;\red52\green94\blue128;}\f0\fs22 ",
    );
    let lines: Vec<_> = source.lines().collect();
    let mut code = false;
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let trim = l.trim_start();
        i += 1;
        if trim.starts_with("```") || trim.starts_with("~~~") {
            code = !code;
            continue;
        }
        if code {
            r += r"{\pard\li200\f1 ";
            r += &escape(l);
            r += r"\par}";
            continue;
        }
        if trim.contains('|')
            && i < lines.len()
            && lines[i].contains('|')
            && cells(lines[i]).iter().all(|c| {
                c.trim_matches(':').len() >= 3 && c.trim_matches(':').chars().all(|ch| ch == '-')
            })
        {
            let first = cells(trim);
            let n = first.len().max(1).min(32);
            let mut rows = vec![first];
            i += 1;
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                rows.push(cells(lines[i]));
                i += 1
            }
            for (idx, row) in rows.into_iter().enumerate() {
                r += r"\trowd\trgaph40 ";
                for j in 1..=n {
                    write!(r, r"\cellx{} ", j * 5500 / n).unwrap()
                }
                r += r"\pard\intbl ";
                for j in 0..n {
                    if idx == 0 {
                        r += r"{\b "
                    }
                    r += &inline(row.get(j).map(String::as_str).unwrap_or(""));
                    if idx == 0 {
                        r.push('}')
                    }
                    r += r"\cell ";
                }
                r += r"\row\pard ";
            }
            continue;
        }
        let hashes = trim.bytes().take_while(|c| *c == b'#').count();
        r += r"{\pard ";
        if (1..=6).contains(&hashes) && trim[hashes..].starts_with(' ') {
            write!(r, r"\sb100\sa60\b\fs{} ", 38 - (hashes - 1) * 3).unwrap();
            r += &inline(trim[hashes..].trim_start())
        } else if let Some(t) = trim.strip_prefix("> ") {
            r += r"\li300\cf1\i ";
            r += &inline(t)
        } else if let Some(t) = trim
            .strip_prefix("- ")
            .or_else(|| trim.strip_prefix("* "))
            .or_else(|| trim.strip_prefix("+ "))
        {
            r += r"\li240\fi-180\bullet\tab ";
            r += &inline(t)
        } else {
            r += &inline(l)
        }
        r += r"\par}";
    }
    r.push('}');
    r.push('\0');
    r
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headings_tables_and_untrusted_rtf_are_rendered_as_text() {
        let result = render(
            "# 标题\n| 名称 | 数量 |\n| --- | --- |\n| 演示 | 2 |\n**粗体**\n{\\object injected}",
        );
        assert!(result.contains(r"\b\fs38 "));
        assert!(result.contains(r"\trowd"));
        assert!(result.contains(r"\u"));
        assert!(result.contains(r"\{\\object injected\}"));
    }
}
