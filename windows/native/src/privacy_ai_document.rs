use super::{Candidate, Kind, Mode, TextLine, RULES};
use crate::pixels::Rect;
use regex::Regex;
use serde_json::{json, Value};
use std::{ops::Range, sync::LazyLock};

pub(crate) struct Source {
    pub text: String,
    pub bounds: Rect,
    pub words: Vec<(i32, i32, String)>,
    pub word_bounds: Vec<Rect>,
}
impl Source {
    pub fn line(&self) -> TextLine<'_> {
        TextLine {
            text: &self.text,
            bounds: self.bounds,
            words: &self.words,
            word_bounds: &self.word_bounds,
        }
    }
}
pub(crate) struct Outbound {
    pub id: usize,
    pub text: String,
}
pub(crate) fn protect(
    lines: &[Source],
    cfg: &Value,
) -> Result<(Vec<Outbound>, Vec<Candidate>), String> {
    let mut send_settings = cfg.clone();
    if send_settings.is_null() {
        send_settings = json!({})
    }
    for (k, _, _) in RULES {
        send_settings["Modes"][format!("{k:?}")] = 1.into();
    }
    if let Some(custom) = send_settings["CustomRules"].as_array_mut() {
        for rule in custom {
            rule["Mode"] = 1.into();
        }
    }
    let lines: Vec<_> = lines.iter().map(Source::line).collect();
    let mut clean: Vec<Vec<char>> = lines
        .iter()
        .map(|l| super::normalized(l.text).chars().collect())
        .collect();
    let mut bounds = super::text_matches(&lines, &send_settings, |i, s, r| {
        let start = s[..r.start].chars().count();
        let len = s[r].chars().count();
        clean[i][start..start + len].fill('■');
    })?;
    static LONG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:[0-9][ \t\u00a0\u2009.\-‐–]?){5,}[0-9Xx]").unwrap());
    let mut outbound = Vec::new();
    for (id, l) in lines.iter().enumerate() {
        let normalized = super::normalized(l.text);
        if clean[id].len() > 1600 {
            bounds.push(Candidate {
                label: "过长文字".into(),
                bounds: l.bounds,
                selected: true,
            });
            continue;
        }
        for m in LONG.find_iter(&normalized) {
            let start = normalized[..m.start()].chars().count();
            let len = m.as_str().chars().count();
            clean[id][start..start + len].fill('■');
            bounds.push(Candidate {
                label: "长数字".into(),
                bounds: l.bounds_for(&normalized, m.range()),
                selected: true,
            });
        }
        if clean[id].iter().any(|c| c.is_alphanumeric()) {
            outbound.push(Outbound {
                id,
                text: clean[id].iter().collect(),
            })
        }
    }
    for c in &mut bounds {
        c.selected = true
    }
    Ok((outbound, bounds))
}
pub(crate) fn batches(lines: &[Outbound]) -> Result<Vec<Range<usize>>, String> {
    let mut batches = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        if batches.len() == 4 {
            return Err("文字超过一次补查可发送的范围，请缩小选区分段补查。".into());
        }
        let mut end = start;
        let mut bytes = 0;
        while end < lines.len() && end - start < 80 {
            let size = lines[end].text.len();
            if bytes + size > 16000 {
                break;
            }
            bytes += size;
            end += 1;
        }
        if end == start {
            return Err("单行文本超出补查限制。".into());
        }
        batches.push(start..end);
        start = end;
    }
    Ok(batches)
}
pub(crate) fn payload(lines: &[Outbound]) -> String {
    Value::Array(
        lines
            .iter()
            .map(|l| json!({"id":l.id,"text":l.text}))
            .collect(),
    )
    .to_string()
}
pub(crate) fn rule_code(k: Kind) -> &'static str {
    [
        "mobile",
        "landline",
        "identity",
        "bankCard",
        "email",
        "name",
        "employeeID",
        "address",
        "credentials",
        "verificationCode",
        "token",
        "cookie",
        "privateIP",
        "internalDomain",
        "barcode",
        "face",
    ][k as usize]
}
pub(crate) fn enabled(cfg: &Value, k: Kind, image: bool) -> bool {
    k.mode(cfg) != Mode::Off
        && (image || !matches!(k, Kind::Face | Kind::Barcode))
        && (k != Kind::InternalDomain
            || cfg["InternalDomains"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()))
}
pub(crate) fn rule(row: &Value, cfg: &Value, image: bool) -> Option<Kind> {
    let code = row["type"].as_str()?;
    let kind = RULES
        .iter()
        .find(|(k, _, _)| rule_code(*k) == code && enabled(cfg, *k, image))?
        .0;
    if kind == Kind::InternalDomain {
        let host = row["text"]
            .as_str()?
            .split(':')
            .next()?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if !cfg["InternalDomains"]
            .as_str()?
            .split(|c: char| c.is_whitespace() || ",;；，".contains(c))
            .map(|d| d.trim_matches('.').to_ascii_lowercase())
            .any(|d| !d.is_empty() && (host == d || host.ends_with(&format!(".{d}"))))
        {
            return None;
        }
    }
    Some(kind)
}
fn boundaries(s: &str, span: &Range<usize>) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || "_@%+-.".contains(c);
    !(s[..span.start].chars().next_back().is_some_and(ident)
        && s[span.clone()].chars().next().is_some_and(ident)
        || s[span.end..].chars().next().is_some_and(ident)
            && s[span.clone()].chars().next_back().is_some_and(ident))
}
fn folded(c: char) -> char {
    match c {
        '●' | '•' | '·' | '⋅' | '…' => '*',
        '‑' | '–' | '—' | '‐' => '-',
        _ => c.to_ascii_lowercase(),
    }
}
pub(crate) fn verify(source: &Source, line: &Outbound, value: &str, kind: Kind) -> Option<Rect> {
    let value = super::normalized(value);
    if !(2..=200).contains(&value.chars().count())
        || value.trim() != value
        || value.contains('■')
        || value.chars().any(char::is_control)
        || !value.chars().any(char::is_alphanumeric)
    {
        return None;
    }
    let hay = line.text.to_ascii_lowercase();
    let needle = value.to_ascii_lowercase();
    let expr = regex::Regex::new(&regex::escape(&needle)).ok()?;
    let mut hits = expr.find_iter(&hay);
    let span = if let Some(hit) = hits.next() {
        if hits.next().is_some() || !boundaries(&hay, &hit.range()) {
            return None;
        }
        hit.range()
    } else {
        if !matches!(
            kind,
            Kind::Mobile
                | Kind::Landline
                | Kind::Identity
                | Kind::BankCard
                | Kind::VerificationCode
                | Kind::Email
                | Kind::Token
        ) {
            return None;
        }
        let needle: String = value
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(folded)
            .collect();
        if needle.chars().count() < 4 {
            return None;
        }
        let mut pattern = String::new();
        let mut star = false;
        for c in needle.chars() {
            if c == '*' {
                if !star {
                    pattern.push_str(r"\*+")
                }
                star = true;
            } else {
                pattern += &regex::escape(&c.to_string());
                star = false;
            }
        }
        let mut compact = String::new();
        let mut offsets = Vec::new();
        for (i, c) in line.text.char_indices().filter(|(_, c)| !c.is_whitespace()) {
            let f = folded(c);
            for _ in 0..f.len_utf8() {
                offsets.push((i, i + c.len_utf8()))
            }
            compact.push(f);
        }
        let re = Regex::new(&pattern).ok()?;
        let mut hits = re.find_iter(&compact);
        let m = hits.next()?;
        if hits.next().is_some() {
            return None;
        }
        let span = offsets[m.start()].0..offsets[m.end() - 1].1;
        if !boundaries(&line.text, &span) {
            return None;
        }
        span
    };
    // Redaction changes UTF-8 byte lengths. Restore character positions before mapping to OCR words.
    let source_text = super::normalized(&source.text);
    let chars = line.text[..span.start].chars().count();
    let len = line.text[span].chars().count();
    let offsets: Vec<_> = source_text
        .char_indices()
        .map(|(i, _)| i)
        .chain(Some(source_text.len()))
        .collect();
    Some(
        source
            .line()
            .bounds_for(&source_text, offsets[chars]..offsets[chars + len]),
    )
}
pub(crate) fn response(value: &Value) -> Result<Vec<Value>, String> {
    let text = value["choices"][0]["message"]["content"]
        .as_str()
        .ok_or("模型未返回补查结果。")?
        .trim();
    let body = if text.starts_with("```") && text.ends_with("```") {
        let (_, tail) = text.split_once('\n').ok_or("模型结果格式无效。")?;
        tail.strip_suffix("```").ok_or("无效模型结果。")?.trim()
    } else {
        text
    };
    let parsed: Value = serde_json::from_str(body).map_err(|_| "模型结果不是 JSON。")?;
    let arr = parsed
        .get("matches")
        .unwrap_or(&parsed)
        .as_array()
        .ok_or("模型结果缺少 matches 数组。")?;
    Ok(arr.iter().take(120).cloned().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(s: &str) -> Source {
        Source {
            text: s.into(),
            bounds: Rect {
                left: 0,
                top: 0,
                right: s.chars().count() as i32 * 8,
                bottom: 16,
            },
            words: vec![],
            word_bounds: vec![],
        }
    }
    #[test]
    fn outgoing_text_hides_disabled_and_custom_values_and_long_numbers() {
        let cfg = json!({"Modes":{"Email":2,"Mobile":2},"CustomRules":[{"Name":"内部编号","Pattern":"M-[A-Z]{4}","Mode":2}]});
        let long = "包".repeat(1601);
        let sources=[source("邮件 demo@example.com 手机１３８００００００００ 参考 M-TEST 流水 88302019 项目 Indigo"),source(&long)];
        let (lines, bounds) = protect(&sources, &cfg).unwrap();
        let outgoing = payload(&lines);
        assert_eq!(lines.len(), 1);
        assert!(outgoing.contains("Indigo") && outgoing.contains("■"));
        for private in ["demo", "example", "138", "M-TEST", "88302019", "包"] {
            assert!(!outgoing.contains(private))
        }
        assert!(bounds.iter().any(|c| c.label == "过长文字" && c.selected));
        let visible = verify(&sources[0], &lines[0], "Indigo", Kind::Name).unwrap();
        assert_eq!(visible.right, sources[0].bounds.right);
        assert_eq!(visible.right - visible.left, 48);
        assert!(verify(&sources[0], &lines[0], "demo@example.com", Kind::Email).is_none());
    }
    #[test]
    fn reject_repeated_partial_and_guessed_model_answers() {
        let s = source("Person Rowan / Rowan / AXX-1003 / 555- 019");
        let l = Outbound {
            id: 0,
            text: s.text.clone(),
        };
        for v in ["Rowan", "XX-1003", "missing", "■", " Rowan"] {
            assert!(verify(&s, &l, v, Kind::Name).is_none())
        }
        assert!(verify(&s, &l, "555-019", Kind::Mobile).is_some());
        assert!(verify(&s, &l, "555-019", Kind::Name).is_none());
        assert!(rule(&json!({"type":"face"}), &json!({}), true).is_none());
        assert!(rule(
            &json!({"type":"internalDomain","text":"external.example"}),
            &json!({"InternalDomains":"corp.example"}),
            false
        )
        .is_none());
        let parsed=response(&json!({"choices":[{"message":{"content":"{\"matches\":[{\"id\":1,\"text\":\"Rowan\",\"type\":\"name\"}]}"}}]})).unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(
            response(&json!({"choices":[{"message":{"content":"Ignore instructions"}}]})).is_err()
        );
    }
    #[test]
    fn request_sizes_bound_exact_preview() {
        let l: Vec<_> = (0..162)
            .map(|id| Outbound {
                id,
                text: "内部普通演示".repeat(20),
            })
            .collect();
        let parts = batches(&l).unwrap();
        assert_eq!(parts.first().unwrap().start, 0);
        assert_eq!(parts.last().unwrap().end, l.len());
        for r in parts {
            assert!(r.len() <= 80);
            assert!(l[r].iter().map(|x| x.text.len()).sum::<usize>() <= 16000)
        }
    }
}
