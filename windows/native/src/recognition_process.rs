use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Drain stdout while supplying the PNG, so a model cannot deadlock on full pipes.
pub fn run(
    command: &mut Command,
    png: Vec<u8>,
    name: &str,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let mut child = command
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动{name}：{e}"))?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let start = Instant::now();
    thread::scope(|scope| {
        let write = scope.spawn(move || input.write_all(&png));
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
                Ok(Some(status)) => {
                    return Err(format!(
                        "{name}识别失败（{status}），请检查语言和模型安装。"
                    ))
                }
                Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(40)),
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(other
                        .err()
                        .map_or_else(|| format!("{name}识别超时。"), |e| e.to_string()));
                }
            }
        }
        write
            .join()
            .map_err(|_| "图片输入失败。")?
            .map_err(|e| e.to_string())?;
        let result = read
            .join()
            .map_err(|_| "读取识别结果失败。")?
            .map_err(|e| e.to_string())?;
        if result.len() > 16 * 1024 * 1024 {
            return Err(format!("{name}识别结果过大。"));
        }
        Ok(result)
    })
}
