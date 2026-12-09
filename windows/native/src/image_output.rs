use crate::{capture, pixels::Frame};
use std::{
    borrow::Cow,
    mem,
    path::PathBuf,
    ptr,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        WindowsAndMessaging::*,
    },
};
#[path = "image_output_pixels.rs"]
mod pixels;
use super::{report, wide};
use pixels::Axis;

const AXIS: i32 = 540;
const TARGET: i32 = 541;
const FORMAT: i32 = 542;
const SWAP: i32 = 543;
const STATUS: i32 = 544;
const REFRESH: usize = 545;
const POLL: usize = 546;
const FORMATS: &[&str] = &["png", "jpg", "webp", "avif", "heic", "tiff", "bmp", "gif"];
#[derive(Clone, Copy)]
enum Request {
    Export(Axis, u32, usize),
    Combine(bool, bool),
}
enum Output {
    File { bytes: Vec<u8>, index: usize },
    Image(Frame),
}
struct Product {
    thumb: Frame,
    output: Output,
    size: (u32, u32),
}
struct Panel {
    first: Arc<Frame>,
    second: Option<Arc<Frame>>,
    swapped: bool,
    version: Arc<AtomicU64>,
    rx: Option<Receiver<(u64, Result<Product, String>)>>,
    product: Option<Product>,
    waiting: bool,
    accepted: bool,
    ready: bool,
    folder: Option<PathBuf>,
}
fn preview(image: &Frame, check: &impl Fn() -> bool) -> Result<Frame, String> {
    let scale = (720. / f64::from(image.width))
        .min(360. / f64::from(image.height))
        .min(1.);
    let size = (
        (f64::from(image.width) * scale).round().max(1.) as u32,
        (f64::from(image.height) * scale).round().max(1.) as u32,
    );
    let mut thumb = pixels::resize(image, size, check)?;
    for (i, p) in thumb.bgra.chunks_exact_mut(4).enumerate() {
        let alpha = u32::from(p[3]);
        if alpha < 255 {
            let x = i % size.0 as usize;
            let y = i / size.0 as usize;
            let bg = if (x / 8 + y / 8) % 2 == 0 { 242 } else { 214 };
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * alpha + bg * (255 - alpha) + 127) / 255) as u8
            }
            p[3] = 255;
        }
    }
    Ok(thumb)
}
fn generate(
    first: &Frame,
    second: Option<&Frame>,
    request: Request,
    check: impl Fn() -> bool,
) -> Result<Product, String> {
    match request {
        Request::Export(axis, n, index) => {
            let size = pixels::dimensions(first, axis, n)?;
            let output = if size == (first.width, first.height) {
                Cow::Borrowed(first)
            } else {
                Cow::Owned(pixels::resize(first, size, &check)?)
            };
            let thumb = preview(&output, &check)?;
            if !check() {
                return Err("已取消更新。".into());
            }
            let bytes = capture::encode_image(&output, FORMATS[index])?;
            Ok(Product {
                thumb,
                output: Output::File { bytes, index },
                size,
            })
        }
        Request::Combine(vertical, swapped) => {
            let second = second.ok_or("请先打开第二张图片。")?;
            let (a, b) = if swapped {
                (second, first)
            } else {
                (first, second)
            };
            let output = pixels::join(a, b, vertical)?;
            let size = (output.width, output.height);
            let thumb = preview(&output, &check)?;
            Ok(Product {
                thumb,
                output: Output::Image(output),
                size,
            })
        }
    }
}
unsafe fn axis(h: HWND) -> Axis {
    match SendDlgItemMessageW(h, AXIS, CB_GETCURSEL, 0, 0) {
        0 => Axis::Width,
        1 => Axis::Height,
        _ => Axis::Longest,
    }
}
unsafe fn request(h: HWND, p: &Panel) -> Result<Request, String> {
    if p.second.is_some() {
        return Ok(Request::Combine(
            SendDlgItemMessageW(h, AXIS, CB_GETCURSEL, 0, 0) == 1,
            p.swapped,
        ));
    }
    let mut buf = [0u16; 32];
    let len = GetDlgItemTextW(h, TARGET, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    let n = String::from_utf16_lossy(&buf[..len])
        .parse::<u32>()
        .map_err(|_| "请输入正整数像素尺寸。")?;
    let a = axis(h);
    pixels::dimensions(&p.first, a, n)?;
    let index = SendDlgItemMessageW(h, FORMAT, CB_GETCURSEL, 0, 0) as usize;
    if index >= FORMATS.len() {
        return Err("请选择图片格式。".into());
    }
    Ok(Request::Export(a, n, index))
}
unsafe fn change(h: HWND, p: &mut Panel) {
    if !p.ready {
        return;
    }
    p.version.fetch_add(1, Ordering::Relaxed);
    p.product = None;
    p.waiting = true;
    EnableWindow(GetDlgItem(h, IDOK), 0);
    InvalidateRect(h, ptr::null(), 1);
    let msg = match request(h, p) {
        Ok(_) => "正在生成预览…".to_owned(),
        Err(e) => {
            p.waiting = false;
            e
        }
    };
    SetDlgItemTextW(h, STATUS, wide(&msg).as_ptr());
    if crate::webview_host::has_host(h) {
        crate::webview_host::post_json(
            h,
            &serde_json::json!({ "type": "loading", "status": msg }),
        );
    }
    if SetTimer(h, REFRESH, 140, None) == 0 {
        SetDlgItemTextW(h, STATUS, wide("无法更新预览。").as_ptr());
    }
}
unsafe fn generate_current(h: HWND, p: &mut Panel) {
    if !p.waiting || p.rx.is_some() {
        return;
    }
    p.waiting = false;
    let request = match request(h, p) {
        Ok(r) => r,
        Err(e) => {
            SetDlgItemTextW(h, STATUS, wide(&e).as_ptr());
            return;
        }
    };
    let (tx, rx) = mpsc::channel();
    let token = p.version.clone();
    let version = token.load(Ordering::Relaxed);
    let a = p.first.clone();
    let b = p.second.clone();
    match std::thread::Builder::new()
        .name("TapSnap image output".into())
        .spawn(move || {
            let product = generate(&a, b.as_deref(), request, || {
                token.load(Ordering::Relaxed) == version
            });
            let _ = tx.send((version, product));
        }) {
        Ok(_) => p.rx = Some(rx),
        Err(e) => {
            SetDlgItemTextW(h, STATUS, wide(&e.to_string()).as_ptr());
        }
    }
}
unsafe fn poll(h: HWND, p: &mut Panel) {
    let Some(rx) = &p.rx else { return };
    let answer = match rx.try_recv() {
        Ok(pair) => pair,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => (
            p.version.load(Ordering::Relaxed),
            Err("图像处理线程已退出。".into()),
        ),
    };
    p.rx = None;
    if answer.0 == p.version.load(Ordering::Relaxed) {
        match answer.1 {
            Ok(result) => {
                let (w, height) = result.size;
                let msg = match &result.output {
                    Output::File { bytes, .. } => {
                        let kb = bytes.len() as f64 / 1024.0;
                        let size_str = if kb >= 1024.0 {
                            format!("{:.2} MB", kb / 1024.0)
                        } else {
                            format!("{:.1} KB", kb)
                        };
                        format!("{w} × {height} px · 预计体积 {size_str}（{} 字节）", bytes.len())
                    }
                    Output::Image(_) => format!("合成尺寸 {w} × {height} px"),
                };
                if crate::webview_host::has_host(h) {
                    let data_url = capture::encode_png(&result.thumb)
                        .ok()
                        .map(|b| {
                            use base64::Engine as _;
                            format!(
                                "data:image/png;base64,{}",
                                base64::engine::general_purpose::STANDARD.encode(b)
                            )
                        });
                    crate::webview_host::post_json(
                        h,
                        &serde_json::json!({
                            "type": "preview",
                            "imageDataUrl": data_url,
                            "status": msg,
                            "ready": true,
                        }),
                    );
                }
                p.product = Some(result);
                SetDlgItemTextW(h, STATUS, wide(&msg).as_ptr());
                EnableWindow(GetDlgItem(h, IDOK), 1);
                if !crate::webview_host::has_host(h) {
                    InvalidateRect(h, ptr::null(), 1);
                }
            }
            Err(e) => {
                SetDlgItemTextW(h, STATUS, wide(&e).as_ptr());
                if crate::webview_host::has_host(h) {
                    crate::webview_host::post_json(
                        h,
                        &serde_json::json!({
                            "type": "preview",
                            "status": e,
                            "ready": false,
                        }),
                    );
                }
            }
        }
    }
    generate_current(h, p);
}
unsafe fn save(
    h: HWND,
    bytes: &[u8],
    index: usize,
    folder: Option<&PathBuf>,
) -> Result<bool, String> {
    let extension = FORMATS[index];
    let name = format!("TapSnap.{extension}");
    let name = folder
        .filter(|d| d.is_dir())
        .map(|d| d.join(&name).to_string_lossy().into_owned())
        .unwrap_or(name);
    let filter = format!(
        "{} 图片\0*.{}\0\0",
        extension.to_ascii_uppercase(),
        extension
    );
    let Some(path) = capture::choose_output(h, &name, &filter, extension)? else {
        return Ok(false);
    };
    let chosen = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if chosen != extension
        && !matches!(
            (extension, chosen.as_str()),
            ("jpg", "jpeg") | ("tiff", "tif") | ("heic", "heif")
        )
    {
        return Err(format!("请选择 .{extension} 文件名，或返回切换导出格式。"));
    }
    capture::write_atomic(&path, bytes)?;
    Ok(true)
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            h,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return 1;
    }
    if msg == WM_NCDESTROY {
        crate::webview_host::detach(h);
        return DefWindowProcW(h, msg, w, l);
    }
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Panel;
    if p.is_null() {
        return DefWindowProcW(h, msg, w, l);
    }
    match msg {
        WM_SIZE if crate::webview_host::has_host(h) => {
            crate::webview_host::resize(h);
            0
        }
        WM_PAINT => {
            let mut ps = mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            if !crate::webview_host::has_host(h) {
                if let Some(prod) = &(*p).product {
                    let img = &prod.thumb;
                    let mut rect: RECT = mem::zeroed();
                    GetClientRect(h, &mut rect);
                    let mut info: BITMAPINFO = mem::zeroed();
                    info.bmiHeader = BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: img.width as i32,
                        biHeight: -(img.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..mem::zeroed()
                    };
                    let x = (rect.right - img.width as i32) / 2;
                    let y = 58 + (160 - img.height as i32) / 2;
                    StretchDIBits(
                        dc,
                        x,
                        y,
                        img.width as i32,
                        img.height as i32,
                        0,
                        0,
                        img.width as i32,
                        img.height as i32,
                        img.bgra.as_ptr().cast(),
                        &info,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            }
            EndPaint(h, &ps);
            0
        }
        WM_TIMER if w == REFRESH => {
            KillTimer(h, REFRESH);
            generate_current(h, &mut *p);
            0
        }
        WM_TIMER if w == POLL => {
            poll(h, &mut *p);
            0
        }
        WM_COMMAND => {
            let id = w as u16 as i32;
            let notify = (w >> 16) as u32;
            match (id, notify) {
                (AXIS, CBN_SELCHANGE) if (*p).second.is_none() => {
                    let f = &(*p).first;
                    let n = match axis(h) {
                        Axis::Width => f.width,
                        Axis::Height => f.height,
                        Axis::Longest => f.width.max(f.height),
                    };
                    SetDlgItemTextW(h, TARGET, wide(&n.to_string()).as_ptr());
                    change(h, &mut *p);
                }
                (AXIS | FORMAT, CBN_SELCHANGE) | (TARGET, EN_CHANGE) => change(h, &mut *p),
                (SWAP, BN_CLICKED) => {
                    (*p).swapped = !(*p).swapped;
                    change(h, &mut *p);
                }
                (IDCANCEL, _) => {
                    DestroyWindow(h);
                }
                (IDOK, _) => {
                    if let Some(prod) = (*p).product.take() {
                        let folder = (*p).folder.clone();
                        let accept = match &prod.output {
                            Output::File { bytes, index } => {
                                save(h, bytes, *index, folder.as_ref())
                            }
                            Output::Image(_) => Ok(true),
                        };
                        (*p).product = Some(prod);
                        match accept {
                            Ok(true) => {
                                (*p).accepted = true;
                                DestroyWindow(h);
                            }
                            Ok(false) => {}
                            Err(e) => {
                                if crate::webview_host::has_host(h) {
                                    crate::webview_host::post_json(
                                        h,
                                        &serde_json::json!({ "type": "toast", "message": e, "error": true }),
                                    );
                                } else {
                                    report(h, &e);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
pub(super) unsafe fn show(
    owner: HWND,
    first: Frame,
    combine: bool,
    preset_format: Option<String>,
) -> Result<(), String> {
    let second = if combine {
        let Some(f) = super::super::editor_view::open_file(owner)? else {
            return Ok(());
        };
        Some(Arc::new(f))
    } else {
        None
    };
    let config = crate::settings::directory()
        .and_then(|d| crate::settings::read_json(&d.join("settings.json")))
        .unwrap_or_default();
    let ext = preset_format
        .as_deref()
        .or(config["SaveFormat"].as_str())
        .unwrap_or("png");
    let mut p = Panel {
        first: Arc::new(first),
        second,
        swapped: false,
        version: Arc::new(AtomicU64::new(0)),
        rx: None,
        product: None,
        waiting: false,
        accepted: false,
        ready: false,
        folder: config["OutputFolder"].as_str().map(PathBuf::from),
    };
    let module = GetModuleHandleW(ptr::null());
    let class = wide("TapSnap.Native.ImageOutput");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: module,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_WINDOW + 1) as _,
        ..mem::zeroed()
    };
    if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let h = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide(if combine {
            "TapSnap · 拼接两张图片"
        } else {
            "TapSnap · 按尺寸导出图片"
        })
        .as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        740,
        540,
        owner,
        ptr::null_mut(),
        module,
        (&mut p as *mut Panel).cast(),
    );
    if h.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let add =
        |class: &str, title: &str, id: i32, x, y, width, height, style| -> Result<HWND, String> {
            let c = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                x,
                y,
                width,
                height,
                h,
                id as usize as _,
                module,
                ptr::null(),
            );
            if c.is_null() {
                return Err("无法创建图像输出控件。".into());
            }
            SendMessageW(c, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 0);
            Ok(c)
        };
    let setup = (|| -> Result<(), String> {
        let axis = add(
            "COMBOBOX",
            "",
            AXIS,
            12,
            14,
            130,
            100,
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        )?;
        let choices: &[&str] = if combine {
            &["左右拼接", "上下拼接"]
        } else {
            &["宽度", "高度", "最长边"]
        };
        for (i, name) in choices.iter().enumerate() {
            SendMessageW(axis, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
            if i == if combine { 0 } else { 2 } {
                SendMessageW(axis, CB_SETCURSEL, i, 0);
            }
        }
        if combine {
            add("BUTTON", "交换顺序", SWAP, 156, 13, 96, 28, WS_TABSTOP)?;
        } else {
            add(
                "EDIT",
                &p.first.width.max(p.first.height).to_string(),
                TARGET,
                155,
                13,
                75,
                26,
                WS_BORDER | WS_TABSTOP | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
            )?;
            add("STATIC", "px", 0, 238, 17, 30, 22, 0)?;
            let f = add(
                "COMBOBOX",
                "",
                FORMAT,
                278,
                14,
                125,
                192,
                WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            )?;
            for name in FORMATS {
                SendMessageW(
                    f,
                    CB_ADDSTRING,
                    0,
                    wide(&name.to_ascii_uppercase()).as_ptr() as isize,
                );
            }
            SendMessageW(
                f,
                CB_SETCURSEL,
                FORMATS
                    .iter()
                    .position(|f| f.eq_ignore_ascii_case(ext))
                    .unwrap_or(0),
                0,
            );
        }
        add("STATIC", "", STATUS, 12, 226, 436, 24, 0)?;
        add("BUTTON", "取消", IDCANCEL, 235, 261, 88, 30, WS_TABSTOP)?;
        add(
            "BUTTON",
            if combine {
                "打开合成图"
            } else {
                "保存…"
            },
            IDOK,
            333,
            261,
            110,
            30,
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        )?;
        Ok(())
    })();
    if let Err(e) = setup {
        DestroyWindow(h);
        return Err(e);
    }
    if SetTimer(h, POLL, 70, None) == 0 {
        DestroyWindow(h);
        return Err("无法打开图片输出预览。".into());
    }
    p.ready = true;
    let restore = !owner.is_null() && EnableWindow(owner, 0) == 0;
    crate::ui_theme::modernize_dialog(h);
    attach_webview(h, &p, combine, ext);
    change(h, &mut p);
    ShowWindow(h, SW_SHOW);
    SetForegroundWindow(h);
    if !crate::webview_host::has_host(h) {
        SetFocus(GetDlgItem(h, AXIS));
    }
    let mut msg: MSG = mem::zeroed();
    while IsWindow(h) != 0 {
        let status = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam as i32)
            }
            DestroyWindow(h);
            break;
        }
        if crate::webview_host::has_host(h) || IsDialogMessageW(h, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    p.version.fetch_add(1, Ordering::Relaxed);
    if restore && IsWindow(owner) != 0 {
        EnableWindow(owner, 1);
        SetForegroundWindow(owner);
    }
    if let Some(Product {
        output: Output::Image(f),
        ..
    }) = p.product.filter(|_| p.accepted)
    {
        super::super::edit_image(f)?;
    }
    Ok(())
}

unsafe fn attach_webview(h: HWND, p: &Panel, combine: bool, ext: &str) {
    let theme = if crate::ui_theme::is_dark_mode() {
        "dark"
    } else {
        "light"
    };
    let html = include_str!("ui_web/image_output.html")
        .replace("__THEME__", theme)
        .replace("__THEME_CSS__", include_str!("ui_web/theme.css"));
    if !crate::webview_host::attach(
        h,
        html,
        Box::new(|win, raw| handle_web_message(win, raw)),
    ) {
        return;
    }
    for id in [AXIS, TARGET, FORMAT, SWAP, STATUS, IDCANCEL, IDOK] {
        let c = GetDlgItem(h, id);
        if !c.is_null() {
            ShowWindow(c, SW_HIDE);
        }
    }
    let mut child = GetWindow(h, GW_CHILD);
    while !child.is_null() {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(child, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        if String::from_utf16_lossy(&cls[..n]).eq_ignore_ascii_case("STATIC") {
            ShowWindow(child, SW_HIDE);
        }
        child = GetWindow(child, GW_HWNDNEXT);
    }
    let fmt_idx = FORMATS
        .iter()
        .position(|f| f.eq_ignore_ascii_case(ext))
        .unwrap_or(0);
    crate::webview_host::post_json(
        h,
        &serde_json::json!({
            "type": "init",
            "combine": combine,
            "origW": p.first.width,
            "origH": p.first.height,
            "axis": if combine { 0 } else { 2 },
            "target": p.first.width.max(p.first.height),
            "format": fmt_idx,
        }),
    );
}

unsafe fn handle_web_message(h: HWND, raw: &str) {
    let Ok(msg) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Panel;
    if p.is_null() {
        return;
    }
    match msg["type"].as_str().unwrap_or("") {
        "cancel" => {
            DestroyWindow(h);
        }
        "confirm" => {
            PostMessageW(h, WM_COMMAND, IDOK as usize, 0);
        }
        "setAxis" => {
            let ax = msg["axis"].as_u64().unwrap_or(0) as usize;
            SendDlgItemMessageW(h, AXIS, CB_SETCURSEL, ax, 0);
            if let Some(t) = msg["target"].as_u64() {
                SetDlgItemTextW(h, TARGET, wide(&t.to_string()).as_ptr());
            }
            change(h, &mut *p);
        }
        "setTarget" => {
            if let Some(t) = msg["target"].as_u64() {
                SetDlgItemTextW(h, TARGET, wide(&t.to_string()).as_ptr());
                change(h, &mut *p);
            }
        }
        "setFormat" => {
            let f = (msg["format"].as_u64().unwrap_or(0) as usize).min(FORMATS.len() - 1);
            SendDlgItemMessageW(h, FORMAT, CB_SETCURSEL, f, 0);
            change(h, &mut *p);
        }
        "swap" => {
            (*p).swapped = !(*p).swapped;
            change(h, &mut *p);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_png_keeps_transparency_while_preview_shows_checkerboard() {
        let image = Frame {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
            bgra: vec![200, 0, 0, 0, 0, 0, 250, 255],
        };
        let product = generate(&image, None, Request::Export(Axis::Width, 1, 0), || true).unwrap();
        assert_eq!(product.size, (1, 1));
        assert_eq!(product.thumb.bgra[3], 255);
        let Output::File { bytes, index } = product.output else {
            panic!("expected an encoded image");
        };
        assert_eq!(FORMATS[index], "png");
        let mut reader = png::Decoder::new(&bytes[..]).read_info().unwrap();
        let mut pixel = [0; 4];
        let info = reader.next_frame(&mut pixel).unwrap();
        assert_eq!((info.width, info.height), (1, 1));
        assert_eq!(pixel, [250, 0, 0, 128]);
    }
}
