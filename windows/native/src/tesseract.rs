use super::Line;
use crate::pixels::{Frame, Rect};
use std::{collections::BTreeMap, env, path::PathBuf, process::Command, time::Duration};

fn executable() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("TAPSNAP_TESSERACT").filter(|s| !s.is_empty()) {
        let path = PathBuf::from(path);
        if path.is_absolute()
            && path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            return Ok(path);
        }
        return Err("TAPSNAP_TESSERACT 应指向本机可执行文件的完整路径。".into());
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join("tesseract.exe"))
        .find(|p| p.is_file())
        .ok_or_else(|| "未找到 Tesseract，可安装本机 Tesseract 或 TapSnap 高精度 OCR 组件。".into())
}

pub(super) fn recognize(frame: &Frame, language: &str) -> Result<Vec<Line>, String> {
    let mut data = Vec::new();
    if let Ok(dir) = crate::settings::directory() {
        data.push(dir.join("tessdata"));
    }
    if let Some(dir) = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("tessdata")))
    {
        data.push(dir);
    }
    let lang = match language {
        "" if data.iter().any(|dir| {
            dir.join("chi_sim.traineddata").is_file() && dir.join("eng.traineddata").is_file()
        }) =>
        {
            "chi_sim+eng"
        }
        "" | "en-US" | "en-GB" => "eng",
        "zh-CN" | "zh-Hans" => "chi_sim+eng",
        "zh-TW" | "zh-Hant" => "chi_tra+eng",
        other => other,
    };
    if !lang.split('+').all(|s| {
        (2..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }) {
        return Err("Tesseract 识别语言设置无效。".into());
    }
    let mut command = Command::new(executable()?);
    command.args(["stdin", "stdout", "-l", lang, "--oem", "1", "--psm", "11"]);
    if let Some(dir) = data.iter().find(|dir| {
        lang.split('+')
            .all(|s| dir.join(format!("{s}.traineddata")).is_file())
    }) {
        command.arg("--tessdata-dir").arg(dir);
    }
    command.args(["-c", "tessedit_create_tsv=1"]);
    let out = crate::recognition_process::run(
        &mut command,
        crate::capture::encode_png(frame)?,
        "Tesseract",
        Duration::from_secs(60),
    )?;
    parse(&out, frame.width, frame.height)
}

fn parse(bytes: &[u8], width: u32, height: u32) -> Result<Vec<Line>, String> {
    let txt = std::str::from_utf8(bytes).map_err(|_| "Tesseract 返回了无效文本。")?;
    if !txt.starts_with("level\tpage_num\t") {
        return Err("Tesseract 未返回文字位置。".into());
    }
    let mut lines = BTreeMap::<(u32, u32, u32, u32), Line>::new();
    for row in txt.lines().skip(1) {
        let f: Vec<_> = row.splitn(12, '\t').collect();
        if f.len() != 12 || f[0] != "5" || f[11].trim().is_empty() {
            continue;
        }
        let number = |i: usize| {
            f[i].parse::<u32>()
                .map_err(|_| "Tesseract 返回了无效的文字坐标。")
        };
        let (x, y, w, h) = (number(6)?, number(7)?, number(8)?, number(9)?);
        let (r, b) = (
            x.saturating_add(w).min(width),
            y.saturating_add(h).min(height),
        );
        if x >= r || y >= b {
            continue;
        }
        let bounds = Rect {
            left: x as i32,
            top: y as i32,
            right: r as i32,
            bottom: b as i32,
        };
        let line = lines
            .entry((number(1)?, number(2)?, number(3)?, number(4)?))
            .or_insert_with(|| Line {
                text: String::new(),
                words: Vec::new(),
                word_bounds: Vec::new(),
                bounds,
            });
        let text = f[11].trim();
        if !line.text.is_empty() {
            line.text.push(' ');
        }
        line.text.push_str(text);
        line.word_bounds.push(bounds);
        line.words.push((
            (x + (r - x) / 2) as i32,
            (y + (b - y) / 2) as i32,
            text.to_owned(),
        ));
        line.bounds = Rect {
            left: line.bounds.left.min(bounds.left),
            top: line.bounds.top.min(bounds.top),
            right: line.bounds.right.max(bounds.right),
            bottom: line.bounds.bottom.max(bounds.bottom),
        };
    }
    Ok(lines.into_values().collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn preserves_word_positions_in_tsv() {
        let words=b"level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n5\t1\t2\t1\t1\t1\t11\t3\t26\t5\t95\tHello\n5\t1\t2\t1\t1\t2\t41\t4\t12\t6\t88\tChina\n";
        let lines = super::parse(words, 80, 20).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Hello China");
        assert_eq!(lines[0].bounds.right, 53);
        assert_eq!(lines[0].words[1].0, 47);
    }
}
