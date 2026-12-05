use crate::{
    capture::encode_png,
    pixels::{Frame, Rect},
    settings::directory,
};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Returns None if this machine has only the basic TapSnap installation.
pub fn recognize(frame: &Frame) -> Result<Option<Vec<(String, Rect)>>, String> {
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
        return Err("高精度 OCR 组件缺少 ONNX Runtime，请重新解压组件包".into());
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
        .ok_or("高精度 OCR 组件缺少模型，请重新解压组件包")?;
    let bytes = encode_png(frame)?;
    let mut child = Command::new(folder.join("tapsnap-rapid-ocr.exe"))
        .arg(models)
        .current_dir(&folder)
        .env("ORT_DYLIB_PATH", runtime)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动高精度 OCR：{e}"))?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let start = Instant::now();
    let result = std::thread::scope(|scope| -> Result<Vec<u8>, String> {
        let write = scope.spawn(move || input.write_all(&bytes));
        let read = scope.spawn(move || {
            let mut buf = Vec::new();
            output
                .take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut buf)
                .map(|_| buf)
        });
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(status)) => return Err(format!("高精度 OCR 未完成识别（{status}）")),
                Ok(None) if start.elapsed() < Duration::from_secs(120) => {
                    std::thread::sleep(Duration::from_millis(40))
                }
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(other
                        .err()
                        .map_or_else(|| "高精度 OCR 超时".into(), |e| e.to_string()));
                }
            }
        }
        write
            .join()
            .map_err(|_| "图片输入失败")?
            .map_err(|e| e.to_string())?;
        let buf = read
            .join()
            .map_err(|_| "读取识别结果失败")?
            .map_err(|e| e.to_string())?;
        if buf.len() > 16 * 1024 * 1024 {
            return Err("高精度 OCR 结果过大".into());
        }
        Ok(buf)
    })?;
    let items: Vec<(String, u32, u32, u32, u32)> =
        serde_json::from_slice(&result).map_err(|e| format!("高精度 OCR 返回格式错误：{e}"))?;
    let mut lines = Vec::new();
    for (text, left, top, right, bottom) in items {
        if right > frame.width || bottom > frame.height || right <= left || bottom <= top {
            return Err("高精度 OCR 返回的文本位置超出图像".into());
        }
        lines.push((
            text,
            Rect {
                left: left as i32,
                top: top as i32,
                right: right as i32,
                bottom: bottom as i32,
            },
        ));
    }
    Ok(Some(lines))
}
