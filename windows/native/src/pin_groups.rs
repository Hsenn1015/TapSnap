use super::{refresh_visibility, store, wide};
use serde_json::{json, Value};
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{COLOR_BTNFACE, HBRUSH};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const LIST: usize = 21;
const NAME: usize = 22;
const ADD: usize = 23;
const RENAME: usize = 24;
const REMOVE: usize = 25;
const TOGGLE: usize = 26;
const STATUS: usize = 27;
const INTERACT: usize = 28;

pub(super) fn names(data: &Value) -> Vec<String> {
    let mut result = vec![String::from("默认")];
    if let Some(groups) = data["Groups"].as_array() {
        for name in groups.iter().filter_map(Value::as_str) {
            if !result.iter().any(|g| g == name) {
                result.push(name.to_owned());
            }
        }
    }
    result
}

pub(super) fn list_json() -> Result<Value, String> {
    let data = store::read()?;
    let groups = names(&data);
    let hidden: Vec<&str> = data["HiddenGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let open = data["Open"].as_array();
    let list: Vec<Value> = groups
        .into_iter()
        .map(|name| {
            let mut count = 0usize;
            let mut click_through = 0usize;
            if let Some(arr) = open {
                for r in arr {
                    if r["Group"].as_str() == Some(name.as_str()) {
                        count += 1;
                        if r["ClickThrough"] == true {
                            click_through += 1;
                        }
                    }
                }
            }
            json!({
                "name": name,
                "count": count,
                "hidden": hidden.iter().any(|h| *h == name),
                "clickThrough": click_through,
            })
        })
        .collect();
    Ok(Value::Array(list))
}

pub(super) fn add_group(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("请输入分组名称".into());
    }
    let mut data = store::read()?;
    let mut groups = names(&data);
    if groups.iter().any(|g| g == name) {
        return Err("此分组名称已存在".into());
    }
    groups.push(name.to_owned());
    data["Groups"] = json!(groups);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

pub(super) fn rename_group(old_name: &str, new_name: &str) -> Result<(), String> {
    let new_name = new_name.trim();
    if old_name == "默认" {
        return Err("默认分组无法重命名".into());
    }
    if new_name.is_empty() {
        return Err("请输入新的分组名称".into());
    }
    let mut data = store::read()?;
    let mut groups = names(&data);
    if groups.iter().any(|g| g == new_name) {
        return Err("此分组名称已存在".into());
    }
    let mut hidden: Vec<String> = data["HiddenGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    if let Some(old) = groups.iter_mut().find(|g| g.as_str() == old_name) {
        *old = new_name.to_owned();
    }
    for h in &mut hidden {
        if h == old_name {
            *h = new_name.to_owned();
        }
    }
    reassign(&mut data, old_name, new_name);
    data["Groups"] = json!(groups);
    data["HiddenGroups"] = json!(hidden);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

pub(super) fn delete_group(group: &str) -> Result<(), String> {
    if group == "默认" {
        return Err("默认分组无法删除".into());
    }
    let mut data = store::read()?;
    let mut groups = names(&data);
    let mut hidden: Vec<String> = data["HiddenGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    groups.retain(|g| g != group);
    hidden.retain(|g| g != group);
    reassign(&mut data, group, "默认");
    data["Groups"] = json!(groups);
    data["HiddenGroups"] = json!(hidden);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

pub(super) fn toggle_group(group: &str) -> Result<(), String> {
    let mut data = store::read()?;
    let mut hidden: Vec<String> = data["HiddenGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    if hidden.iter().any(|g| g == group) {
        hidden.retain(|g| g != group);
    } else {
        hidden.push(group.to_owned());
    }
    data["HiddenGroups"] = json!(hidden);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

pub(super) unsafe fn restore_interaction(group: &str) -> Result<(), String> {
    let mut data = store::read()?;
    let mut ids = Vec::new();
    if let Some(arr) = data["Open"].as_array_mut() {
        for row in arr {
            if row["Group"] == group && row["ClickThrough"] == true {
                row["ClickThrough"] = json!(false);
                if let Some(id) = row["Id"].as_str() {
                    ids.push(id.to_owned());
                }
            }
        }
    }
    store::commit(&mut data)?;
    let windows = super::OPEN.with_borrow(Clone::clone);
    for (id, pin) in windows {
        if ids.contains(&id) {
            let flags = GetWindowLongPtrW(pin, GWL_EXSTYLE);
            SetWindowLongPtrW(pin, GWL_EXSTYLE, flags & !(WS_EX_TRANSPARENT as isize));
        }
    }
    Ok(())
}

pub(super) fn move_pin(id: &str, group: &str) -> Result<(), String> {
    let mut data = store::read()?;
    if !names(&data).iter().any(|g| g == group) {
        return Err("此分组已不存在".into());
    }
    let pin = data["Open"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["Id"] == id)
        .ok_or("贴图已关闭")?;
    pin["Group"] = json!(group);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    Ok(())
}

pub(super) fn show(owner: HWND) -> Result<(), String> {
    unsafe {
        let class = wide("TapSnap.Rust.PinGroups");
        let existing = FindWindowW(class.as_ptr(), null());
        if !existing.is_null() {
            SetForegroundWindow(existing);
            return Ok(());
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("TapSnap · 贴图分组").as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            445,
            246,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let controls = [
            (
                LIST,
                "LISTBOX",
                "",
                10,
                12,
                182,
                146,
                WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32,
            ),
            (
                NAME,
                "EDIT",
                "",
                204,
                12,
                206,
                25,
                WS_BORDER | ES_AUTOHSCROLL as u32,
            ),
            (ADD, "BUTTON", "新建", 204, 46, 95, 29, 0),
            (RENAME, "BUTTON", "重命名", 313, 46, 97, 29, 0),
            (TOGGLE, "BUTTON", "显示 / 隐藏", 204, 88, 95, 29, 0),
            (REMOVE, "BUTTON", "删除分组", 313, 88, 97, 29, 0),
            (INTERACT, "BUTTON", "恢复组内鼠标操作", 204, 128, 206, 29, 0),
            (STATUS, "STATIC", "", 10, 170, 404, 24, 0),
        ];
        for (id, kind, label, x, y, w, h, flags) in controls {
            if CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | flags,
                x,
                y,
                w,
                h,
                hwnd,
                id as HMENU,
                instance,
                null(),
            )
            .is_null()
            {
                let e = std::io::Error::last_os_error().to_string();
                DestroyWindow(hwnd);
                return Err(e);
            }
        }
        if let Err(error) = refresh(hwnd, "默认") {
            DestroyWindow(hwnd);
            return Err(error);
        }
        crate::ui_theme::modernize_dialog(hwnd);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        Ok(())
    }
}

unsafe fn selected(hwnd: HWND) -> Option<String> {
    let list = GetDlgItem(hwnd, LIST as i32);
    let index = SendMessageW(list, LB_GETCURSEL, 0, 0);
    if index < 0 {
        return None;
    }
    let len = SendMessageW(list, LB_GETTEXTLEN, index as usize, 0);
    if len < 0 {
        return None;
    }
    let mut text = vec![0u16; len as usize + 1];
    let got = SendMessageW(list, LB_GETTEXT, index as usize, text.as_mut_ptr() as isize);
    (got >= 0).then(|| String::from_utf16_lossy(&text[..got as usize]))
}

unsafe fn refresh(hwnd: HWND, group: &str) -> Result<(), String> {
    let data = store::read()?;
    let list = GetDlgItem(hwnd, LIST as i32);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let groups = names(&data);
    for name in &groups {
        SendMessageW(list, LB_ADDSTRING, 0, wide(name).as_ptr() as isize);
    }
    let i = groups.iter().position(|g| g == group).unwrap_or(0);
    SendMessageW(list, LB_SETCURSEL, i, 0);
    describe(hwnd, &data, &groups[i]);
    Ok(())
}

unsafe fn describe(hwnd: HWND, data: &Value, group: &str) {
    SetWindowTextW(GetDlgItem(hwnd, NAME as i32), wide(group).as_ptr());
    let count = data["Open"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["Group"] == group)
        .count();
    let hidden = data["HiddenGroups"]
        .as_array()
        .is_some_and(|g| g.iter().any(|name| name == group));
    let state = if hidden { "已隐藏" } else { "显示中" };
    let status = format!("共 {count} 张 · {state} · 可在贴图右键菜单中移动分组");
    SetWindowTextW(GetDlgItem(hwnd, STATUS as i32), wide(&status).as_ptr());
}

unsafe fn action(hwnd: HWND, command: usize) -> Result<(), String> {
    let group = selected(hwnd).unwrap_or_else(|| "默认".into());
    let edit = GetDlgItem(hwnd, NAME as i32);
    let mut text = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
    let length = GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32);
    let text = String::from_utf16_lossy(&text[..length as usize]);
    let name = text.trim();
    let mut data = store::read()?;
    let mut groups = names(&data);
    let mut hidden: Vec<String> = data["HiddenGroups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    let mut select = group.as_str();
    match command {
        ADD | RENAME => {
            if name.is_empty() {
                return Err("请输入分组名称".into());
            }
            if groups.iter().any(|g| g == name) {
                return Err("此分组名称已存在".into());
            }
            if command == ADD {
                groups.push(name.to_owned());
            } else {
                if group == "默认" {
                    return Err("默认分组无法重命名".into());
                }
                if let Some(old) = groups.iter_mut().find(|g| **g == group) {
                    *old = name.to_owned();
                }
                for old in &mut hidden {
                    if *old == group {
                        *old = name.to_owned();
                    }
                }
                reassign(&mut data, &group, name);
            }
            select = name;
        }
        REMOVE => {
            if group == "默认" {
                return Err("默认分组无法删除".into());
            }
            if MessageBoxW(
                hwnd,
                wide("删除此分组并将其中的贴图移至默认分组？").as_ptr(),
                wide("TapSnap").as_ptr(),
                MB_YESNO | MB_DEFBUTTON2,
            ) != IDYES
            {
                return Ok(());
            }
            groups.retain(|g| g != &group);
            hidden.retain(|g| g != &group);
            reassign(&mut data, &group, "默认");
            select = "默认";
        }
        INTERACT => {
            let mut ids = Vec::new();
            for row in data["Open"].as_array_mut().unwrap() {
                if row["Group"] == group && row["ClickThrough"] == true {
                    row["ClickThrough"] = json!(false);
                    ids.push(row["Id"].as_str().unwrap().to_owned());
                }
            }
            store::commit(&mut data)?;
            let windows = super::OPEN.with_borrow(Clone::clone);
            for (id, pin) in windows {
                if ids.contains(&id) {
                    let flags = GetWindowLongPtrW(pin, GWL_EXSTYLE);
                    SetWindowLongPtrW(pin, GWL_EXSTYLE, flags & !(WS_EX_TRANSPARENT as isize));
                }
            }
            return refresh(hwnd, &group);
        }
        TOGGLE => {
            if hidden.contains(&group) {
                hidden.retain(|g| g != &group);
            } else {
                hidden.push(group.clone());
            }
        }
        _ => return Ok(()),
    }
    data["Groups"] = json!(groups);
    data["HiddenGroups"] = json!(hidden);
    store::commit(&mut data)?;
    refresh_visibility(&data);
    refresh(hwnd, select)
}

fn reassign(data: &mut Value, old: &str, new: &str) {
    for key in ["Open", "Closed"] {
        for pin in data[key].as_array_mut().unwrap() {
            if pin["Group"] == old {
                pin["Group"] = json!(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_moves_both_open_and_restorable_pins() {
        let mut data = json!({"Open":[{"Group":"工作","Id":"a"},{"Group":"默认","Id":"b"}],
            "Closed":[{"Group":"工作","Id":"c"}],"Groups":["工作","默认"],"HiddenGroups":["归档"]});
        assert_eq!(names(&data), ["默认", "工作"]);
        reassign(&mut data, "工作", "归档");
        assert!(store::hidden(&data, &data["Open"][0]));
        assert_eq!(data["Closed"][0]["Group"], "归档");
        assert_eq!(data["Open"][1]["Group"], "默认");
        assert_eq!(data["Open"][0]["Id"], "a");
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_COMMAND {
        let id = w & 0xffff;
        if id == LIST && (w >> 16) == LBN_SELCHANGE as usize {
            if let (Some(g), Ok(data)) = (selected(hwnd), store::read()) {
                describe(hwnd, &data, &g);
            }
        } else if matches!(id, ADD | RENAME | REMOVE | TOGGLE | INTERACT)
            && (w >> 16) == BN_CLICKED as usize
        {
            if let Err(error) = action(hwnd, id) {
                crate::desktop::report(hwnd, &error);
            }
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}
