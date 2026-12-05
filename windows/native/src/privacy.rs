use crate::pixels::{Frame, Rect};
use fancy_regex::Regex;
use serde_json::Value;
use std::{net::IpAddr, ops::Range};

#[cfg(windows)]
#[path = "privacy_ai.rs"]
pub(crate) mod ai;
#[path = "privacy_ai_document.rs"]
pub(crate) mod document;
#[path = "privacy_patterns.rs"]
mod patterns;
#[cfg(windows)]
#[path = "privacy_visual.rs"]
pub(crate) mod visual;
pub(crate) use patterns::RULES;
use patterns::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mobile,
    Landline,
    Identity,
    BankCard,
    Email,
    Name,
    EmployeeId,
    Address,
    Credentials,
    VerificationCode,
    Token,
    Cookie,
    PrivateIp,
    InternalDomain,
    Barcode,
    Face,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Automatic,
    Review,
    Off,
}
impl Mode {
    pub fn read(v: &Value, default: Mode) -> Self {
        match (v.as_u64(), v.as_str()) {
            (Some(0), _) | (_, Some("Automatic")) => Self::Automatic,
            (Some(1), _) | (_, Some("Review")) => Self::Review,
            (Some(2), _) | (_, Some("Off")) => Self::Off,
            _ => default,
        }
    }
}
impl Kind {
    pub fn mode(self, settings: &Value) -> Mode {
        Mode::read(
            &settings["Modes"][format!("{self:?}")],
            RULES[self as usize].2,
        )
    }
    pub fn label(self) -> &'static str {
        RULES[self as usize].1
    }
}

pub struct TextLine<'a> {
    pub text: &'a str,
    pub bounds: Rect,
    pub words: &'a [(i32, i32, String)],
    pub word_bounds: &'a [Rect],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub label: String,
    pub bounds: Rect,
    pub selected: bool,
}

impl TextLine<'_> {
    fn bounds_for(&self, text: &str, span: Range<usize>) -> Rect {
        // Full-width normalization replaces each scalar one-for-one, preserving these positions.
        let start = text[..span.start].chars().count();
        let end = start + text[span].chars().count();
        let segment = |bounds: Rect, range: Range<usize>, len: usize| {
            let width = i64::from(bounds.right - bounds.left);
            let len = len.max(1) as i64;
            Rect {
                left: bounds.left + (width * range.start as i64 / len) as i32,
                right: bounds.left + ((width * range.end as i64 + len - 1) / len) as i32,
                ..bounds
            }
        };
        let mut bounds = None::<Rect>;
        let mut cursor = 0;
        for ((_, _, word), rect) in self.words.iter().zip(self.word_bounds) {
            if word.is_empty() {
                continue;
            }
            let Some(found) = self.text[cursor..].find(word) else {
                continue;
            };
            cursor += found;
            let pos = self.text[..cursor].chars().count();
            cursor += word.len();
            let length = word.chars().count();
            let a = start.max(pos);
            let b = end.min(pos + length);
            if a >= b {
                continue;
            }
            let r = segment(*rect, a - pos..b - pos, length);
            bounds = Some(match bounds {
                None => r,
                Some(p) => Rect {
                    left: p.left.min(r.left),
                    right: p.right.max(r.right),
                    top: p.top.min(r.top),
                    bottom: p.bottom.max(r.bottom),
                },
            });
        }
        bounds.unwrap_or_else(|| segment(self.bounds, start..end, self.text.chars().count()))
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            _ => c,
        })
        .collect()
}

