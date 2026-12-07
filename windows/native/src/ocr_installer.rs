use crate::{rapid, settings, translation::http};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK},
};

static INSTALLING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
pub struct InstallProgress {
    pub active: bool,
    pub label: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub last_result: Option<Result<String, String>>,
}

fn progress_slot() -> &'static Mutex<InstallProgress> {
    static SLOT: OnceLock<Mutex<InstallProgress>> = OnceLock::new();
    SLOT.get_or_init(|| {
        Mutex::new(InstallProgress {
            active: false,
            label: String::new(),
            downloaded: 0,
            total: None,
            last_result: None,
        })
    })
}

pub fn current_progress() -> InstallProgress {
    progress_slot()
        .lock()
        .map(|g| g.clone())
        .unwrap_or(InstallProgress {
            active: false,
            label: String::new(),
            downloaded: 0,
            total: None,
            last_result: None,
        })
}

fn set_progress(label: &str, downloaded: u64, total: Option<u64>) {
    if let Ok(mut g) = progress_slot().lock() {
        g.active = true;
        g.label = label.to_owned();
        g.downloaded = downloaded;
        g.total = total;
    }
}

fn finish_progress(outcome: &Result<String, String>) {
    if let Ok(mut g) = progress_slot().lock() {
        g.active = false;
        g.last_result = Some(outcome.clone());
    }
}

const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

const GITHUB_OCR_URL: &str = if cfg!(target_arch = "aarch64") {
    "https://github.com/Hsenn1015/TapSnap/releases/latest/download/TapSnap-Rust-OCR-windows-arm64.zip"
} else {
    "https://github.com/Hsenn1015/TapSnap/releases/latest/download/TapSnap-Rust-OCR-windows-x64.zip"
};

/// Official RapidOCR PP-OCRv5 Server ONNX models from ModelScope (v3.10.0) for maximum OCR accuracy
/// on tiny code, complex layouts, dense Chinese/English documents, and dark-mode UIs.
const SERVER_MODELS: &[(&str, &str)] = &[
    (
        "ch_PP-OCRv5_server_det.onnx",
        "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_server_det.onnx",
    ),
    (
        "ch_PP-OCRv5_rec_server_infer.onnx",
        "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer.onnx",
    ),
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn notify(owner: HWND, text: &str, error: bool) {
    unsafe {
        MessageBoxW(
            owner,
            wide(text).as_ptr(),
            wide("TapSnap · 高精度 OCR").as_ptr(),
            MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION },
        );
    }
}

fn extract_zip_with_tar(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("无法创建安装目录：{e}"))?;
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let tar = system_root.join(r"System32\tar.exe");
    let status = Command::new(&tar)
        .creation_flags(0x08000000)
        .arg("-xf")
        .arg(zip_path)
        .arg("-C")
        .arg(dest_dir)
        .status()
        .map_err(|e| format!("无法调用系统解压工具 tar.exe：{e}"))?;
    if !status.success() {
        return Err(format!("解压 OCR 组件失败（exit {status}）。"));
    }
    Ok(())
}

fn verify_mobile_models(models_dir: &Path) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../TapSnap.Windows/Recognition/ocr-models.json"))
            .map_err(|_| "内置模型清单格式错误。")?;
    let files = manifest["files"]
        .as_array()
        .ok_or("内置模型清单缺少 files。")?;
    for entry in files {
        let Some(name) = entry["name"].as_str() else {
            continue;
        };
        if !name.ends_with(".onnx") {
            continue;
        }
        let Some(expected) = entry["sha256"].as_str() else {
            continue;
        };
        let path = models_dir.join(name);
        if !path.is_file() {
            return Err(format!("组件包缺少模型文件：{name}"));
        }
        let data = fs::read(&path).map_err(|e| format!("无法读取模型 {name}：{e}"))?;
        let actual: String = Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("模型 {name} 校验失败，请重新安装。"));
        }
    }
    Ok(())
}

pub fn install_component_async(owner: HWND) -> Result<(), String> {
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("正在后台下载高精度 OCR 组件，请稍候…".into());
    }
    set_progress("正在连接下载高精度 OCR 组件…", 0, None);
    let owner_addr = owner as usize;
    thread::spawn(move || {
        let outcome = install_component_blocking();
        finish_progress(&outcome);
        INSTALLING.store(false, Ordering::SeqCst);
        let hwnd = owner_addr as HWND;
        match outcome {
            Ok(msg) => notify(hwnd, &msg, false),
            Err(err) => notify(hwnd, &err, true),
        }
    });
    Ok(())
}

