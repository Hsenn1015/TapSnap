use crate::capture::{copy_image, copy_unicode, read_image, save_image_to_path};
use crate::desktop::{report, wide};
#[path = "history_view.rs"]
mod view;
use crate::pixels::Frame;
use crate::settings::{directory, read_json, write_json};
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
pub(crate) use view::intercept;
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

pub(crate) enum Content {
    Image(Frame),
    Text(String),
}

fn folder() -> io::Result<PathBuf> {
    Ok(directory()?.join("Clipboard"))
}

fn image_name(row: &Value) -> Option<&str> {
    let name = row["ImagePath"].as_str()?;
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return None;
    }
    let file = Path::new(name);
    if !file.extension()?.to_str()?.eq_ignore_ascii_case("png") {
        return None;
    }
    let stem = file
        .file_stem()?
        .to_str()?
        .split('.')
        .next()?
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    (!device).then_some(name)
}

fn load(folder: &Path) -> io::Result<Vec<Value>> {
    let data = match read_json(&folder.join("index.json")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let Value::Array(rows) = data else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    if rows.iter().any(|row| {
        !row.is_object()
            || row["Id"].as_str().is_none()
            || (!row["ImagePath"].is_null() && image_name(row).is_none())
            || (row["ImagePath"].is_null() && row["Text"].as_str().is_none())
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "剪贴板历史索引格式有误",
        ));
    }
    Ok(rows)
}

fn persist(folder: &Path, rows: Vec<Value>, removed: &[Value]) -> io::Result<()> {
    let data = Value::Array(rows);
    write_json(&folder.join("index.json"), &data)?;
    for row in removed {
        if let Some(name) = image_name(row) {
            if !data
                .as_array()
                .unwrap()
                .iter()
                .any(|other| image_name(other).is_some_and(|n| n.eq_ignore_ascii_case(name)))
            {
                let _ = fs::remove_file(folder.join(name));
            }
        }
    }
    Ok(())
}

fn size(folder: &Path, row: &Value) -> u64 {
    if let Some(name) = image_name(row) {
        fs::metadata(folder.join(name)).map_or(0, |m| m.len())
    } else {
        row["Text"]
            .as_str()
            .map_or(0, |s| 2 * s.encode_utf16().count() as u64)
    }
}

fn trim(folder: &Path, rows: &mut Vec<Value>) -> Vec<Value> {
    let mut total: u64 = rows.iter().map(|r| size(folder, r)).sum();
    let mut removed = Vec::new();
    while !rows.is_empty() && (rows.len() > MAX_COUNT || total > MAX_BYTES) {
        let i = rows
            .iter()
            .rposition(|r| r["Pinned"] != true)
            .unwrap_or(rows.len() - 1);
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
    let id = format!(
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
    );
    let time: SYSTEMTIME = unsafe {
        let mut time = zeroed();
        GetSystemTime(&mut time);
        time
    };
    let date = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        time.wMilliseconds
    );
    let (name, text) = match content {
        Content::Image(frame) => {
            let name = format!("{id}.png");
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            save_image_to_path(&frame, &folder.join(&name))?;
            (Some(name), None)
        }
        Content::Text(s) => {
            if rows.first().and_then(|r| r["Text"].as_str()) == Some(&s) {
                return Ok(());
            }
            (None, Some(s))
        }
    };
    rows.insert(
        0,
        json!({"Id":id, "Date":date, "Text":text, "ImagePath":name, "Pinned":false}),
    );
    let removed = trim(&folder, &mut rows);
    if let Err(error) = persist(&folder, rows, &removed) {
        if let Some(name) = name {
            let _ = fs::remove_file(folder.join(name));
        }
        return Err(error.to_string());
    }
    Ok(())
}

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

// Only HGLOBAL clipboard formats can be passed here. The span is valid until
// GlobalUnlock and is never retained across an exit from this function.
unsafe fn data<T>(format: u32, cap: usize, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let handle = GetClipboardData(format);
    if handle.is_null() {
        return None;
    }
    let size = GlobalSize(handle);
    if size == 0 || size > cap {
        return None;
    }
    let ptr = GlobalLock(handle);
    if ptr.is_null() {
        return None;
    }
    let result = read(std::slice::from_raw_parts(ptr.cast(), size));
    GlobalUnlock(handle);
    result
}

unsafe fn bitmap() -> Option<Frame> {
    let handle = GetClipboardData(CF_BITMAP.into());
    if handle.is_null() {
        return None;
    }
    let mut info: BITMAP = zeroed();
    if GetObjectW(
        handle,
        size_of::<BITMAP>() as i32,
        (&mut info as *mut BITMAP).cast(),
    ) == 0
        || info.bmWidth <= 0
        || info.bmHeight <= 0
        || info.bmWidth as u64 * info.bmHeight as u64 > MAX_IMAGE_PIXELS
    {
        return None;
    }
    let (width, height) = (info.bmWidth as u32, info.bmHeight as u32);
    let mut format: BITMAPINFO = zeroed();
    format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    format.bmiHeader.biWidth = width as i32;
    format.bmiHeader.biHeight = -(height as i32);
    format.bmiHeader.biPlanes = 1;
    format.bmiHeader.biBitCount = 32;
    format.bmiHeader.biCompression = BI_RGB;
    let mut bgra = vec![0; Frame::byte_len(width, height)?];
    let dc = GetDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let rows = GetDIBits(
        dc,
        handle,
        0,
        height,
        bgra.as_mut_ptr().cast(),
        &mut format,
        DIB_RGB_COLORS,
    );
    ReleaseDC(null_mut(), dc);
    if rows != height as i32 {
        return None;
    }
    for pixel in bgra.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Some(Frame {
        x: 0,
        y: 0,
        width,
        height,
        bgra,
    })
}