fn compact(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '‐' | '–'))
        .collect();
    s.trim_start_matches("+86").to_ascii_uppercase()
}
fn mobile(s: &str) -> bool {
    s.len() == 11
        && s.starts_with('1')
        && matches!(s.as_bytes()[1], b'3'..=b'9')
        && s.bytes().all(|b| b.is_ascii_digit())
}
fn identity(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 18 || b[0] == b'0' || !b[..17].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let year = s[6..10].parse::<u32>().unwrap();
    let month = s[10..12].parse::<u32>().unwrap();
    let day = s[12..14].parse::<u32>().unwrap();
    let days = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86400;
    // Convert days since 1970 to the current Gregorian year.
    let z = elapsed + 719468;
    let era = z / 146097;
    let doe = z % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let current = yoe + 400 * era + u64::from((5 * doy + 2) / 153 >= 10);
    if year < 1800 || u64::from(year) > current || day == 0 || day > days {
        return false;
    }
    let sum: usize = b
        .iter()
        .zip([7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2])
        .map(|(d, w)| usize::from(d - b'0') * w)
        .sum();
    b[17] == b"10X98765432"[sum % 11]
}
fn card(s: &str) -> bool {
    let b = s.as_bytes();
    if !(13..=19).contains(&b.len())
        || !b.iter().all(u8::is_ascii_digit)
        || b.iter().all(|x| *x == b[0])
    {
        return false;
    }
    b.iter()
        .rev()
        .enumerate()
        .map(|(i, c)| {
            let mut d = u32::from(c - b'0');
            if i % 2 == 1 {
                d *= 2;
                if d > 9 {
                    d -= 9
                }
            }
            d
        })
        .sum::<u32>()
        % 10
        == 0
}
fn private_ip(raw: &str) -> bool {
    if raw.contains(", ") || raw.contains(" ,") {
        return false;
    }
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let mut ip = clean.as_str();
    let port = |p: &str| p.parse::<u16>().is_ok_and(|v| v > 0);
    if let Some(bracket) = ip.strip_prefix('[') {
        let Some((addr, suffix)) = bracket.split_once(']') else {
            return false;
        };
        if !suffix.is_empty() && !suffix.strip_prefix(':').is_some_and(port) {
            return false;
        }
        ip = addr;
    } else if let Some((addr, p)) = ip.split_once('/') {
        if !p.parse::<u8>().is_ok_and(|v| v <= 32) {
            return false;
        }
        ip = addr
    } else if ip.matches(':').count() == 1 {
        let (addr, p) = ip.split_once(':').unwrap();
        if !port(p) {
            return false;
        }
        ip = addr
    }
    if !ip.contains(':') && ip.matches('.').count() < 2 {
        return false;
    }
    match ip.replace([',', '·'], ".").parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => {
            v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
        }
        Ok(IpAddr::V6(v)) => v.is_loopback() || v.is_unique_local() || v.is_unicast_link_local(),
        _ => false,
    }
}

fn placeholder(value: &str, kind: Kind) -> bool {
    let s = value.trim_matches(|c: char| c.is_whitespace() || "?:？：!！()（）[]【】".contains(c));
    if s.is_empty() || s.chars().all(|c| "-—_/\\".contains(c)) {
        return true;
    }
    if kind == Kind::Cookie {
        return false;
    }
    let low = s.to_ascii_lowercase();
    CHINESE_PLACEHOLDERS.contains(&s)
        || ENGLISH_PLACEHOLDERS.contains(&low.as_str())
        || CHINESE_PLACEHOLDER_PREFIXES
            .iter()
            .any(|p| s.starts_with(p))
        || ENGLISH_PLACEHOLDER_PREFIXES
            .iter()
            .any(|p| low.starts_with(p))
}

fn adjacent(h: Rect, c: Rect) -> Option<i32> {
    let height = (h.bottom - h.top).max(c.bottom - c.top).max(1);
    let dy = c.top - h.top;
    let overlap = c.right.min(h.right) - c.left.max(h.left);
    let row_center = (c.top + c.bottom - h.top - h.bottom).abs() / 2;
    let col = dy * 10 > height * 6
        && dy < 360
        && ((c.left - h.left).abs() <= 44.max((h.right - h.left) / 2)
            || overlap * 2 >= (c.right - c.left).min(h.right - h.left));
    let row = row_center * 100 <= height * 45
        && c.left >= h.right - 2
        && c.left - h.right <= 60.max(height * 6);
    (col || row).then(|| {
        row_center
            + if c.top > h.bottom {
                (c.left - h.left).abs() * 12 / 10
            } else {
                (c.left - h.right).max(0)
            }
    })
}

