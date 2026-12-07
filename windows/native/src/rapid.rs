use crate::{
    capture::encode_png,
    pixels::{Frame, Rect},
    settings::directory,
};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{mpsc, Mutex, OnceLock},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::FreeLibrary,
    System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS},
};

pub struct RapidLine {
    pub text: String,
    pub bounds: Rect,
    pub words: Vec<(String, Rect)>,
}

struct InstalledComponent {
    folder: PathBuf,
    exe: PathBuf,
    runtime: PathBuf,
    models: PathBuf,
    has_server: bool,
}

struct Worker {
    key: (PathBuf, PathBuf, bool),
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stdin.write_all(&0u32.to_be_bytes());
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn worker_slot() -> &'static Mutex<Option<Worker>> {
    static WORKER: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
    WORKER.get_or_init(|| Mutex::new(None))
}

pub fn reset_worker() {
    if let Ok(mut guard) = worker_slot().lock() {
        *guard = None;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn check_vc_runtime(folder: &Path) -> Result<(), String> {
    for dll in ["vcruntime140.dll", "msvcp140.dll"] {
        if folder.join(dll).is_file() {
            continue;
        }
        let handle = unsafe {
            LoadLibraryExW(
                wide(dll).as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )
        };
        if handle.is_null() {
            return Err(format!(
                "高精度 OCR 依赖 Microsoft Visual C++ 运行库（缺少 {dll}）。请安装与当前系统架构一致的 VC++ v14 运行库后重试。"
            ));
        }
        unsafe { FreeLibrary(handle) };
    }
    Ok(())
}

fn locate_component() -> Result<Option<InstalledComponent>, String> {
    let app = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = app.parent().ok_or("未找到 TapSnap 程序目录")?;
    let mut search = vec![base.join("Components/RapidOCR")];
    if let Ok(data) = directory() {
        search.push(data.join("Components/RapidOCR"));
    }
    let Some(folder) = search
        .into_iter()
        .find(|p| p.join("tapsnap-rapid-ocr.exe").is_file())
    else {
        return Ok(None);
    };
    let runtime = folder.join("onnxruntime.dll");
    if !runtime.is_file() {
        return Err("高精度 OCR 组件缺少 ONNX Runtime，请在托盘「识别与隐私设置」中重新安装组件。".into());
    }
    let mut candidates = vec![folder.join("models/v5"), base.join("models/v5")];
    if let Ok(data) = directory() {
        candidates.push(data.join("ocr-models/v5"));
    }
    let models = candidates
        .into_iter()
        .find(|p| {
            [
                "ch_PP-OCRv5_mobile_det.onnx",
                "ch_PP-OCRv5_rec_mobile.onnx",
                "ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx",
            ]
            .iter()
            .all(|n| p.join(n).is_file())
        })
        .ok_or("高精度 OCR 组件缺少模型文件，请在托盘「识别与隐私设置」中重新安装组件。")?;
    let has_server = models.join("ch_PP-OCRv5_server_det.onnx").is_file()
        && (models.join("ch_PP-OCRv5_rec_server_infer.onnx").is_file()
            || models.join("ch_PP-OCRv5_rec_server.onnx").is_file());
    Ok(Some(InstalledComponent {
        exe: folder.join("tapsnap-rapid-ocr.exe"),
        folder,
        runtime,
        models,
        has_server,
    }))
}

pub fn is_installed() -> bool {
    matches!(locate_component(), Ok(Some(_)))
}

pub fn has_server_models() -> bool {
    matches!(locate_component(), Ok(Some(c)) if c.has_server)
}

pub fn active_models_dir() -> Option<PathBuf> {
    locate_component().ok().flatten().map(|c| c.models)
}

fn spawn_worker(comp: &InstalledComponent, prefer_server: bool) -> Result<Worker, String> {
    check_vc_runtime(&comp.folder)?;
    let tier_arg = if prefer_server && comp.has_server {
        "--tier=server"
    } else {
        "--tier=mobile"
    };
    let mut child = Command::new(&comp.exe)
        .creation_flags(0x08000000)
        .arg("--serve")
        .arg(tier_arg)
        .arg(&comp.models)
        .current_dir(&comp.folder)
        .env("ORT_DYLIB_PATH", &comp.runtime)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动高精度 OCR 引擎：{e}"))?;

    let stdin = child.stdin.take().ok_or("无法打开 OCR 输入管道")?;
    let stdout = child.stdout.take().ok_or("无法打开 OCR 输出管道")?;
    let mut stderr = child.stderr.take();
    let mut reader = BufReader::new(stdout);

    // Wait for the readiness handshake on a helper thread with a 45s startup budget.
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let res = reader.read_line(&mut line).map(|_| (reader, line));
        let _ = tx.send(res);
    });

    match rx.recv_timeout(Duration::from_secs(45)) {
        Ok(Ok((reader, line))) if line.contains("\"ready\":true") => Ok(Worker {
            key: (comp.exe.clone(), comp.models.clone(), prefer_server && comp.has_server),
            child,
            stdin,
            stdout: reader,
        }),
        Ok(Ok((_, _))) | Ok(Err(_)) => {
            let mut err_buf = Vec::new();
            if let Some(s) = stderr.take() {
                let _ = s.take(4096).read_to_end(&mut err_buf);
            }
            let _ = child.kill();
            let _ = child.wait();
            let detail = String::from_utf8_lossy(&err_buf).trim().to_owned();
            if detail.is_empty() {
                Err("LEGACY_FALLBACK".into())
            } else {
                Err(format!("高精度 OCR 启动失败：{detail}"))
            }
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err("高精度 OCR 模型加载超时。".into())
        }
    }
}

