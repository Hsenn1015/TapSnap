use crate::pixels::{Frame, Rect};
use std::ffi::{c_void, OsString};
use std::fs;
use std::io::{self, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, CURSORINFO, CURSOR_SHOWING,
    DI_NORMAL, ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};

fn last_error(action: &str) -> String {
    format!("{action}：{}", io::Error::last_os_error())
}

fn bitmap_header(width: i32, height: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { zeroed() }
    }
}

struct CaptureSurface {
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Drop for CaptureSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.memory, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.memory.is_null() {
                DeleteDC(self.memory);
            }
            if !self.screen.is_null() {
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }
}

pub fn snapshot() -> Result<Frame, String> {
    let _windows = crate::capture_windows::CaptureWindows::prepare();
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        capture_at(x, y, width, height, false)
    }
}

pub fn snapshot_region(rect: Rect) -> Result<Frame, String> {
    let _windows = crate::capture_windows::CaptureWindows::prepare();
    snapshot_recording(rect, false)
}

pub fn snapshot_recording(rect: Rect, cursor: bool) -> Result<Frame, String> {
    let width = rect.right.checked_sub(rect.left).ok_or("截图区域太大。")?;
    let height = rect.bottom.checked_sub(rect.top).ok_or("截图区域太大。")?;
    capture_at(rect.left, rect.top, width, height, cursor)
}

unsafe fn draw_cursor(dc: HDC, x: i32, y: i32) {
    let mut cursor = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..zeroed()
    };
    if GetCursorInfo(&mut cursor) == 0 || cursor.flags & CURSOR_SHOWING == 0 {
        return;
    }
    let mut icon: ICONINFO = zeroed();
    if GetIconInfo(cursor.hCursor, &mut icon) == 0 {
        return;
    }
    DrawIconEx(
        dc,
        cursor.ptScreenPos.x - x - icon.xHotspot as i32,
        cursor.ptScreenPos.y - y - icon.yHotspot as i32,
        cursor.hCursor,
        0,
        0,
        0,
        null_mut(),
        DI_NORMAL,
    );
    if !icon.hbmMask.is_null() {
        DeleteObject(icon.hbmMask);
    }
    if !icon.hbmColor.is_null() {
        DeleteObject(icon.hbmColor);
    }
}

fn capture_at(x: i32, y: i32, width: i32, height: i32, cursor: bool) -> Result<Frame, String> {
    capture_with(x, y, width, height, |screen, memory| unsafe {
        if BitBlt(
            memory,
            0,
            0,
            width,
            height,
            screen,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        ) == 0
        {
            return Err(last_error("读取屏幕像素失败"));
        }
        if cursor {
            draw_cursor(memory, x, y);
        }
        Ok(())
    })
}

pub(crate) fn print_window(hwnd: HWND, outer: Rect) -> Result<Frame, String> {
    let w = outer.right.checked_sub(outer.left).ok_or("窗口宽度无效")?;
    let h = outer.bottom.checked_sub(outer.top).ok_or("窗口高度无效")?;
    if w <= 0 || h <= 0 || Frame::byte_len(w as u32, h as u32).is_none_or(|n| n > 512 * 1024 * 1024)
    {
        return Err("窗口尺寸无效".into());
    }
    capture_with(outer.left, outer.top, w, h, |_, memory| unsafe {
        if windows_sys::Win32::Storage::Xps::PrintWindow(hwnd, memory, 2) == 0 {
            Err(last_error("无法绘制窗口内容"))
        } else {
            Ok(())
        }
    })
}

