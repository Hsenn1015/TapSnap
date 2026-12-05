use crate::capture::{copy_image, copy_unicode, read_image, save_image_to_path};
use crate::desktop::{report, wide};
use crate::pixels::Frame;
use crate::settings::{directory, read_json, write_json};
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{CF_BITMAP, CF_UNICODETEXT};
use windows_sys::Win32::System::SystemInformation::GetSystemTime;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const MAX_COUNT: usize = 50;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TEXT: usize = 524288;
const MAX_IMAGE_PIXELS: u64 = 32_000_000;
const RETRY_TIMER: usize = 0x4348;

thread_local! {
    static LAST_SEQUENCE: Cell<Option<u32>> = const { Cell::new(None) };
    static RETRIES: Cell<(u32, u8)> = const { Cell::new((0, 0)) };
}

pub(crate) enum Content { Image(Frame), Text(String) }

fn folder() -> io::Result<PathBuf> { Ok(directory()?.join("Clipboard")) }

fn image_name(row: &Value) -> Option<&str> {
    let name = row["ImagePath"].as_str()?;
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) { return None; }
    let file = Path::new(name);
    if !file.extension()?.to_str()?.eq_ignore_ascii_case("png") { return None; }
    let stem = file.file_stem()?.to_str()?.split('.').next()?.to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    (!device).then_some(name)
}

fn load(folder: &Path) -> io::Result<Vec<Value>> {
    let data = match read_json(&folder.join("index.json")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let Value::Array(rows) = data else { return Err(io::ErrorKind::InvalidData.into()) };
    if rows.iter().any(|row| !row.is_object() || row["Id"].as_str().is_none()
        || (!row["ImagePath"].is_null() && image_name(row).is_none())
        || (row["ImagePath"].is_null() && row["Text"].as_str().is_none())) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "剪贴板历史索引格式有误"));
    }
    Ok(rows)
}

fn persist(folder: &Path, rows: Vec<Value>, removed: &[Value]) -> io::Result<()> {
    let data = Value::Array(rows);
    write_json(&folder.join("index.json"), &data)?;
    for row in removed {
        if let Some(name) = image_name(row) {
            if !data.as_array().unwrap().iter().any(|other| image_name(other).is_some_and(|n| n.eq_ignore_ascii_case(name))) {
                let _ = fs::remove_file(folder.join(name));
            }
        }
    }
    Ok(())
}

fn size(folder: &Path, row: &Value) -> u64 {
    if let Some(name) = image_name(row) { fs::metadata(folder.join(name)).map_or(0, |m| m.len()) }
    else { row["Text"].as_str().map_or(0, |s| 2 * s.encode_utf16().count() as u64) }
}

fn trim(folder: &Path, rows: &mut Vec<Value>) -> Vec<Value> {
    let mut total: u64 = rows.iter().map(|r| size(folder,r)).sum();
    let mut removed = Vec::new();
    while !rows.is_empty() && (rows.len() > MAX_COUNT || total > MAX_BYTES) {
        let i = rows.iter().rposition(|r| r["Pinned"] != true).unwrap_or(rows.len() - 1);
        let victim = rows.remove(i);
        total = total.saturating_sub(size(folder, &victim));
        removed.push(victim);
    }
    removed
}

fn add(content: Content) -> Result<(), String> {
    let folder = folder().map_err(|e| e.to_string())?;
    let mut rows = load(&folder).map_err(|e| e.to_string())?;
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|e| e.to_string())?;
    let id = format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid.data1, guid.data2, guid.data3, guid.data4[0], guid.data4[1], guid.data4[2], guid.data4[3],
        guid.data4[4], guid.data4[5], guid.data4[6], guid.data4[7]);
    let time: SYSTEMTIME = unsafe { let mut time = zeroed(); GetSystemTime(&mut time); time };
    let date = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond, time.wMilliseconds);
    let (name, text) = match content {
        Content::Image(frame) => {
            let name = format!("{id}.png");
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            save_image_to_path(&frame, &folder.join(&name))?;
            (Some(name), None)
        }
        Content::Text(s) => {
            if rows.first().and_then(|r| r["Text"].as_str()) == Some(&s) { return Ok(()); }
            (None, Some(s))
        }
    };
    rows.insert(0, json!({"Id":id, "Date":date, "Text":text, "ImagePath":name, "Pinned":false}));
    let removed = trim(&folder, &mut rows);
    if let Err(error) = persist(&folder, rows, &removed) {
        if let Some(name) = name { let _ = fs::remove_file(folder.join(name)); }
        return Err(error.to_string());
    }
    Ok(())
}