fn query_worker(worker: &mut Worker, png: &[u8]) -> Result<Value, String> {
    let len = u32::try_from(png.len()).map_err(|_| "OCR 图像过大。")?;
    worker
        .stdin
        .write_all(&len.to_be_bytes())
        .and_then(|_| worker.stdin.write_all(png))
        .and_then(|_| worker.stdin.flush())
        .map_err(|e| format!("WORKER_IO:{e}"))?;

    let mut line = String::new();
    let n = worker
        .stdout
        .read_line(&mut line)
        .map_err(|e| format!("WORKER_IO:{e}"))?;
    if n == 0 {
        return Err("WORKER_IO:eof".into());
    }
    serde_json::from_str(&line).map_err(|e| format!("高精度 OCR 返回格式错误：{e}"))
}

fn parse_rect(arr: &[Value], max_w: u32, max_h: u32) -> Option<Rect> {
    if arr.len() < 4 {
        return None;
    }
    let left = arr[0].as_u64()? as u32;
    let top = arr[1].as_u64()? as u32;
    let right = arr[2].as_u64()? as u32;
    let bottom = arr[3].as_u64()? as u32;
    if right > max_w || bottom > max_h || right <= left || bottom <= top {
        return None;
    }
    Some(Rect {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    })
}

fn parse_rich_response(val: Value, frame: &Frame) -> Result<Vec<RapidLine>, String> {
    if val["ok"].as_bool() != Some(true) {
        let msg = val["error"].as_str().unwrap_or("未知错误");
        return Err(format!("高精度 OCR 识别失败：{msg}"));
    }
    let items = val["lines"]
        .as_array()
        .ok_or("高精度 OCR 返回缺少 lines 字段")?;
    let mut lines = Vec::with_capacity(items.len());
    for item in items {
        let text = item["text"].as_str().unwrap_or("").to_owned();
        let Some(box_arr) = item["box"].as_array() else {
            continue;
        };
        let Some(bounds) = parse_rect(box_arr, frame.width, frame.height) else {
            return Err("高精度 OCR 返回的文本位置超出图像".into());
        };
        let mut words = Vec::new();
        if let Some(word_items) = item["words"].as_array() {
            for w in word_items {
                if let Some(arr) = w.as_array() {
                    if arr.len() == 5 {
                        if let Some(wt) = arr[0].as_str() {
                            if let Some(wr) = parse_rect(&arr[1..5], frame.width, frame.height) {
                                words.push((wt.to_owned(), wr));
                            }
                        }
                    }
                }
            }
        }
        if words.is_empty() && !text.is_empty() {
            words.push((text.clone(), bounds));
        }
        lines.push(RapidLine {
            text,
            bounds,
            words,
        });
    }
    Ok(lines)
}

fn recognize_legacy_oneshot(comp: &InstalledComponent, frame: &Frame, bytes: Vec<u8>) -> Result<Vec<RapidLine>, String> {
    check_vc_runtime(&comp.folder)?;
    let mut command = Command::new(&comp.exe);
    command
        .arg(&comp.models)
        .current_dir(&comp.folder)
        .env("ORT_DYLIB_PATH", &comp.runtime);
    let result = crate::recognition_process::run(
        &mut command,
        bytes,
        "高精度 OCR",
        Duration::from_secs(120),
    )?;
    let items: Vec<(String, u32, u32, u32, u32)> =
        serde_json::from_slice(&result).map_err(|e| format!("高精度 OCR 返回格式错误：{e}"))?;
    let mut lines = Vec::with_capacity(items.len());
    for (text, left, top, right, bottom) in items {
        if right > frame.width || bottom > frame.height || right <= left || bottom <= top {
            return Err("高精度 OCR 返回的文本位置超出图像".into());
        }
        let bounds = Rect {
            left: left as i32,
            top: top as i32,
            right: right as i32,
            bottom: bottom as i32,
        };
        lines.push(RapidLine {
            words: vec![(text.clone(), bounds)],
            text,
            bounds,
        });
    }
    Ok(lines)
}

/// Returns None if this machine has only the basic TapSnap installation.
pub fn recognize(frame: &Frame, settings: &Value) -> Result<Option<Vec<RapidLine>>, String> {
    let Some(comp) = locate_component()? else {
        return Ok(None);
    };
    let prefer_server = settings["OcrModelTier"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("server"));
    let bytes = encode_png(frame)?;
    let desired_key = (
        comp.exe.clone(),
        comp.models.clone(),
        prefer_server && comp.has_server,
    );

    let mut guard = worker_slot()
        .lock()
        .map_err(|_| "高精度 OCR 状态锁异常。".to_owned())?;

    // Try up to twice in case a previously idle worker exited cleanly right before our call.
    for attempt in 0..2 {
        let needs_spawn = match guard.as_mut() {
            Some(w) if w.key == desired_key => !matches!(w.child.try_wait(), Ok(None)),
            _ => true,
        };
        if needs_spawn {
            *guard = None;
            match spawn_worker(&comp, prefer_server) {
                Ok(worker) => *guard = Some(worker),
                Err(e) if e == "LEGACY_FALLBACK" => {
                    drop(guard);
                    return recognize_legacy_oneshot(&comp, frame, bytes).map(Some);
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(worker) = guard.as_mut() {
            match query_worker(worker, &bytes) {
                Ok(val) => return parse_rich_response(val, frame).map(Some),
                Err(e) if e.starts_with("WORKER_IO:") && attempt == 0 => {
                    *guard = None;
                    continue;
                }
                Err(e) => {
                    *guard = None;
                    return Err(e.trim_start_matches("WORKER_IO:").to_owned());
                }
            }
        }
    }

    drop(guard);
    recognize_legacy_oneshot(&comp, frame, bytes).map(Some)
}