fn png_image(bytes: &[u8]) -> Option<Frame> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).ok()?;
    let mut bgra = Vec::with_capacity(Frame::byte_len(width, height)?);
    use png::ColorType::*;
    let channels = info.color_type.samples();
    for p in pixels[..info.buffer_size()].chunks_exact(channels) {
        match info.color_type {
            Rgb => bgra.extend_from_slice(&[p[2], p[1], p[0], 255]),
            Rgba => bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]]),
            Grayscale => bgra.extend_from_slice(&[p[0], p[0], p[0], 255]),
            GrayscaleAlpha => bgra.extend_from_slice(&[p[0], p[0], p[0], p[1]]),
            Indexed => return None,
        }
    }
    if bgra.len() != Frame::byte_len(width, height)? {
        return None;
    }
    Some(Frame {
        x: 0,
        y: 0,
        width,
        height,
        bgra,
    })
}

unsafe fn read_clipboard(for_history: bool) -> Option<Content> {
    let exclude =
        RegisterClipboardFormatW(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr());
    let include = RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr());
    if for_history
        && (IsClipboardFormatAvailable(exclude) != 0
            || (IsClipboardFormatAvailable(include) != 0
                && data(include, 64, |b| {
                    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?) == 0)
                })
                .unwrap_or(true)))
    {
        return None;
    }
    let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
    if IsClipboardFormatAvailable(png) != 0 {
        if let Some(frame) = data(png, MAX_BYTES as usize, png_image) {
            return Some(Content::Image(frame));
        }
    }
    if IsClipboardFormatAvailable(CF_BITMAP.into()) != 0 {
        if let Some(frame) = bitmap() {
            return Some(Content::Image(frame));
        }
    }
    if IsClipboardFormatAvailable(CF_UNICODETEXT.into()) == 0 {
        return None;
    }
    data(CF_UNICODETEXT.into(), (MAX_TEXT + 8) * 2, |bytes| {
        let chars: Vec<_> = bytes
            .chunks_exact(2)
            .map(|s| u16::from_le_bytes([s[0], s[1]]))
            .take_while(|u| *u != 0)
            .collect();
        if chars.is_empty() || chars.len() > MAX_TEXT {
            None
        } else {
            Some(Content::Text(String::from_utf16_lossy(&chars)))
        }
    })
}

pub(crate) fn current(window: HWND) -> Result<Content, String> {
    unsafe {
        if OpenClipboard(window) == 0 {
            return Err("剪贴板暂时被占用".into());
        }
        let _guard = Clipboard;
        read_clipboard(false).ok_or_else(|| "剪贴板没有可贴的图片或文字".into())
    }
}

unsafe extern "system" fn retry(window: HWND, _: u32, _: usize, _: u32) {
    KillTimer(window, RETRY_TIMER);
    changed(window);
}

pub fn changed(window: HWND) {
    unsafe {
        let sequence = GetClipboardSequenceNumber();
        if LAST_SEQUENCE.get() == Some(sequence) {
            return;
        }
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
        if let Some(content) = content {
            if add(content).is_ok() {
                view::notify();
            }
        }
    }
}

pub fn show(window: HWND) {
    if let Err(error) = unsafe { view::open(window, false) } {
        report(window, &error);
    }
}

pub fn gallery(window: HWND) {
    if let Err(error) = unsafe { view::open(window, true) } {
        report(window, &error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_existing_index_and_retains_pinned_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let mut rows: Vec<_> = (0..=MAX_COUNT)
            .map(|i| {
                json!({
                    "Id":i.to_string(), "Text":format!("text {i}"), "Date":"2026-12-05",
                    "ImagePath":null, "Pinned":i == MAX_COUNT, "FutureField":"preserved"
                })
            })
            .collect();
        let removed = trim(tmp.path(), &mut rows);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0]["Id"], (MAX_COUNT - 1).to_string());
        persist(tmp.path(), rows, &removed).unwrap();
        let loaded = load(tmp.path()).unwrap();
        assert_eq!(loaded.len(), MAX_COUNT);
        assert_eq!(loaded.last().unwrap()["FutureField"], "preserved");
        assert!(loaded.last().unwrap()["Pinned"].as_bool().unwrap());
    }

    #[test]
    fn rejects_damaged_indices_and_unsafe_image_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let index = tmp.path().join("index.json");
        fs::write(&index, b"[").unwrap();
        assert!(load(tmp.path()).is_err());
        assert_eq!(fs::read(&index).unwrap(), b"[");
        let id = "b61a89cc-f024-4bcb-9468-22b8bd430d69";
        let good = json!({"Id":id, "ImagePath":format!("{id}.png")});
        assert!(image_name(&good).is_some());
        for name in [
            "../outside.png",
            "C:\\outside.png",
            "index.json",
            "safe.png:stream",
            "CON.png",
        ] {
            let row = json!({"Id":id, "ImagePath":name});
            assert!(image_name(&row).is_none());
        }
    }
}
