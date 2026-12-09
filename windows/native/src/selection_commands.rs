use super::{Action, Tool};
use serde_json::{json, Value};
use windows_sys::Win32::Foundation::HWND;

type Button = (Action, &'static str);
type Key = (u32, u32);

const TOOLS: &[(Tool, &str, &str, u8)] = &[
    (Tool::Arrow, "tool:Arrow", "箭头", b'A'),
    (Tool::Box, "tool:Rectangle", "矩形", b'R'),
    (Tool::Ellipse, "tool:Ellipse", "椭圆", b'O'),
    (Tool::Line, "tool:Line", "直线", b'L'),
    (Tool::Pen, "tool:Pen", "画笔", b'B'),
    (Tool::Text, "tool:Text", "文字标注", b'T'),
    (Tool::Mosaic, "tool:Mosaic", "马赛克", b'M'),
    (Tool::Highlight, "tool:Highlight", "荧光笔", b'H'),
    (Tool::Number, "tool:Number", "序号", b'N'),
    (Tool::Polygon, "tool:Polygon", "多边形", b'P'),
    (Tool::Spotlight, "tool:Spotlight", "聚光灯", b'S'),
    (Tool::Eraser, "tool:Eraser", "橡皮擦", b'E'),
    (Tool::Magnifier, "tool:Magnifier", "放大镜", b'G'),
    (Tool::Blackout, "tool:Privacy", "隐私打码", b'D'),
    (Tool::Select, "tool:Crop", "裁剪", b'C'),
    (Tool::Watermark, "tool:Watermark", "水印", b'W'),
    (Tool::PathTag, "tool:PathTag", "路径标签", b'U'),
];

const OUTPUTS: &[(Action, &str, &str)] = &[
    (Action::LongShot(false), "action:LongShot", "长截图"),
    (
        Action::LongShot(true),
        "action:HorizontalLongShot",
        "横向长截",
    ),
    (Action::Record, "action:Record", "录屏"),
    (Action::WindowEditor, "action:Edit", "编辑"),
    (Action::Pin, "action:Pin", "贴图"),
    (Action::Save, "action:Save", "保存"),
    (Action::Print, "action:Print", "打印"),
    (Action::Ocr, "action:Text", "文字识别"),
    (Action::Translation, "action:Translation", "翻译"),
    (Action::Barcodes, "action:Barcode", "二维码 / 条码"),
    (Action::Table, "action:Table", "表格识别"),
    (Action::Formula, "action:Formula", "公式识别"),
];

fn available() -> impl Iterator<Item = (Action, &'static str, &'static str)> {
    TOOLS
        .iter()
        .map(|&(t, id, title, _)| (in_selection(Action::Tool(t)), id, title))
        .chain(OUTPUTS.iter().copied())
}

// The legacy selection requests a privacy scan before opening the masking tool.
pub(super) fn in_selection(a: Action) -> Action {
    if a == Action::Tool(Tool::Blackout) {
        Action::Privacy
    } else {
        a
    }
}

#[derive(Clone, Copy)]
pub(in crate::desktop) struct Operation {
    pub(in crate::desktop) id: &'static str,
    pub(in crate::desktop) title: &'static str,
    pub(in crate::desktop) default: Key,
    action: Action,
}

pub(in crate::desktop) fn operations() -> impl Iterator<Item = Operation> {
    [
        ("pin", "贴图", Action::Pin, (4, 0x50)),
        ("copy", "复制", Action::Copy, (2, 0x43)),
        ("save", "保存", Action::Save, (2, 0x53)),
        ("undo", "撤销", Action::Undo, (2, 0x5a)),
        ("redo", "重做", Action::Redo, (2, 0x59)),
        ("zoomIn", "放大画布", Action::Zoom(true), (6, 0xbb)),
        ("zoomOut", "缩小画布", Action::Zoom(false), (2, 0xbd)),
        ("fitImage", "适合窗口", Action::Fit, (2, 0x30)),
    ]
    .into_iter()
    .map(|(id, title, action, default)| Operation {
        id,
        title,
        action,
        default,
    })
    .chain(TOOLS.iter().map(|&(tool, _, title, key)| Operation {
        id: tool.setting_name(),
        title,
        action: Action::Tool(tool),
        default: (0, u32::from(key)),
    }))
}

impl Operation {
    pub(in crate::desktop) fn binding(self, data: &Value) -> Option<Key> {
        let Some(keys) = data["OperationHotkeys"].as_object() else {
            return Some(self.default);
        };
        let key = keys.get(self.id)?;
        let mods = u32::try_from(key["Modifiers"].as_u64()?).ok()?;
        let vk = u32::try_from(key["KeyCode"].as_u64()?).ok()?;
        (mods <= 15 && (1..=255).contains(&vk)).then_some((mods, vk))
    }

    fn write(self, data: &mut serde_json::Map<String, Value>, key: Key) {
        let keys = data.entry("OperationHotkeys").or_insert(Value::Null);
        if !keys.is_object() {
            *keys = Value::Object(
                operations()
                    .map(|op| {
                        (
                            op.id.to_owned(),
                            json!({"Modifiers":op.default.0,"KeyCode":op.default.1}),
                        )
                    })
                    .collect(),
            );
        }
        let keys = keys.as_object_mut().unwrap();
        if key.1 == 0 {
            keys.remove(self.id);
        } else {
            keys.insert(
                self.id.to_owned(),
                json!({"Modifiers":key.0, "KeyCode":key.1}),
            );
        }
    }

    pub(in crate::desktop) fn save(self, key: Key) -> Result<(), String> {
        crate::desktop::floating::update_settings(|data| self.write(data, key))?;
        super::reload_commands();
        Ok(())
    }
}

pub(super) struct Preferences {
    pub(super) pinned: Option<Vec<Button>>,
    keys: Vec<(Action, Key)>,
}

impl Preferences {
    pub(super) fn read(data: &Value) -> Self {
        let pinned = data["SelectionToolbarActions"].as_array().map(|items| {
            let mut known = Vec::new();
            for id in items.iter().filter_map(Value::as_str) {
                if let Some((a, _, title)) = available().find(|(_, key, _)| *key == id) {
                    if !known.iter().any(|&(prior, _)| prior == a) {
                        known.push((a, title));
                    }
                }
            }
            known
        });
        let keys = operations()
            .filter_map(|op| op.binding(data).map(|key| (op.action, key)))
            .collect();
        Self { pinned, keys }
    }

    pub(super) fn hint(&self, a: Action) -> Option<Key> {
        self.keys
            .iter()
            .find_map(|&(op, key)| (op == a).then_some(key))
    }

    pub(super) fn action(&self, key: Key) -> Option<Action> {
        if let Some(&(a, _)) = self.keys.iter().find(|(_, k)| *k == key) {
            return Some(a);
        }
        // Alternate spellings only apply while the original binding is active.
        let (a, default) = match key {
            (2, 0xbb | 0x6b) | (6, 0x6b) => (Action::Zoom(true), (6, 0xbb)),
            (2, 0x6d) => (Action::Zoom(false), (2, 0xbd)),
            (2, 0x60) => (Action::Fit, (2, 0x30)),
            (6, 0x5a) => (Action::Redo, (2, 0x59)),
            (0, 0x56) => (Action::Tool(Tool::Select), (0, 0x43)),
            _ => return None,
        };
        (self.hint(a) == Some(default)).then_some(a)
    }

    pub(super) fn more(&self, visible: &[Action]) -> Vec<Button> {
        let mut rest = Vec::new();
        for button in self
            .pinned
            .iter()
            .flatten()
            .copied()
            .chain(available().map(|(a, _, title)| (a, title)))
            .chain(super::BUTTONS.iter().copied())
        {
            if !visible.contains(&button.0) && !rest.iter().any(|&(a, _)| a == button.0) {
                rest.push(button);
            }
        }
        rest
    }
}

pub(in crate::desktop) fn toolbar_state_json(data: &Value) -> Value {
    let current = Preferences::read(data);
    let pinned_actions = current.pinned.unwrap_or_else(|| {
        super::BUTTONS
            .iter()
            .copied()
            .filter(|(a, _)| available().any(|(item, _, _)| item == *a))
            .collect()
    });
    let pinned: Vec<Value> = pinned_actions
        .iter()
        .filter_map(|(p, _)| {
            available()
                .find(|(a, _, _)| a == p)
                .map(|(_, id, title)| json!({ "id": id, "title": title }))
        })
        .collect();
    let all: Vec<Value> = available()
        .map(|(_, id, title)| {
            json!({
                "id": id,
                "title": title,
                "group": if id.starts_with("tool:") { "tool" } else { "action" },
            })
        })
        .collect();
    json!({ "pinned": pinned, "all": all })
}

pub(in crate::desktop) fn save_toolbar_ids(ids: Option<Vec<String>>) -> Result<(), String> {
    let val = match ids {
        None => Value::Null,
        Some(list) => {
            let mut valid = Vec::new();
            for id in list {
                if available().any(|(_, key, _)| key == id) && !valid.contains(&id) {
                    valid.push(id);
                }
            }
            json!(valid)
        }
    };
    crate::desktop::floating::update_settings(|settings| {
        settings.insert("SelectionToolbarActions".into(), val);
    })?;
    super::reload_commands();
    Ok(())
}

pub(in crate::desktop) unsafe fn configure_toolbar(owner: HWND) -> Result<(), String> {
    let data = crate::desktop::floating::config().map_err(|e| e.to_string())?;
    let current = Preferences::read(&data);
    let mut pinned = current.pinned.unwrap_or_else(|| {
        super::BUTTONS
            .iter()
            .copied()
            .filter(|(a, _)| available().any(|(item, _, _)| item == *a))
            .collect()
    });
    loop {
        let mut items: Vec<_> = pinned
            .iter()
            .enumerate()
            .map(|(i, (_, title))| format!("{}. {title}", i + 1))
            .collect();
        let count = pinned.len();
        items.extend(["添加到工具栏…", "恢复默认并保存", "保存工具栏", "取消"].map(str::to_owned));
        let Some(i) = super::popup(owner, &items) else {
            return Ok(());
        };
        if i < count {
            let mut moves = Vec::new();
            if i > 0 {
                moves.push(("上移", -1));
            }
            if i + 1 < count {
                moves.push(("下移", 1));
            }
            moves.push(("移入更多", 0));
            let labels = moves
                .iter()
                .map(|(s, _)| (*s).to_owned())
                .collect::<Vec<_>>();
            if let Some(j) = super::popup(owner, &labels) {
                match moves[j].1 {
                    -1 => pinned.swap(i, i - 1),
                    1 => pinned.swap(i, i + 1),
                    _ => {
                        pinned.remove(i);
                    }
                }
            }
        } else if i == count {
            let other: Vec<_> = available()
                .filter(|(a, _, _)| !pinned.iter().any(|&(p, _)| p == *a))
                .collect();
            if !other.is_empty() {
                let labels = other
                    .iter()
                    .map(|(_, _, name)| (*name).to_owned())
                    .collect::<Vec<_>>();
                if let Some(j) = super::popup(owner, &labels) {
                    pinned.insert(0, (other[j].0, other[j].2));
                }
            }
        } else if i == count + 1 || i == count + 2 {
            let ids = if i == count + 1 {
                Value::Null
            } else {
                json!(pinned
                    .iter()
                    .filter_map(|(p, _)| available().find(|(a, _, _)| a == p).map(|(_, id, _)| id))
                    .collect::<Vec<_>>())
            };
            crate::desktop::floating::update_settings(|settings| {
                settings.insert("SelectionToolbarActions".into(), ids);
            })?;
            super::reload_commands();
            return Ok(());
        } else {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_legacy_dictionary_clears_absent_keys_and_rebound_aliases() {
        let defaults = Preferences::read(&Value::Null);
        for key in [(2, 0xbb), (6, 0xbb), (2, 0x6b), (6, 0x6b)] {
            assert!(defaults.action(key) == Some(Action::Zoom(true)));
        }
        assert!(defaults.action((6, 0x5a)) == Some(Action::Redo));
        assert!(defaults.action((2, 0x60)) == Some(Action::Fit));
        let mut saved = json!({"Hotkeys":{"copy":{"Modifiers":2,"KeyCode":67}},
            "OperationHotkeys":{"Pen":{"Modifiers":1,"KeyCode":66},"redo":{"Modifiers":8,"KeyCode":84},
            "zoomIn":{"Modifiers":2,"KeyCode":107},"fitImage":{"Modifiers":2,"KeyCode":48}}});
        let reduced = Preferences::read(&saved);
        assert!(reduced.action((1, 0x42)) == Some(Action::Tool(Tool::Pen)));
        assert!(reduced.action((8, 0x54)) == Some(Action::Redo));
        assert!(reduced.action((2, 0x6b)) == Some(Action::Zoom(true)));
        assert!(reduced.action((2, 0x60)) == Some(Action::Fit));
        for key in [(0, 0x42), (2, 0x43), (6, 0x5a), (6, 0xbb), (2, 0xbb)] {
            assert!(reduced.action(key).is_none());
        }
        let pen = operations().find(|o| o.id == "Pen").unwrap();
        pen.write(saved.as_object_mut().unwrap(), (0, 0));
        assert!(saved["OperationHotkeys"].get("Pen").is_none());
        assert!(saved["OperationHotkeys"].get("redo").is_some());
        assert!(saved["Hotkeys"].get("copy").is_some());
        assert!(Preferences::read(&saved).action((1, 0x42)).is_none());
        let mut fresh = json!({"OperationHotkeys":null,"Hotkeys":{"unrelated":1}});
        pen.write(fresh.as_object_mut().unwrap(), (1, 0x42));
        assert_eq!(fresh["OperationHotkeys"].as_object().unwrap().len(), 25);
        assert_eq!(fresh["Hotkeys"]["unrelated"], 1);
        assert!(Preferences::read(&fresh).action((2, 0x43)) == Some(Action::Copy));
    }

    #[test]
    fn narrow_capture_preserves_custom_order_and_exposes_overflow_in_more() {
        let mut session = super::super::tests::selection();
        session.commands = Preferences::read(&json!({"SelectionToolbarActions":[
            "action:Print","unknown","tool:Rectangle","action:Print","action:HorizontalLongShot","action:Text"
        ]}));
        // Three fixed buttons and two pinned icon buttons fit at 96 DPI (5 * 32px = 160px).
        session.work_area.right = 160;
        let bar: Vec<_> = super::super::toolbar(&session, session.region.unwrap())
            .into_iter()
            .map(|(_, a, _)| a)
            .collect();
        assert!(
            bar == [
                Action::Print,
                Action::Tool(Tool::Box),
                Action::More,
                Action::Cancel,
                Action::Confirm
            ]
        );
        let more = session.commands.more(&bar);
        assert!(more[0].0 == Action::LongShot(true) && more[1].0 == Action::Ocr);
        assert!(more.iter().all(|(a, _)| !bar.contains(a)));
        assert!(more.iter().any(|(a, _)| *a == Action::WindowEditor));
        assert!(more.iter().any(|(a, _)| *a == Action::Copy));
        session.commands = Preferences::read(&json!({"SelectionToolbarActions":[]}));
        let bar = super::super::toolbar(&session, session.region.unwrap());
        assert_eq!(bar.len(), 3);
        session.view = Some(crate::desktop::editor_view::View::new());
        let edit = super::super::toolbar(&session, session.region.unwrap());
        assert!(edit.iter().any(|(_, a, _)| *a == Action::Tool(Tool::Arrow)));
        assert!(available().any(|(a, id, _)| id == "tool:Privacy" && a == Action::Privacy));
        assert_eq!(available().count(), 29);
        for (a, id, _) in available() {
            let chosen = Preferences::read(&json!({"SelectionToolbarActions":[id]}))
                .pinned
                .unwrap();
            assert!(chosen.len() == 1 && chosen[0].0 == a);
        }
    }
}
