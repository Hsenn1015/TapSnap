use std::{ffi::c_void, ptr};
use url::Url;
use windows_sys::{w, Win32::Networking::WinHttp::*};

struct Handle(*mut c_void);
impl Handle {
    fn new(ptr: *mut c_void) -> Result<Self, String> {
        if ptr.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(Self(ptr))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn check(ok: i32) -> Result<(), String> {
    if ok == 0 {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(())
    }
}

pub(crate) fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

pub(crate) fn endpoint(value: &str) -> Result<Url, String> {
    let url = Url::parse(value.trim()).map_err(|_| "翻译服务地址无效。")?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (url.scheme() == "http" && loopback(&url)))
    {
        return Err("翻译服务需要 HTTPS 地址，本机回环地址也支持 HTTP。".into());
    }
    Ok(url)
}

pub(crate) fn request(
    url: &Url,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<serde_json::Value, String> {
    if headers
        .iter()
        .any(|(k, v)| k.contains(['\r', '\n', '\0']) || v.contains(['\r', '\n', '\0']))
    {
        return Err("翻译服务的请求头含有无效字符。".into());
    }
    let local = loopback(url);
    let host = match url.host().ok_or("缺少翻译服务主机地址。")? {
        url::Host::Ipv6(ip) => ip.to_string(),
        other => other.to_string(),
    };
    let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let method = wide(method);
    let header_text = wide(
        &headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect::<String>(),
    );
    let body_len = u32::try_from(body.len()).map_err(|_| "翻译内容过长。")?;
    unsafe {
        let proxy = if local {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let session = Handle::new(WinHttpOpen(
            w!("TapSnap/1.0"),
            proxy,
            ptr::null(),
            ptr::null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(
            session.0,
            8000,
            10000,
            22000,
            if local { 60000 } else { 22000 },
        ))?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            wide(&host).as_ptr(),
            url.port_or_known_default().ok_or("缺少端口。")?,
            0,
        ))?;
        let flags = if url.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let req = Handle::new(WinHttpOpenRequest(
            connection.0,
            method.as_ptr(),
            wide(path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        ))?;
        let disable: u32 = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        ))?;
        check(WinHttpSendRequest(
            req.0,
            header_text.as_ptr(),
            (header_text.len() - 1) as u32,
            body.as_ptr().cast(),
            body_len,
            body_len,
            0,
        ))?;
        check(WinHttpReceiveResponse(req.0, ptr::null_mut()))?;
        let mut status = 0u32;
        let mut size = 4u32;
        check(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        ))?;
        if !(200..300).contains(&status) {
            return Err(format!("翻译服务返回 HTTP {status}。"));
        }
        let mut response = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let mut n = 0u32;
            check(WinHttpReadData(
                req.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                break;
            }
            if response.len() + n as usize > 4 * 1024 * 1024 {
                return Err("翻译服务响应过大。".into());
            }
            response.extend_from_slice(&buffer[..n as usize]);
        }
        serde_json::from_slice(&response).map_err(|_| "翻译服务返回的内容不是有效 JSON。".into())
    }
}

/// Streams a POST SSE (text/event-stream) response line-by-line via WinHTTP.
pub(crate) fn request_sse(
    url: &Url,
    headers: &[(String, String)],
    body: &[u8],
    mut on_line: impl FnMut(&str),
) -> Result<(), String> {
    if headers
        .iter()
        .any(|(k, v)| k.contains(['\r', '\n', '\0']) || v.contains(['\r', '\n', '\0']))
    {
        return Err("翻译服务的请求头含有无效字符。".into());
    }
    let local = loopback(url);
    let host = match url.host().ok_or("缺少翻译服务主机地址。")? {
        url::Host::Ipv6(ip) => ip.to_string(),
        other => other.to_string(),
    };
    let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let method = wide("POST");
    let header_text = wide(
        &headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect::<String>(),
    );
    let body_len = u32::try_from(body.len()).map_err(|_| "翻译内容过长。")?;
    unsafe {
        let proxy = if local {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };
        let session = Handle::new(WinHttpOpen(
            w!("TapSnap/1.0"),
            proxy,
            ptr::null(),
            ptr::null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(
            session.0,
            8000,
            10000,
            30000,
            if local { 90000 } else { 45000 },
        ))?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            wide(&host).as_ptr(),
            url.port_or_known_default().ok_or("缺少端口。")?,
            0,
        ))?;
        let flags = if url.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let req = Handle::new(WinHttpOpenRequest(
            connection.0,
            method.as_ptr(),
            wide(path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        ))?;
        let disable: u32 = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        check(WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable as *const u32).cast(),
            4,
        ))?;
        check(WinHttpSendRequest(
            req.0,
            header_text.as_ptr(),
            (header_text.len() - 1) as u32,
            body.as_ptr().cast(),
            body_len,
            body_len,
            0,
        ))?;
        check(WinHttpReceiveResponse(req.0, ptr::null_mut()))?;
        let mut status = 0u32;
        let mut size = 4u32;
        check(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        ))?;
        if !(200..300).contains(&status) {
            return Err(format!("翻译服务返回 HTTP {status}。"));
        }
        let mut pending = Vec::new();
        let mut buffer = [0u8; 4096];
        let mut total_bytes = 0usize;
        loop {
            let mut n = 0u32;
            check(WinHttpReadData(
                req.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                break;
            }
            total_bytes += n as usize;
            if total_bytes > 4 * 1024 * 1024 {
                return Err("翻译服务流式响应过大。".into());
            }
            pending.extend_from_slice(&buffer[..n as usize]);
            while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                on_line(line.trim_end_matches(['\r', '\n']));
            }
        }
        if !pending.is_empty() {
            let line = String::from_utf8_lossy(&pending);
            on_line(line.trim_end_matches(['\r', '\n']));
        }
        Ok(())
    }
}

