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