fn capture_with(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    draw: impl FnOnce(HDC, HDC) -> Result<(), String>,
) -> Result<Frame, String> {
    if width <= 0 || height <= 0 {
        return Err("没有可用的截图区域。".into());
    }
    unsafe {
        let len = Frame::byte_len(width as u32, height as u32)
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or("屏幕图像太大。")?;

        let mut surface = CaptureSurface {
            screen: GetDC(null_mut()),
            memory: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
        };
        if surface.screen.is_null() {
            return Err(last_error("获取桌面失败"));
        }
        surface.memory = CreateCompatibleDC(surface.screen);
        if surface.memory.is_null() {
            return Err(last_error("创建截图设备上下文失败"));
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = bitmap_header(width, -height);
        let mut data: *mut c_void = null_mut();
        surface.bitmap = CreateDIBSection(
            surface.screen,
            &info,
            DIB_RGB_COLORS,
            &mut data,
            null_mut(),
            0,
        );
        if surface.bitmap.is_null() || data.is_null() {
            return Err(last_error("创建截图缓冲区失败"));
        }
        let previous = SelectObject(surface.memory, surface.bitmap);
        if previous.is_null() || previous as isize == -1 {
            return Err(last_error("加载截图缓冲区失败"));
        }
        surface.previous = previous;
        draw(surface.screen, surface.memory)?;
        if GdiFlush() == 0 {
            return Err(last_error("刷新截图像素失败"));
        }
        let mut bgra = std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec();
        // BI_RGB defines the fourth byte as reserved. Normalise it before PNG or clipboard export.
        for pixel in bgra.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        Ok(Frame {
            x,
            y,
            width: width as u32,
            height: height as u32,
            bgra,
        })
    }
}

fn validate(frame: &Frame) -> Result<(), String> {
    if frame.width == 0
        || frame.height == 0
        || frame.width > i32::MAX as u32
        || frame.height > i32::MAX as u32
        || Frame::byte_len(frame.width, frame.height) != Some(frame.bgra.len())
    {
        return Err("截图数据不完整。".into());
    }
    Ok(())
}

pub(crate) fn encode_png(frame: &Frame) -> Result<Vec<u8>, String> {
    validate(frame)?;
    let mut output = Vec::new();
    {
        let alpha = frame.bgra.chunks_exact(4).any(|p| p[3] != 255);
        let channels = if alpha { 4 } else { 3 };
        let mut encoder = png::Encoder::new(&mut output, frame.width, frame.height);
        encoder.set_color(if alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        let mut stream = writer.stream_writer().map_err(|error| error.to_string())?;
        let mut rgb = vec![0; frame.width as usize * channels];
        for row in frame.bgra.chunks_exact(frame.width as usize * 4) {
            for (input, dst) in row.chunks_exact(4).zip(rgb.chunks_exact_mut(channels)) {
                dst[..3].copy_from_slice(&[input[2], input[1], input[0]]);
                if alpha {
                    dst[3] = input[3];
                }
            }
            stream.write_all(&rgb).map_err(|error| error.to_string())?;
        }
        stream.finish().map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
    }
    Ok(output)
}

struct ClipboardMemory(HGLOBAL);

impl ClipboardMemory {
    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::fill(bytes.len(), |memory| memory.copy_from_slice(bytes))
    }

    fn fill(length: usize, write: impl FnOnce(&mut [u8])) -> Result<Self, String> {
        unsafe {
            let memory = Self(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, length));
            if memory.0.is_null() {
                return Err(last_error("无法分配剪贴板空间"));
            }
            let destination = GlobalLock(memory.0);
            if destination.is_null() {
                return Err(last_error("无法写入剪贴板缓冲区"));
            }
            write(std::slice::from_raw_parts_mut(destination.cast(), length));
            GlobalUnlock(memory.0);
            Ok(memory)
        }
    }

    fn publish(mut self, format: u32) -> Result<(), String> {
        unsafe {
            if SetClipboardData(format, self.0).is_null() {
                return Err(last_error("写入剪贴板失败"));
            }
        }
        self.0 = null_mut(); // Windows now owns this allocation.
        Ok(())
    }
}

impl Drop for ClipboardMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
}

struct Clipboard;

