use std::io;

use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub(super) struct Style {
    pub color: u32, // GDI COLORREF
    pub width: i32,
    pub font_size: i32,
    pub block: i32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: 0x00303bff,
            width: 3,
            font_size: 22,
            block: 12,
        }
    }
}

fn swap_red_blue(rgb: u32) -> u32 {
    ((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff)
}

impl Style {
    pub fn load(tool: &str) -> Self {
        let mut style = Self::default();
        if tool == "Highlight" {
            style.color = 0x0020faff;
        }
        let Ok(config) = crate::settings::directory()
            .and_then(|dir| crate::settings::read_json(&dir.join("settings.json")))
        else {
            return style;
        };
        let saved = &config["ToolStyles"][tool];
        if let Some(color) = saved["ColorArgb"].as_u64() {
            style.color = swap_red_blue(color as u32);
        }
        let value = |name: &str, fallback: &str, default: i32, max: i32| {
            saved[name]
                .as_f64()
                .or_else(|| config[fallback].as_f64())
                .map(|v| (v.round() as i32).clamp(1, max))
                .unwrap_or(default)
        };
        style.width = value("LineWidth", "DefaultLineWidth", style.width, 96);
        style.font_size = value("FontSize", "DefaultFontSize", style.font_size, 192);
        style.block = value("BlockSize", "DefaultMosaicBlockSize", style.block, 96);
        style
    }

    pub fn save(&self, tool: &str) -> Result<(), String> {
        let result = || -> io::Result<()> {
            let path = crate::settings::directory()?.join("settings.json");
            let mut root = match crate::settings::read_json(&path) {
                Ok(value) => value,
                Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
                Err(e) => return Err(e),
            };
            let styles = root
                .as_object_mut()
                .ok_or(io::ErrorKind::InvalidData)?
                .entry("ToolStyles")
                .or_insert(Value::Null);
            if styles.is_null() {
                *styles = json!({});
            }
            let style = styles
                .as_object_mut()
                .ok_or(io::ErrorKind::InvalidData)?
                .entry(tool)
                .or_insert_with(|| json!({}));
            let fields = style.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
            fields.insert(
                "ColorArgb".into(),
                json!(0xff000000 | swap_red_blue(self.color)),
            );
            fields.insert("LineWidth".into(), json!(self.width));
            fields.insert("FontSize".into(), json!(self.font_size));
            fields.insert("BlockSize".into(), json!(self.block));
            crate::settings::write_json(&path, &root)
        };
        result().map_err(|e| format!("保存标注样式失败：{e}"))
    }
}
