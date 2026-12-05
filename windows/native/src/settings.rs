use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn directory() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("TapSnap"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "未找到当前用户的应用数据目录。"))
}

pub fn read_json(path: &Path) -> io::Result<Value> {
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?)
}

pub fn write_json(path: &Path, data: &Value) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut temp, data)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

fn load(path: &Path) -> io::Result<Value> {
    match read_json(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({})),
        Ok(value) if !value.is_object() => Err(io::ErrorKind::InvalidData.into()),
        other => other,
    }
}

fn binding(data: &Value, action: &str) -> Option<(u32, u32)> {
    let key = data.get("Hotkeys")?.get(action)?;
    Some((
        u32::try_from(key.get("Modifiers")?.as_u64()?).ok()?,
        u32::try_from(key.get("KeyCode")?.as_u64()?).ok()?,
    ))
}

pub fn shortcut(action: &str, default: (u32, u32)) -> (u32, u32) {
    directory()
        .ok()
        .and_then(|dir| load(&dir.join("settings.json")).ok())
        .and_then(|data| binding(&data, action))
        .unwrap_or(default)
}

fn update_shortcut(path: &Path, action: &str, modifiers: u32, key: u32) -> io::Result<()> {
    let mut data = load(path)?;
    let keys = data
        .as_object_mut()
        .ok_or(io::ErrorKind::InvalidData)?
        .entry("Hotkeys")
        .or_insert_with(|| json!({}));
    let keys = keys.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
    keys.insert(
        action.into(),
        json!({"Modifiers": modifiers, "KeyCode": key}),
    );
    write_json(path, &data)
}

pub fn set_shortcut(action: &str, modifiers: u32, key: u32) -> Result<(), String> {
    directory()
        .and_then(|dir| update_shortcut(&dir.join("settings.json"), action, modifiers, key))
        .map_err(|e| format!("保存快捷键失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_shortcut_preserves_existing_windows_settings() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        let prior = json!({"ToolStyles":{"Pen":{"LineWidth":7}}, "Hotkeys":{"record":{"Modifiers":6,"KeyCode":82}}});
        write_json(&path, &prior).unwrap();
        update_shortcut(&path, "capture", 2, 49).unwrap();
        let after = read_json(&path).unwrap();
        assert_eq!(binding(&after, "capture"), Some((2, 49)));
        assert_eq!(after["Hotkeys"]["record"], prior["Hotkeys"]["record"]);
        assert_eq!(after["ToolStyles"], prior["ToolStyles"]);
        fs::write(&path, b"{invalid").unwrap();
        assert!(update_shortcut(&path, "capture", 1, 1).is_err());
        assert_eq!(fs::read(path).unwrap(), b"{invalid");
    }
}