impl Clipboard {
    fn open_for_write(owner: HWND) -> Result<Self, String> {
        if owner.is_null() {
            return Err("写入剪贴板需要一个有效的窗口。".into());
        }
        for attempt in 0..6 {
            if unsafe { OpenClipboard(owner) } != 0 {
                let clipboard = Self;
                if unsafe { EmptyClipboard() } == 0 {
                    return Err(last_error("清空剪贴板失败"));
                }
                return Ok(clipboard);
            }
            if attempt < 5 {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        Err(last_error("无法打开剪贴板"))
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

pub fn copy_image(frame: &Frame, owner: HWND) -> Result<(), String> {
    let png = ClipboardMemory::from_bytes(&encode_png(frame)?)?;
    let header = bitmap_header(frame.width as i32, frame.height as i32);
    let header_bytes = unsafe {
        std::slice::from_raw_parts(
            (&header as *const BITMAPINFOHEADER).cast::<u8>(),
            size_of::<BITMAPINFOHEADER>(),
        )
    };
    // Write bottom-up rows directly into the clipboard allocation to avoid another
    // full screenshot-sized temporary during a high-resolution copy.
    let bitmap = ClipboardMemory::fill(header_bytes.len() + frame.bgra.len(), |buffer| {
        let (header, pixels) = buffer.split_at_mut(header_bytes.len());
        header.copy_from_slice(header_bytes);
        let stride = frame.width as usize * 4;
        for (dst, src) in pixels
            .chunks_exact_mut(stride)
            .zip(frame.bgra.rchunks_exact(stride))
        {
            dst.copy_from_slice(src);
        }
    })?;
    let png_format = unsafe { RegisterClipboardFormatW([80, 78, 71, 0].as_ptr()) };
    if png_format == 0 {
        return Err(last_error("注册 PNG 剪贴板格式失败"));
    }
    let _clipboard = Clipboard::open_for_write(owner)?;
    png.publish(png_format)?;
    bitmap.publish(CF_DIB.into())
}

pub(crate) fn copy_unicode(text: &str, owner: HWND) -> Result<(), String> {
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let memory = ClipboardMemory::from_bytes(&bytes)?;
    let _clipboard = Clipboard::open_for_write(owner)?;
    memory.publish(CF_UNICODETEXT.into())
}

pub(crate) fn copy_file(path: &Path, owner: HWND) -> Result<(), String> {
    let gif = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
    {
        let data = fs::read(path).map_err(|e| e.to_string())?;
        let format = unsafe { RegisterClipboardFormatW(windows_sys::w!("GIF")) };
        if format == 0 {
            return Err(last_error("注册 GIF 剪贴板格式失败"));
        }
        Some((format, ClipboardMemory::from_bytes(&data)?))
    } else {
        None
    };
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        fWide: 1,
        ..unsafe { zeroed() }
    };
    let mut bytes = unsafe {
        std::slice::from_raw_parts(
            (&header as *const DROPFILES).cast::<u8>(),
            size_of::<DROPFILES>(),
        )
    }
    .to_vec();
    bytes.extend(
        path.as_os_str()
            .encode_wide()
            .chain([0, 0])
            .flat_map(u16::to_le_bytes),
    );
    let memory = ClipboardMemory::from_bytes(&bytes)?;
    let _clipboard = Clipboard::open_for_write(owner)?;
    memory.publish(CF_HDROP.into())?;
    if let Some((format, content)) = gif {
        content.publish(format)?;
    }
    Ok(())
}

pub(crate) fn choose_output(
    owner: HWND,
    basename: &str,
    filter: &str,
    extension: &str,
) -> Result<Option<PathBuf>, String> {
    Ok(choose_output_type(owner, basename, filter, extension, 1)?.map(|(path, _)| path))
}

#[path = "print.rs"]
mod print;
pub(crate) use print::print_image;

pub(crate) fn choose_output_type(
    owner: HWND,
    basename: &str,
    filter: &str,
    extension: &str,
    default_filter: u32,
) -> Result<Option<(PathBuf, u32)>, String> {
    let mut name = vec![0u16; 32_768];
    for (slot, value) in name.iter_mut().zip(basename.encode_utf16()) {
        *slot = value;
    }
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let extension: Vec<u16> = extension.encode_utf16().chain([0]).collect();
    let mut dialog: OPENFILENAMEW = unsafe { zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = owner;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = default_filter;
    dialog.lpstrFile = name.as_mut_ptr();
    dialog.nMaxFile = name.len() as u32;
    dialog.lpstrDefExt = extension.as_ptr();
    dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
    if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("保存对话框失败 (0x{error:X})。"))
        };
    }
    let end = name
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(name.len());
    Ok(Some((
        PathBuf::from(OsString::from_wide(&name[..end])),
        dialog.nFilterIndex,
    )))
}

pub fn save_image(frame: &Frame, owner: HWND) -> Result<bool, String> {
    const FILTER: &str = "PNG 图片\0*.png\0JPEG 图片\0*.jpg;*.jpeg\0WebP 图片\0*.webp\0BMP 图片\0*.bmp\0TIFF 图片\0*.tiff;*.tif\0GIF 图片\0*.gif\0HEIC 图片（需要系统编码器）\0*.heic;*.heif\0AVIF 图片\0*.avif\0\0";
    let Some(path) = choose_output(owner, "TapSnap", FILTER, "png")? else {
        return Ok(false);
    };
    save_image_to_path(frame, &path)?;
    Ok(true)
}

pub fn save_image_to_path(frame: &Frame, path: &Path) -> Result<(), String> {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    write_atomic(path, &encode_image(frame, &extension)?)
}

pub(crate) fn encode_image(frame: &Frame, extension: &str) -> Result<Vec<u8>, String> {
    let bytes = match extension {
        "png" => encode_png(frame)?,
        "webp" => {
            validate(frame)?;
            let mut rgba = frame.bgra.clone();
            for pixel in rgba.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            let mut bytes = Vec::new();
            image_webp::WebPEncoder::new(&mut bytes)
                .encode(
                    &rgba,
                    frame.width,
                    frame.height,
                    image_webp::ColorType::Rgba8,
                )
                .map_err(|e| e.to_string())?;
            bytes
        }
        "avif" => {
            validate(frame)?;
            let rgba: Vec<_> = frame
                .bgra
                .chunks_exact(4)
                .map(|p| ravif::RGBA8::new(p[2], p[1], p[0], p[3]))
                .collect();
            ravif::Encoder::new()
                .with_quality(92.0)
                .with_alpha_quality(100.0)
                .with_bit_depth(ravif::BitDepth::Eight)
                .with_speed(10)
                .encode_rgba(ravif::Img::new(
                    &rgba,
                    frame.width as usize,
                    frame.height as usize,
                ))
                .map_err(|error| format!("无法编码 AVIF 图片：{error}"))?
                .avif_file
        }
        "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "gif" | "heic" | "heif" => {
            validate(frame)?;
            imaging_worker(|| encode_system_image(frame, extension))?
        }
        _ => return Err("请选择支持的图片扩展名。".into()),
    };
    Ok(bytes)
}