struct Clipboard;
impl Drop for Clipboard { fn drop(&mut self) { unsafe { CloseClipboard(); } } }

// Only HGLOBAL clipboard formats can be passed here. The span is valid until
// GlobalUnlock and is never retained across an exit from this function.
unsafe fn data<T>(format: u32, cap: usize, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let handle = GetClipboardData(format);
    if handle.is_null() { return None; }
    let size = GlobalSize(handle);
    if size == 0 || size > cap { return None; }
    let ptr = GlobalLock(handle);
    if ptr.is_null() { return None; }
    let result = read(std::slice::from_raw_parts(ptr.cast(), size));
    GlobalUnlock(handle);
    result
}

unsafe fn bitmap() -> Option<Frame> {
    let handle = GetClipboardData(CF_BITMAP.into());
    if handle.is_null() { return None; }
    let mut info: BITMAP = zeroed();
    if GetObjectW(handle, size_of::<BITMAP>() as i32, (&mut info as *mut BITMAP).cast()) == 0
        || info.bmWidth <= 0 || info.bmHeight <= 0
        || info.bmWidth as u64 * info.bmHeight as u64 > MAX_IMAGE_PIXELS { return None; }
    let (width,height) = (info.bmWidth as u32, info.bmHeight as u32);
    let mut format: BITMAPINFO = zeroed();
    format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    format.bmiHeader.biWidth = width as i32;
    format.bmiHeader.biHeight = -(height as i32);
    format.bmiHeader.biPlanes = 1;
    format.bmiHeader.biBitCount = 32;
    format.bmiHeader.biCompression = BI_RGB;
    let mut bgra = vec![0; Frame::byte_len(width,height)?];
    let dc = GetDC(null_mut());
    if dc.is_null() { return None; }
    let rows = GetDIBits(dc, handle, 0, height, bgra.as_mut_ptr().cast(), &mut format, DIB_RGB_COLORS);
    ReleaseDC(null_mut(), dc);
    if rows != height as i32 { return None; }
    for pixel in bgra.chunks_exact_mut(4) { pixel[3] = 255; }
    Some(Frame { x:0, y:0, width, height, bgra })
}

fn png_image(bytes: &[u8]) -> Option<Frame> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS { return None; }
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).ok()?;
    let mut bgra = Vec::with_capacity(Frame::byte_len(width, height)?);
    use png::ColorType::*;
    let channels = info.color_type.samples();
    for p in pixels[..info.buffer_size()].chunks_exact(channels) {
        match info.color_type {
            Rgb => bgra.extend_from_slice(&[p[2],p[1],p[0],255]),
            Rgba => bgra.extend_from_slice(&[p[2],p[1],p[0],p[3]]),
            Grayscale => bgra.extend_from_slice(&[p[0],p[0],p[0],255]),
            GrayscaleAlpha => bgra.extend_from_slice(&[p[0],p[0],p[0],p[1]]),
            Indexed => return None,
        }
    }
    if bgra.len() != Frame::byte_len(width,height)? { return None; }
    Some(Frame { x:0, y:0, width, height, bgra })
}