fn install_component_blocking() -> Result<String, String> {
    let data_dir = settings::directory().map_err(|e| e.to_string())?;
    let zip_path = data_dir.join(format!("TapSnap-Rust-OCR-windows-{ARCH}.zip"));
    http::download_to_file(
        GITHUB_OCR_URL,
        &zip_path,
        None,
        128 * 1024 * 1024,
        |done, total| set_progress("正在下载高精度 OCR 组件（PP-OCRv5）…", done, total),
    )?;
    set_progress("正在解压并校验模型完整性…", 1, Some(1));

    let stage_dir = data_dir.join("Components-Staging");
    let _ = fs::remove_dir_all(&stage_dir);
    let extract_res = extract_zip_with_tar(&zip_path, &stage_dir);
    let _ = fs::remove_file(&zip_path);
    extract_res?;

    let staged_rapid = stage_dir.join("Components").join("RapidOCR");
    if !staged_rapid.join("tapsnap-rapid-ocr.exe").is_file()
        || !staged_rapid.join("onnxruntime.dll").is_file()
    {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err("下载的组件包内容不完整，缺少识别程序或 ONNX Runtime。".into());
    }
    verify_mobile_models(&staged_rapid.join("models/v5"))?;

    rapid::reset_worker();
    let target_parent = data_dir.join("Components");
    fs::create_dir_all(&target_parent).map_err(|e| format!("无法创建 Components 目录：{e}"))?;
    let target_rapid = target_parent.join("RapidOCR");
    let _ = fs::remove_dir_all(&target_rapid);
    fs::rename(&staged_rapid, &target_rapid)
        .map_err(|e| format!("无法安装 OCR 组件到目标目录：{e}"))?;
    let _ = fs::remove_dir_all(&stage_dir);

    if let Err(vc_msg) = rapid::check_vc_runtime(&target_rapid) {
        return Ok(format!(
            "高精度 OCR 组件已下载安装完成，但检测到运行环境缺项：\n{vc_msg}"
        ));
    }
    Ok("高精度 OCR 组件（PP-OCRv5）已安装就绪，现在即可直接使用！".into())
}

pub fn install_server_models_async(owner: HWND) -> Result<(), String> {
    if !rapid::is_installed() {
        return Err("请先安装基础「高精度 OCR 组件」，再下载极致高精度（Server）模型。".into());
    }
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("正在后台下载模型，请稍候…".into());
    }
    set_progress("准备下载 PP-OCRv5 Server 极致模型…", 0, None);
    let owner_addr = owner as usize;
    thread::spawn(move || {
        let outcome = install_server_models_blocking();
        finish_progress(&outcome);
        INSTALLING.store(false, Ordering::SeqCst);
        let hwnd = owner_addr as HWND;
        match outcome {
            Ok(msg) => notify(hwnd, &msg, false),
            Err(err) => notify(hwnd, &err, true),
        }
    });
    Ok(())
}

fn install_server_models_blocking() -> Result<String, String> {
    let models_dir = rapid::active_models_dir()
        .ok_or("未找到高精度 OCR 模型目录，请先安装高精度 OCR 组件。")?;
    for (idx, &(name, url)) in SERVER_MODELS.iter().enumerate() {
        let dest = models_dir.join(name);
        if dest.is_file() {
            continue;
        }
        let step_label = format!("正在下载极致模型 ({}/{}): {name}", idx + 1, SERVER_MODELS.len());
        http::download_to_file(url, &dest, None, 256 * 1024 * 1024, |done, total| {
            set_progress(&step_label, done, total);
        })?;
    }
    // Automatically activate server tier in recognition.json.
    let mut cfg = crate::ocr::preferences().unwrap_or_else(|_| serde_json::json!({}));
    if !cfg.is_object() {
        cfg = serde_json::json!({});
    }
    cfg["OcrModelTier"] = serde_json::Value::from("server");
    if let Ok(dir) = settings::directory() {
        let _ = settings::write_json(&dir.join("recognition.json"), &cfg);
    }
    rapid::reset_worker();
    Ok("极致高精度模型（PP-OCRv5 Server）已下载并自动启用！".into())
}