pub(crate) fn imaging_worker<T: Send>(
    f: impl FnOnce() -> windows::core::Result<T> + Send,
) -> Result<T, String> {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    std::thread::scope(|s| {
        s.spawn(|| {
            unsafe {
                RoInitialize(RO_INIT_MULTITHREADED)?;
            }
            let result = f();
            unsafe {
                RoUninitialize();
            }
            result
        })
        .join()
    })
    .map_err(|_| "图像处理线程已退出。")?
    .map_err(|e| e.to_string())
}

fn encode_system_image(frame: &Frame, extension: &str) -> windows::core::Result<Vec<u8>> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat};
    use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
    let encoder_id = match extension {
        "jpg" | "jpeg" => BitmapEncoder::JpegEncoderId()?,
        "bmp" => BitmapEncoder::BmpEncoderId()?,
        "tiff" | "tif" => BitmapEncoder::TiffEncoderId()?,
        "gif" => BitmapEncoder::GifEncoderId()?,
        "heic" | "heif" => BitmapEncoder::HeifEncoderId()?,
        _ => {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                "不支持的图片格式。",
            ))
        }
    };
    let stream = InMemoryRandomAccessStream::new()?;
    let encoder = BitmapEncoder::CreateAsync(encoder_id, &stream)?.get()?;
    let alpha = if matches!(extension, "tif" | "tiff" | "gif") {
        BitmapAlphaMode::Straight
    } else {
        BitmapAlphaMode::Ignore
    };
    encoder.SetPixelData(
        BitmapPixelFormat::Bgra8,
        alpha,
        frame.width,
        frame.height,
        96.0,
        96.0,
        &frame.bgra,
    )?;
    encoder.FlushAsync()?.get()?;
    let size = u32::try_from(stream.Size()?).map_err(|_| {
        windows::core::Error::new(windows::Win32::Foundation::E_BOUNDS, "图像太大。")
    })?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

pub fn read_image(path: &Path) -> Result<Frame, String> {
    decode_image(path, None)
}

pub(crate) fn thumbnail(path: &Path, max: u32) -> Result<Frame, String> {
    if max == 0 {
        return Err("缩略图最长边必须大于零。".into());
    }
    decode_image(path, Some(max))
}