unsafe fn read_clipboard(for_history: bool) -> Option<Content> {
    let exclude = RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
    let include = RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr());
    if for_history && (IsClipboardFormatAvailable(exclude) != 0
        || (IsClipboardFormatAvailable(include) != 0 && data(include,64,|b|
            Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?) == 0)).unwrap_or(true))) {
        return None;
    }
    let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
    if IsClipboardFormatAvailable(png) != 0 {
        if let Some(frame) = data(png, MAX_BYTES as usize, png_image) {
            return Some(Content::Image(frame));
        }
    }
    if IsClipboardFormatAvailable(CF_BITMAP.into()) != 0 {
        if let Some(frame) = bitmap() { return Some(Content::Image(frame)); }
    }
    if IsClipboardFormatAvailable(CF_UNICODETEXT.into()) == 0 { return None; }
    data(CF_UNICODETEXT.into(), (MAX_TEXT + 8) * 2, |bytes| {
        let chars: Vec<_> = bytes.chunks_exact(2).map(|s| u16::from_le_bytes([s[0],s[1]]))
            .take_while(|u| *u != 0).collect();
        if chars.is_empty() || chars.len() > MAX_TEXT { None }
        else { Some(Content::Text(String::from_utf16_lossy(&chars))) }
    })
}

pub(crate) fn current(window: HWND) -> Result<Content, String> {
    unsafe {
        if OpenClipboard(window) == 0 { return Err("剪贴板暂时被占用".into()); }
        let _guard = Clipboard;
        read_clipboard(false).ok_or_else(|| "剪贴板没有可贴的图片或文字".into())
    }
}

unsafe extern "system" fn retry(window:HWND, _:u32, _:usize, _:u32) {
    KillTimer(window, RETRY_TIMER);
    changed(window);
}

pub fn changed(window: HWND) {
    unsafe {
        let sequence = GetClipboardSequenceNumber();
        if LAST_SEQUENCE.get() == Some(sequence) { return; }
        if OpenClipboard(window) == 0 {
            let (old, attempts) = RETRIES.get();
            let used = if old == sequence { attempts } else { 0 };
            if used < 5 {
                RETRIES.set((sequence, used + 1));
                SetTimer(window, RETRY_TIMER, 60, Some(retry));
            }
            return;
        }
        let guard = Clipboard;
        let content = read_clipboard(true);
        LAST_SEQUENCE.set(Some(GetClipboardSequenceNumber()));
        drop(guard);
        if let Some(content) = content { let _ = add(content); }
    }
}

pub fn show(window: HWND) {
    if let Err(error) = unsafe { choose(window) } { report(window, &error); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_existing_index_and_retains_pinned_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let mut rows: Vec<_> = (0..=MAX_COUNT).map(|i| json!({
            "Id":i.to_string(), "Text":format!("text {i}"), "Date":"2026-12-05",
            "ImagePath":null, "Pinned":i == MAX_COUNT, "FutureField":"preserved"
        })).collect();
        let removed = trim(tmp.path(), &mut rows);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0]["Id"], (MAX_COUNT-1).to_string());
        persist(tmp.path(), rows, &removed).unwrap();
        let loaded=load(tmp.path()).unwrap();
        assert_eq!(loaded.len(),MAX_COUNT);
        assert_eq!(loaded.last().unwrap()["FutureField"],"preserved");
        assert!(loaded.last().unwrap()["Pinned"].as_bool().unwrap());
    }

    #[test]
    fn rejects_damaged_indices_and_unsafe_image_paths() {
        let tmp=tempfile::tempdir().unwrap();
        let index=tmp.path().join("index.json");
        fs::write(&index,b"[").unwrap();
        assert!(load(tmp.path()).is_err());
        assert_eq!(fs::read(&index).unwrap(),b"[");
        let id="b61a89cc-f024-4bcb-9468-22b8bd430d69";
        let good=json!({"Id":id, "ImagePath":format!("{id}.png")});
        assert!(image_name(&good).is_some());
        for name in ["../outside.png","C:\\outside.png","index.json","safe.png:stream","CON.png"] {
            let row=json!({"Id":id, "ImagePath":name});
            assert!(image_name(&row).is_none());
        }
    }
}