/// Streams an HTTPS resource directly to `dest`, optionally verifying its lowercase SHA-256 digest.
/// Follows HTTPS redirects (needed by GitHub Releases and ModelScope CDNs) and writes atomically.
pub(crate) fn download_to_file(
    url_str: &str,
    dest: &std::path::Path,
    expected_sha256: Option<&str>,
    max_bytes: u64,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    let url = Url::parse(url_str.trim()).map_err(|_| "下载地址无效。")?;
    if url.scheme() != "https" || url.host().is_none() {
        return Err("仅支持从 HTTPS 地址下载组件。".into());
    }
    let host = match url.host().ok_or("缺少下载主机地址。")? {
        url::Host::Ipv6(ip) => ip.to_string(),
        other => other.to_string(),
    };
    let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let temp = dest.with_extension("download.tmp");
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建目标目录：{e}"))?;
    }

    let result = unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("TapSnap/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        ))?;
        check(WinHttpSetTimeouts(session.0, 15000, 15000, 30000, 60000))?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            wide(&host).as_ptr(),
            url.port_or_known_default().ok_or("缺少端口。")?,
            0,
        ))?;
        let req = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            wide(path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        let _ = WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy as *const u32).cast(),
            4,
        );
        check(WinHttpSendRequest(
            req.0,
            ptr::null(),
            0,
            ptr::null(),
            0,
            0,
            0,
        ))?;
        check(WinHttpReceiveResponse(req.0, ptr::null_mut()))?;
        let mut status = 0u32;
        let mut size = 4u32;
        check(WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            ptr::null_mut(),
        ))?;
        if !(200..300).contains(&status) {
            return Err(format!("下载失败（HTTP {status}）。"));
        }
        let mut content_len_buf = [0u16; 32];
        let mut cl_bytes = (content_len_buf.len() * 2) as u32;
        let total = if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            ptr::null(),
            content_len_buf.as_mut_ptr().cast(),
            &mut cl_bytes,
            ptr::null_mut(),
        ) != 0
        {
            String::from_utf16_lossy(&content_len_buf[..(cl_bytes as usize / 2)])
                .trim()
                .parse::<u64>()
                .ok()
        } else {
            None
        };
        if let Some(len) = total {
            if len > max_bytes {
                return Err("下载文件超过安全大小限制。".into());
            }
        }

        let mut file = std::fs::File::create(&temp).map_err(|e| format!("无法写入临时文件：{e}"))?;
        let mut hasher = Sha256::new();
        let mut downloaded = 0u64;
        let mut buffer = [0u8; 65536];
        loop {
            let mut n = 0u32;
            check(WinHttpReadData(
                req.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut n,
            ))?;
            if n == 0 {
                break;
            }
            let chunk = &buffer[..n as usize];
            downloaded += n as u64;
            if downloaded > max_bytes {
                return Err("下载文件超过安全大小限制。".into());
            }
            file.write_all(chunk)
                .map_err(|e| format!("写入文件失败：{e}"))?;
            hasher.update(chunk);
            on_progress(downloaded, total);
        }
        file.flush().map_err(|e| format!("保存文件失败：{e}"))?;
        drop(file);

        if let Some(expected) = expected_sha256 {
            let actual: String = hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if !actual.eq_ignore_ascii_case(expected) {
                return Err("文件 SHA-256 校验失败，请重试下载。".into());
            }
        }
        std::fs::rename(&temp, dest).map_err(|e| format!("无法替换目标文件：{e}"))?;
        Ok(())
    };

    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
