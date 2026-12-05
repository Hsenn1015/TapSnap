use crate::settings::{directory, read_json, write_json};
use serde_json::{json, Value};
use std::{fs, io, path::PathBuf};

pub(super) const MAX_BYTES: u64 = 512 * 1024 * 1024;

pub(super) fn folder() -> io::Result<PathBuf> {
    Ok(directory()?.join("Pins"))
}

pub(super) fn read() -> Result<Value, String> {
    let path = folder().map_err(|e| e.to_string())?.join("index.json");
    let data = match read_json(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            json!({"Open":[], "Closed":[], "Groups":["默认"], "HiddenGroups":[], "AllHidden":false})
        }
        Err(error) => return Err(error.to_string()),
    };
    for key in ["Open", "Closed"] {
        let rows = data[key].as_array().ok_or("贴图索引格式有误")?;
        if rows.iter().any(|r| !r["Id"].as_str().is_some_and(valid_id)) {
            return Err("贴图索引包含无效的图片编号".into());
        }
    }
    Ok(data)
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(super) fn image_path(id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("无效的贴图编号".into());
    }
    Ok(folder()
        .map_err(|e| e.to_string())?
        .join(format!("{id}.png")))
}

pub(super) fn new_id() -> Result<String, String> {
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|e| e.to_string())?;
    Ok(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7]
    ))
}

pub(super) fn hidden(data: &Value, row: &Value) -> bool {
    data["AllHidden"] == true
        || data["HiddenGroups"]
            .as_array()
            .is_some_and(|g| g.iter().any(|name| name == &row["Group"]))
}

pub(super) fn commit(data: &mut Value) -> Result<(), String> {
    let mut evicted = Vec::new();
    let bytes = |row: &Value| row["ContentBytes"].as_u64().unwrap_or(0);
    let mut total = ["Open", "Closed"]
        .iter()
        .flat_map(|key| data[*key].as_array().unwrap())
        .fold(0u64, |acc, row| acc.saturating_add(bytes(row)));
    while data["Closed"]
        .as_array()
        .is_some_and(|v| !v.is_empty() && (v.len() > 20 || total > MAX_BYTES))
    {
        let row = data["Closed"].as_array_mut().unwrap().pop().unwrap();
        total = total.saturating_sub(bytes(&row));
        evicted.push(row);
    }
    while data["Open"]
        .as_array()
        .is_some_and(|v| !v.is_empty() && (v.len() > 40 || total > MAX_BYTES))
    {
        let row = data["Open"].as_array_mut().unwrap().remove(0);
        total = total.saturating_sub(bytes(&row));
        evicted.push(row);
    }
    let path = folder().map_err(|e| e.to_string())?.join("index.json");
    write_json(&path, data).map_err(|e| e.to_string())?;
    for row in evicted {
        let id = row["Id"].as_str().unwrap_or("");
        if ["Open", "Closed"]
            .iter()
            .any(|k| data[*k].as_array().unwrap().iter().any(|x| x["Id"] == id))
        {
            continue;
        }
        super::dismiss(id);
        if let Ok(path) = image_path(id) {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}