unsafe fn choose(window: HWND) -> Result<(), String> {
    let folder = folder().map_err(|e| e.to_string())?;
    let rows = load(&folder).map_err(|e| e.to_string())?;
    if rows.is_empty() { report(window, "剪贴板历史为空。复制图片或文字后即可在这里查看。"); return Ok(()); }
    let menu = CreatePopupMenu();
    if menu.is_null() { return Err(std::io::Error::last_os_error().to_string()); }
    let mut ids = Vec::new();
    for (images, group) in [(true, "图片"), (false, "文字")] {
        let list = CreatePopupMenu();
        if list.is_null() { continue; }
        let mut count = 0;
        for pinned in [true,false] {
            for row in rows.iter().filter(|r| (image_name(r).is_some() == images) && (r["Pinned"] == true) == pinned) {
                let group = CreatePopupMenu();
                if group.is_null() { continue; }
                let id = 10 + ids.len() * 5;
                ids.push(row["Id"].as_str().unwrap().to_owned());
                AppendMenuW(group, MF_STRING, id, wide("复制").as_ptr());
                AppendMenuW(group, MF_STRING, id+1, wide(if pinned {"取消固定"} else {"固定这条记录"}).as_ptr());
                AppendMenuW(group, MF_STRING, id+2, wide("贴到桌面").as_ptr());
                if images { AppendMenuW(group, MF_STRING, id+4, wide("编辑标注").as_ptr()); }
                AppendMenuW(group, MF_STRING, id+3, wide("删除").as_ptr());
                let label = if let Some(text) = row["Text"].as_str() {
                    text.chars().take(48).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>()
                } else { format!("图片 {}", row["Date"].as_str().unwrap_or("")) };
                let label = format!("{}{}", if pinned {"★ "} else {""}, label.replace('&', "&&"));
                AppendMenuW(list, MF_POPUP, group as usize, wide(&label).as_ptr());
                count += 1;
            }
        }
        if count == 0 { DestroyMenu(list); }
        else { AppendMenuW(menu, MF_POPUP, list as usize, wide(&format!("{group} ({count})")).as_ptr()); }
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, 1, wide("清空未固定的记录").as_ptr());
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    SetForegroundWindow(window);
    let action = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, cursor.x, cursor.y, 0, window, null());
    DestroyMenu(menu);
    if action == 0 { return Ok(()); }
    let mut rows = load(&folder).map_err(|e| e.to_string())?;
    if action == 1 {
        if MessageBoxW(window, wide("清空所有未固定的剪贴板记录？").as_ptr(), wide("TapSnap").as_ptr(), MB_YESNO | MB_DEFBUTTON2) == IDYES {
            let (kept, removed): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r["Pinned"] == true);
            persist(&folder, kept, &removed).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let action = action as usize - 10;
    let Some(id) = ids.get(action / 5) else { return Ok(()) };
    let Some(index) = rows.iter().position(|r| r["Id"].as_str() == Some(id)) else { return Ok(()) };
    let row = &rows[index];
    match action % 5 {
        0 => {
            if let Some(name) = image_name(row) { copy_image(&read_image(&folder.join(name))?, window)?; }
            else if let Some(text) = row["Text"].as_str() { copy_unicode(text, window)?; }
            LAST_SEQUENCE.set(Some(GetClipboardSequenceNumber()));
        }
        1 => {
            rows[index]["Pinned"] = json!(row["Pinned"] != true);
            persist(&folder, rows, &[]).map_err(|e| e.to_string())?;
        }
        2 => {
            let content = if let Some(name)=image_name(row) { Content::Image(read_image(&folder.join(name))?) }
                else { Content::Text(row["Text"].as_str().ok_or("历史记录缺少文字")?.to_owned()) };
            crate::pin::show_content(content)?;
        }
        4 => {
            if let Some(name)=image_name(row){crate::desktop::edit_image(read_image(&folder.join(name))?)?;}
        }
        _ => {
            let removed = rows.remove(index);
            persist(&folder, rows, &[removed]).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