struct Custom {
    label: String,
    regex: Regex,
    mode: Mode,
}
fn custom_rules(settings: &Value) -> Result<Vec<Custom>, String> {
    settings["CustomRules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|rule| {
            let mode = Mode::read(&rule["Mode"], Mode::Automatic);
            if mode == Mode::Off {
                return None;
            }
            let label = rule["Name"].as_str().unwrap_or("自定义规则");
            let pat = rule["Pattern"].as_str().unwrap_or("");
            Some(if pat.is_empty() {
                Err(format!("隐私规则「{label}」缺少表达式。"))
            } else {
                compile(pat)
                    .map(|regex| Custom {
                        label: label.into(),
                        regex,
                        mode,
                    })
                    .map_err(|_| format!("隐私规则「{label}」的表达式无法解析。"))
            })
        })
        .collect()
}

pub fn validate_custom(settings: &Value) -> Result<(), String> {
    custom_rules(settings).map(|_| ())
}

pub fn needs_text(settings: &Value) -> bool {
    RULES[..Kind::Barcode as usize]
        .iter()
        .any(|(k, _, _)| k.mode(settings) != Mode::Off)
        || settings["CustomRules"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| Mode::read(&r["Mode"], Mode::Automatic) != Mode::Off)
}

fn text_matches(
    lines: &[TextLine],
    settings: &Value,
    mut matched: impl FnMut(usize, &str, Range<usize>),
) -> Result<Vec<Candidate>, String> {
    let custom = custom_rules(settings)?;
    let domains: Vec<_> = settings["InternalDomains"]
        .as_str()
        .unwrap_or("")
        .split(|c: char| c.is_whitespace() || ",，;；".contains(c))
        .map(|d| d.trim_matches('.').to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    let texts: Vec<_> = lines.iter().map(|l| normalized(l.text)).collect();
    let test = |regex: &Regex, s: &str| regex.is_match(s).map_err(regex_error);
    let mut headers = Vec::new();
    for (i, txt) in texts.iter().enumerate() {
        let title = txt.trim().trim_end_matches([':', '=']).trim();
        if let Some(field) = FIELDS
            .iter()
            .find(|f| f.header.is_match(title).unwrap_or(false))
        {
            headers.push((i, Some(field.kind)));
        } else if ORDER
            .find(title)
            .map_err(regex_error)?
            .is_some_and(|m| m.start() == 0 && m.end() == title.len())
        {
            headers.push((i, None))
        }
    }
    let mut output = Vec::new();
    let mut within_key = false;
    let mut wrap = None::<(Rect, Kind)>;
    for (i, (line, text)) in lines.iter().zip(&texts).enumerate() {
        let mut add = |kind: Kind, r: Range<usize>, strong: bool| {
            let mode = kind.mode(settings);
            if mode != Mode::Off && !r.is_empty() {
                matched(i, text, r.clone());
                output.push(Candidate {
                    label: kind.label().into(),
                    bounds: line.bounds_for(text, r),
                    selected: mode == Mode::Automatic && strong,
                })
            }
        };
        let header = headers
            .iter()
            .filter(|(idx, _)| *idx != i)
            .filter_map(|(idx, kind)| {
                adjacent(lines[*idx].bounds, line.bounds).map(|distance| (distance, *kind))
            })
            .min_by_key(|(d, _)| *d)
            .map(|(_, kind)| kind);
        let order = |index: usize| -> Result<bool, String> {
            Ok(header == Some(None) || test(&ORDER, &text[..index])?)
        };
        let mut labels = Vec::new();
        for field in FIELDS.iter() {
            for m in field.label.find_iter(text) {
                let m = m.map_err(regex_error)?;
                labels.push((m.start(), m.end(), Some(field)));
            }
        }
        for m in ORDER_LABEL.find_iter(text) {
            let m = m.map_err(regex_error)?;
            labels.push((m.start(), m.end(), None))
        }
        labels.sort_by_key(|(a, b, _)| (*a, std::cmp::Reverse(*b)));
        let mut end = 0;
        labels.retain(|(a, b, _)| {
            if *a < end {
                false
            } else {
                end = *b;
                true
            }
        });
        if let Some((prev, k)) = wrap.take() {
            let h = (prev.bottom - prev.top)
                .max(line.bounds.bottom - line.bounds.top)
                .max(1);
            let dy = (line.bounds.top - prev.top) * 100;
            if labels.is_empty()
                && dy >= h * 55
                && dy <= h * 230
                && (line.bounds.left - prev.left).abs() <= 18.max(h)
            {
                let v = text.trim();
                let continuation = match k {
                    Kind::Token => test(&CONTINUATION_TOKEN, v)? && !test(&CONTINUATION_LABEL, v)?,
                    Kind::Cookie => v.contains('=') && !v.contains(':'),
                    Kind::Address => {
                        !test(&CONTINUATION_LABEL, v)?
                            && v.chars().any(|c| c.is_ascii_digit())
                            && v.chars().any(|c| "栋室楼路街号区巷单元门牌".contains(c))
                    }
                    _ => false,
                };
                if continuation {
                    add(k, 0..text.len(), true);
                    wrap = Some((line.bounds, k))
                }
            }
        }
        for (pat, kind) in [
            (&*EMAIL, Kind::Email),
            (&*LANDLINE, Kind::Landline),
            (&*TOKEN, Kind::Token),
            (&*CLOUD_TOKEN, Kind::Token),
            (&*IP, Kind::PrivateIp),
            (&*IPV6, Kind::PrivateIp),
            (&*HOST, Kind::InternalDomain),
            (&*NUMBERS, Kind::Mobile),
            (&*STANDALONE_MASKED_MOBILE, Kind::Mobile),
            (&*STANDALONE_MASKED_IDENTITY, Kind::Identity),
            (&*STANDALONE_MASKED_CARD, Kind::BankCard),
            (&*UNLABELLED_TOKEN, Kind::Token),
        ] {
            if std::ptr::eq(pat, &*HOST) && domains.is_empty() {
                continue;
            }
            for m in pat.find_iter(text) {
                let m = m.map_err(regex_error)?;
                let v = m.as_str();
                let mut k = kind;
                let mut strong = true;
                if std::ptr::eq(pat, &*NUMBERS) {
                    let s = compact(v);
                    k = if identity(&s) {
                        Kind::Identity
                    } else if mobile(&s) {
                        Kind::Mobile
                    } else if card(&s) {
                        Kind::BankCard
                    } else {
                        continue;
                    };
                    strong = !order(m.start())? && (k != Kind::BankCard || header == Some(Some(k)));
                } else if k == Kind::PrivateIp {
                    if !private_ip(v) {
                        continue;
                    }
                } else if k == Kind::InternalDomain {
                    let host = v.split(':').next().unwrap_or("").to_ascii_lowercase();
                    if !domains
                        .iter()
                        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
                    {
                        continue;
                    }
                } else if std::ptr::eq(pat, &*UNLABELLED_TOKEN) {
                    if !labels.is_empty()
                        || text.contains("://")
                        || !v.bytes().any(|c| c.is_ascii_digit())
                        || !v.bytes().any(|c| c.is_ascii_alphabetic())
                    {
                        continue;
                    }
                    strong = false
                } else if matches!(
                    k,
                    Kind::Landline | Kind::Mobile | Kind::Identity | Kind::BankCard
                ) {
                    strong = !order(m.start())?;
                }
                add(k, m.range(), strong);
            }
        }
        for (pat, kind) in [
            (&*BEARER, Kind::Token),
            (&*WEBHOOK_TOKEN, Kind::Token),
            (&*CREDENTIAL_URI, Kind::Credentials),
            (&*QUERY_SECRET, Kind::Token),
        ] {
            for caps in pat.captures_iter(text) {
                let caps = caps.map_err(regex_error)?;
                let mut k = kind;
                if std::ptr::eq(pat, &*QUERY_SECRET) {
                    if !text[..caps.get(0).unwrap().start()].contains("://") {
                        continue;
                    }
                    k = match caps
                        .name("key")
                        .unwrap()
                        .as_str()
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "pwd" | "passwd" | "password" => Kind::Credentials,
                        "otp" | "code" => Kind::VerificationCode,
                        _ => Kind::Token,
                    };
                }
                if let Some(v) = caps
                    .name("value")
                    .or_else(|| (1..caps.len()).find_map(|ix| caps.get(ix)))
                {
                    add(k, v.range(), true)
                }
            }
        }
        let boundary = KEY_BLOCK.captures(text).map_err(regex_error)?;
        if within_key || boundary.is_some() {
            add(Kind::Token, 0..text.len(), true)
        }
        if let Some(c) = boundary {
            within_key = c.get(1).unwrap().as_str().eq_ignore_ascii_case("BEGIN")
        }
        let mut field_values = Vec::new();
        for (n, (start, end, field)) in labels.iter().enumerate() {
            if let Some(f) = field {
                if f.kind == Kind::Address
                    && ["服务器", "接口", "网络", "访问", "监听", "ip"]
                        .iter()
                        .any(|p| text[..*start].trim_end().to_lowercase().ends_with(p))
                {
                    continue;
                }
                field_values.push((
                    *f,
                    *end..labels.get(n + 1).map(|(a, _, _)| *a).unwrap_or(text.len()),
                ));
            }
        }
        if labels.is_empty() {
            if let Some(Some(k)) = header {
                if let Some(f) = FIELDS.iter().find(|f| f.kind == k) {
                    if !test(&f.header, text.trim())? {
                        field_values.push((f, 0..text.len()))
                    }
                }
            }
        }
        for (f, r) in field_values {
            let source = text[r.clone()].trim_start();
            let offset = r.end - source.len();
            if (f.kind == Kind::Credentials || f.kind == Kind::Token)
                && source.starts_with(['\'', '"'])
            {
                let q = source.as_bytes()[0];
                let mut escaped = false;
                let end = source
                    .bytes()
                    .enumerate()
                    .skip(1)
                    .find(|(_, b)| {
                        let done = *b == q && !escaped;
                        escaped = *b == b'\\' && !escaped;
                        done
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(source.len());
                add(f.kind, offset + 1..offset + end, true);
                continue;
            }
            let Some(m) = f.value.find(source).map_err(regex_error)? else {
                continue;
            };
            let val = m.as_str().trim_end();
            if placeholder(val, f.kind)
                || (f.kind == Kind::Token
                    && (val.eq_ignore_ascii_case("bearer") || val.eq_ignore_ascii_case("basic")))
            {
                continue;
            }
            let mut strong = true;
            if matches!(
                f.kind,
                Kind::Mobile | Kind::Landline | Kind::Identity | Kind::BankCard
            ) {
                let digits = compact(val);
                let len = digits.chars().count();
                let valid_len = match f.kind {
                    Kind::Mobile => 10..=12,
                    Kind::Landline => 7..=12,
                    Kind::Identity => 18..=18,
                    _ => 13..=19,
                };
                if !valid_len.contains(&len)
                    || digits.bytes().filter(u8::is_ascii_digit).count() < 2
                {
                    continue;
                }
                strong = digits.contains(['*', '•', '●'])
                    || (digits.contains('X') && f.kind != Kind::Identity)
                    || match f.kind {
                        Kind::Mobile => mobile(&digits),
                        Kind::Identity => identity(&digits),
                        Kind::BankCard => card(&digits),
                        _ => digits.bytes().all(|c| c.is_ascii_digit()),
                    };
            } else if matches!(f.kind, Kind::Token | Kind::Cookie | Kind::Address)
                && text[offset + val.len()..].trim().is_empty()
                && f.kind.mode(settings) != Mode::Off
            {
                wrap = Some((line.bounds, f.kind));
            }
            add(f.kind, offset..offset + val.len(), strong);
        }
        for rule in &custom {
            for m in rule.regex.find_iter(line.text) {
                let m = m.map_err(regex_error)?;
                if !m.range().is_empty() {
                    matched(i, line.text, m.range());
                    output.push(Candidate {
                        label: rule.label.clone(),
                        bounds: line.bounds_for(line.text, m.range()),
                        selected: rule.mode == Mode::Automatic,
                    });
                }
            }
        }
    }
    Ok(output)
}

fn regex_error(_: fancy_regex::Error) -> String {
    "隐私规则超过本机正则处理限制，扫描未完成。".into()
}

pub fn scan_text(lines: &[TextLine], settings: &Value) -> Result<Vec<Candidate>, String> {
    text_matches(lines, settings, |_, _, _| {})
}
pub fn prepare(mut candidates: Vec<Candidate>, width: u32, height: u32) -> Vec<Candidate> {
    for c in &mut candidates {
        let pad = if [Kind::Barcode.label(), Kind::Face.label()].contains(&c.label.as_str()) {
            5
        } else {
            2
        };
        let r = &mut c.bounds;
        r.left = (r.left - pad).clamp(0, width as i32);
        r.right = (r.right + pad).clamp(0, width as i32);
        r.top = (r.top - 2).clamp(0, height as i32);
        r.bottom = (r.bottom + 2).clamp(0, height as i32);
    }
    let area =
        |r: Rect| i64::from((r.right - r.left).max(0)) * i64::from((r.bottom - r.top).max(0));
    candidates.retain(|c| area(c.bounds) > 0);
    candidates.sort_by_key(|c| std::cmp::Reverse((c.selected, area(c.bounds))));
    let mut kept = Vec::<Candidate>::new();
    for c in candidates {
        let r = c.bounds;
        if !kept.iter().any(|other| {
            let b = other.bounds;
            let overlap = Rect {
                left: r.left.max(b.left),
                right: r.right.min(b.right),
                top: r.top.max(b.top),
                bottom: r.bottom.min(b.bottom),
            };
            area(overlap) as f64 >= area(r) as f64 * 0.9
        }) {
            kept.push(c)
        }
    }
    kept.sort_by_key(|c| (c.bounds.top, c.bounds.left));
    kept
}
pub fn apply(frame: &mut Frame, candidates: &[Candidate]) {
    for c in candidates.iter().filter(|c| c.selected) {
        let b = c.bounds;
        for y in b.top..b.bottom {
            let row = y as usize * frame.width as usize;
            let pixels = &mut frame.bgra[(row + b.left as usize) * 4..(row + b.right as usize) * 4];
            for p in pixels.chunks_exact_mut(4) {
                p.copy_from_slice(&[0, 0, 0, 255])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn scan(texts: &[(&str, i32, i32)], settings: &Value) -> Vec<Candidate> {
        let lines: Vec<_> = texts
            .iter()
            .map(|(text, x, y)| TextLine {
                text,
                bounds: Rect {
                    left: *x,
                    right: *x + text.chars().count() as i32 * 8,
                    top: *y,
                    bottom: *y + 16,
                },
                words: &[],
                word_bounds: &[],
            })
            .collect();
        prepare(scan_text(&lines, settings).unwrap(), 2400, 1800)
    }
    #[test]
    fn identity_checksum_birthday_and_card_context_decide_automatic_or_review() {
        let found = scan(
            &[
                ("身份证号: 11010519491231002X", 20, 10),
                ("身份证号: 110105194912310021", 20, 52),
                ("身份证号: 110105194902310021", 20, 110),
                ("银行卡号", 20, 210),
                ("4111 1111 1111 1111", 52, 244),
                ("订单号: 4111 1111 1111 1111", 20, 900),
            ],
            &json!({}),
        );
        assert_eq!(
            found
                .iter()
                .map(|c| (&*c.label, c.selected))
                .collect::<Vec<_>>(),
            vec![
                ("身份证号", true),
                ("身份证号", false),
                ("身份证号", false),
                ("银行卡号", true),
                ("银行卡号", false)
            ]
        );
    }
    #[test]
    fn existing_modes_custom_expressions_domains_and_network_ranges() {
        let settings = json!({"Modes":{"Email":"Off","Mobile":1},"InternalDomains":"corp.example，team.example","CustomRules":[{"Name":"引用","Pattern":"(?<=ref:)X[0-9]{3}","Mode":0},{"Name":"跳过","Pattern":"[","Mode":2}]});
        let found = scan(
            &[
                ("demo@example.com", 0, 5),
                ("手机号：１３８００００００００", 0, 62),
                ("ref:X123", 0, 110),
                ("dev.corp.example:8080", 0, 164),
                ("203.0.113.1:80", 0, 200),
                ("10.34.56.78:8080", 0, 242),
                ("[fd01::1]:443", 0, 280),
                (
                    "网段 192.168.1.0/24 隧道 100.64.12.34 误识 192,168.99.20 列表 10, 20, 30, 40",
                    0,
                    330,
                ),
            ],
            &settings,
        );
        assert_eq!(found.len(), 8);
        assert_eq!(found[0].label, "大陆手机号");
        assert!(!found[0].selected);
        assert_eq!(found[1].label, "引用");
        assert_eq!(found[2].label, "内部域名");
        assert!(found[1..].iter().all(|c| c.selected));
        assert!(!needs_text(
            &json!({"Modes":RULES.iter().map(|(k,_,_)|(format!("{k:?}"),Value::from(2))).collect::<serde_json::Map<String,Value>>() })
        ));
    }
    #[test]
    fn field_values_masked_values_keys_and_wrapped_secrets() {
        let found = scan(
            &[
                (
                    "联系 138****8888 / 310101********1234 / 6222 **** **** 1234",
                    0,
                    12,
                ),
                ("api_key: sample-private-fragment", 0, 76),
                ("sample-continued-fragment0", 0, 98),
                ("another-unlabelled-value123", 260, 115),
                (
                    "密码: 忘记密码？  账号: 管理  密钥: 设置  地址: 未填写  Name: Optional",
                    0,
                    190,
                ),
                ("Cookie: session=example", 0, 300),
                ("  sid=example", 0, 323),
                ("工号: XX-100", 0, 422),
                ("验证码: 123456", 0, 460),
            ],
            &json!({}),
        );
        let result: Vec<_> = found.iter().map(|c| (&*c.label, c.selected)).collect();
        assert_eq!(
            result,
            vec![
                ("大陆手机号", true),
                ("身份证号", true),
                ("银行卡号", true),
                ("Token、API Key 和密钥", true),
                ("Token、API Key 和密钥", true),
                ("Token、API Key 和密钥", false),
                ("Cookie", true),
                ("Cookie", true),
                ("工号", false),
                ("验证码", true)
            ]
        );
    }
    #[test]
    fn cloud_and_uri_credentials_only_cover_the_secret() {
        let found=scan(&[("AKIAIOSFODNN7EXAMPLE LTAI5tMockAliyunKey1234 glpat-MockGitLabToken123456 sk_live_MockStripeSecret123456 https://open.feishu.cn/open-apis/bot/v2/hook/11111111-2222-3333-4444-555555555555",0,35),("postgres://alice:secret@host.test",0,75)],&json!({"Modes":{"Email":2}}));
        assert_eq!(found.len(), 6);
        assert!(found.iter().all(|c| c.selected));
        assert_eq!(found[5].label, "账号和密码");
        assert_eq!(found[5].bounds.left, 11 * 8 - 2);
    }
    #[test]
    fn word_bounds_and_selected_decisions_reach_final_opaque_pixels() {
        let words = vec![
            (10, 8, "邮箱:".to_owned()),
            (84, 8, "a@example.com".to_owned()),
        ];
        let bounds = [
            Rect {
                left: 0,
                top: 0,
                right: 20,
                bottom: 16,
            },
            Rect {
                left: 38,
                top: 0,
                right: 130,
                bottom: 16,
            },
        ];
        let lines = [TextLine {
            text: "邮箱: a@example.com",
            bounds: Rect {
                left: 0,
                top: 0,
                right: 130,
                bottom: 16,
            },
            words: &words,
            word_bounds: &bounds,
        }];
        let mut candidates = prepare(
            scan_text(&lines, &json!({"Modes":{"Email":1}})).unwrap(),
            144,
            20,
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].bounds.left, 36);
        assert!(!candidates[0].selected);
        let frame = Frame {
            x: -640,
            y: 700,
            width: 144,
            height: 20,
            bgra: vec![231; 144 * 20 * 4],
        };
        let mut before = frame.clone();
        apply(&mut before, &candidates);
        assert_eq!(before.bgra, frame.bgra);
        candidates[0].selected = true;
        let mut masked = frame.clone();
        apply(&mut masked, &candidates);
        assert_eq!(&masked.bgra[38 * 4..39 * 4], &[0, 0, 0, 255]);
        assert_eq!(&masked.bgra[4..8], &[231; 4]);
        assert_eq!(frame.bgra, before.bgra);
    }
    #[test]
    fn broken_active_custom_rule_stops_scan() {
        assert!(scan_text(
            &[],
            &json!({"CustomRules":[{"Name":"库存号","Pattern":"(","Mode":1}]})
        )
        .is_err());
    }
}