fn decode_image(path: &Path, max: Option<u32>) -> Result<Frame, String> {
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    };
    use windows::Storage::StorageFile;
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    imaging_worker(|| {
        let file =
            StorageFile::GetFileFromPathAsync(&windows::core::HSTRING::from(path.as_path()))?
                .get()?;
        let stream = file.OpenReadAsync()?.get()?;
        let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let width = decoder.OrientedPixelWidth()?;
        let height = decoder.OrientedPixelHeight()?;
        if !(1..=512 * 1024 * 1024).contains(&Frame::byte_len(width, height).unwrap_or(usize::MAX))
        {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_BOUNDS,
                "图片超过 512 MB 的贴图大小限制。",
            ));
        }
        let transform = BitmapTransform::new()?;
        let longest = width.max(height);
        let (width, height) = if let Some(max) = max.filter(|&max| max < longest) {
            let scale = |n: u32| (u64::from(n) * u64::from(max) / u64::from(longest)).max(1) as u32;
            // The decoder applies scaling before EXIF orientation.
            transform.SetScaledWidth(scale(decoder.PixelWidth()?))?;
            transform.SetScaledHeight(scale(decoder.PixelHeight()?))?;
            (scale(width), scale(height))
        } else {
            (width, height)
        };
        let data = decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Straight,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::ColorManageToSRgb,
            )?
            .get()?;
        let bgra = data.DetachPixelData()?.to_vec();
        if Frame::byte_len(width, height) != Some(bgra.len()) {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_UNEXPECTED,
                "读取的图像尺寸不匹配。",
            ));
        }
        Ok(Frame {
            x: 0,
            y: 0,
            width,
            height,
            bgra,
        })
    })
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Write beside the target so replacing an existing screenshot is one filesystem operation.
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    temporary
        .write_all(bytes)
        .and_then(|()| temporary.flush())
        .map_err(|e| e.to_string())?;
    temporary
        .persist(path)
        .map(drop)
        .map_err(|e| format!("保存截图失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Frame {
        Frame {
            x: -10,
            y: 0,
            width: 2,
            height: 2,
            bgra: vec![
                1, 90, 230, 255, 2, 70, 130, 255, 3, 50, 60, 255, 4, 30, 30, 255,
            ],
        }
    }

    #[test]
    fn native_png_and_tiff_round_trip_preserves_pixel_order() {
        let dir = tempfile::tempdir().unwrap();
        let frame = fixture();
        for name in ["截图.png", "截图.tiff"] {
            let path = dir.path().join(name);
            save_image_to_path(&frame, &path).unwrap();
            let decoded = read_image(&path).unwrap();
            assert_eq!((decoded.width, decoded.height), (2, 2));
            assert_eq!(decoded.bgra, frame.bgra);
        }
    }

    #[test]
    fn history_thumbnail_preserves_orientation_and_limits_the_longest_edge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("竖图.png");
        let image = Frame {
            x: 0,
            y: 0,
            width: 12,
            height: 36,
            bgra: [1, 34, 180, 255].repeat(12 * 36),
        };
        save_image_to_path(&image, &path).unwrap();
        let preview = thumbnail(&path, 18).unwrap();
        assert_eq!((preview.width, preview.height), (6, 18));
        assert_eq!(preview.bgra.len(), 6 * 18 * 4);
        assert_eq!(&preview.bgra[..4], &[1, 34, 180, 255]);
    }

    #[test]
    fn clipboard_history_png_retains_transparency() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("透明.png");
        let mut frame = fixture();
        frame.bgra[3] = 128;
        save_image_to_path(&frame, &path).unwrap();
        let decoded = read_image(&path).unwrap();
        assert_eq!(decoded.bgra[3], 128);
    }

    #[test]
    fn png_jpeg_gif_bmp_and_webp_have_their_actual_container_signatures() {
        let dir = tempfile::tempdir().unwrap();
        let frame = fixture();
        for (name, signature) in [
            ("a.png", &b"\x89PNG"[..]),
            ("a.jpg", b"\xff\xd8"),
            ("a.bmp", b"BM"),
            ("a.gif", b"GIF"),
            ("a.webp", b"RIFF"),
        ] {
            let path = dir.path().join(name);
            save_image_to_path(&frame, &path).unwrap();
            assert!(fs::read(path).unwrap().starts_with(signature));
        }
    }

    #[test]
    fn bundled_avif_encoder_writes_independently_parseable_color_and_alpha_items() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("透明.avif");
        let mut frame = fixture();
        frame.bgra[3] = 96;
        save_image_to_path(&frame, &path).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let parsed = avif_parse::read_avif(&mut bytes.as_slice()).unwrap();
        let metadata = parsed.primary_item_metadata().unwrap();
        assert_eq!(
            (
                metadata.max_frame_width.get(),
                metadata.max_frame_height.get()
            ),
            (2, 2)
        );
        assert!(parsed.alpha_item.is_some());
        assert!(!parsed.primary_item.is_empty());
    }

    #[test]
    fn failed_encoding_preserves_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("已有.png");
        fs::write(&path, b"existing screenshot").unwrap();
        let mut frame = fixture();
        frame.bgra.pop();
        assert!(save_image_to_path(&frame, &path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"existing screenshot");
    }
}
