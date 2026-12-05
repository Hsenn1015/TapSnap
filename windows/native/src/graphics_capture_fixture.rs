use super::{capture_window, window_bounds, WindowSource};
use crate::pixels::Rect;
use std::{
    io, mem, ptr,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    w,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT,
            RECT, WPARAM,
        },
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::*,
            StationsAndDesktops::*,
            Threading::{
                GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

fn desktop_name(handle: HDESK) -> String {
    let mut name = [0u16; 256];
    let mut used = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            handle,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            mem::size_of_val(&name) as u32,
            &mut used,
        )
    };
    if ok == 0 {
        return format!("? ({})", io::Error::last_os_error());
    }
    String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())])
}

unsafe fn connection_state() -> Option<i32> {
    let mut buf = ptr::null_mut();
    let mut bytes = 0;
    if WTSQuerySessionInformationW(
        WTS_CURRENT_SERVER_HANDLE,
        WTS_CURRENT_SESSION,
        WTSConnectState,
        &mut buf,
        &mut bytes,
    ) == 0
        || buf.is_null()
    {
        return None;
    }
    let state = (bytes >= 4).then(|| buf.cast::<i32>().read_unaligned());
    WTSFreeMemory(buf.cast());
    state
}

struct Desktop {
    original: HDESK,
    input: HDESK,
    previous_dpi: DPI_AWARENESS_CONTEXT,
    visible: bool,
    label: String,
}
impl Desktop {
    unsafe fn enter() -> Result<Self, String> {
        let original = GetThreadDesktop(GetCurrentThreadId());
        let station = GetProcessWindowStation();
        let mut flags: USEROBJECTFLAGS = mem::zeroed();
        let mut used = 0;
        if GetUserObjectInformationW(
            station,
            UOI_FLAGS,
            (&mut flags as *mut USEROBJECTFLAGS).cast(),
            mem::size_of::<USEROBJECTFLAGS>() as u32,
            &mut used,
        ) == 0
        {
            return Err(format!(
                "Cannot query window station: {}",
                io::Error::last_os_error()
            ));
        }
        let input = OpenInputDesktop(
            0,
            0,
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
        );
        let state = connection_state();
        let visible = (flags.dwFlags & WSF_VISIBLE as u32) != 0
            && !input.is_null()
            && state.is_none_or(|s| s == WTSActive || s == WTSConnected);
        let name = if input.is_null() {
            "(unavailable)".to_owned()
        } else {
            desktop_name(input)
        };
        let label = format!(
            "station={} flags={:#x} desktop={} input={name} WTS={state:?}",
            desktop_name(station),
            flags.dwFlags,
            desktop_name(original)
        );
        if visible && desktop_name(original) != name && SetThreadDesktop(input) == 0 {
            let e = io::Error::last_os_error();
            CloseDesktop(input);
            return Err(format!(
                "Cannot bind observer to input desktop {label}: {e}"
            ));
        }
        let previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        Ok(Self {
            original,
            input,
            previous_dpi,
            visible,
            label,
        })
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            if !self.previous_dpi.is_null() {
                SetThreadDpiAwarenessContext(self.previous_dpi);
            }
            if GetThreadDesktop(GetCurrentThreadId()) != self.original {
                SetThreadDesktop(self.original);
            }
            if !self.input.is_null() {
                CloseDesktop(self.input);
            }
        }
    }
}

const SHOW_COVER: u32 = WM_APP + 8;
const QUIT: u32 = WM_APP + 9;
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_NCHITTEST => HTCLIENT as LRESULT,
        WM_PAINT | WM_PRINT | WM_PRINTCLIENT => {
            let brush = if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 1 {
                WHITE_BRUSH
            } else {
                BLACK_BRUSH
            };
            let mut ps: PAINTSTRUCT = mem::zeroed();
            let dc = if msg == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                w as HDC
            };
            let mut r: RECT = mem::zeroed();
            GetClientRect(hwnd, &mut r);
            FillRect(dc, &r, GetStockObject(brush) as HBRUSH);
            if msg == WM_PAINT {
                EndPaint(hwnd, &ps);
            }
            0
        }
        SHOW_COVER => {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            UpdateWindow(hwnd);
            DwmFlush();
            0
        }
        QUIT => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

unsafe fn windows(interactive: bool) -> Result<(HWND, HWND), String> {
    let mut mi: MONITORINFO = mem::zeroed();
    mi.cbSize = mem::size_of::<MONITORINFO>() as u32;
    let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let bounds = if GetMonitorInfoW(monitor, &mut mi) != 0 {
        mi.rcWork
    } else if interactive {
        return Err(format!(
            "Cannot find desktop monitor: {}",
            io::Error::last_os_error()
        ));
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 640,
            bottom: 480,
        }
    };
    let instance = GetModuleHandleW(ptr::null());
    let cls = w!("TapSnap.GraphicsCapture.TestSurface");
    let class = WNDCLASSW {
        hInstance: instance,
        lpszClassName: cls,
        lpfnWndProc: Some(proc),
        ..mem::zeroed()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(io::Error::last_os_error().to_string());
    }
    let create = |owner, visible, marker| {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls,
            if visible {
                w!("TapSnap white source")
            } else {
                w!("TapSnap black cover")
            },
            WS_POPUP | if visible { WS_VISIBLE } else { 0 },
            bounds.left + (bounds.right - bounds.left - 160) / 2,
            bounds.top + (bounds.bottom - bounds.top - 110) / 2,
            160,
            110,
            owner,
            ptr::null_mut(),
            instance,
            marker,
        )
    };
    let white = create(ptr::null_mut(), true, 1usize as _);
    if white.is_null() {
        return Err(io::Error::last_os_error().to_string());
    }
    // An owned window stays above its owner even if another process temporarily changes the foreground window.
    let black = create(white, false, ptr::null());
    if black.is_null() {
        let e = io::Error::last_os_error();
        DestroyWindow(white);
        return Err(e.to_string());
    }
    UpdateWindow(white);
    DwmFlush();
    Ok((white, black))
}

fn describe(hwnd: HWND) -> String {
    unsafe {
        let mut cls = [0u16; 80];
        let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
        let mut r: RECT = mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        format!(
            "{:p} {} at ({},{})..({},{}) visible={}",
            hwnd,
            String::from_utf16_lossy(&cls[..len]),
            r.left,
            r.top,
            r.right,
            r.bottom,
            IsWindowVisible(hwnd)
        )
    }
}

unsafe fn above(over: HWND, under: HWND) -> bool {
    let mut current = GetTopWindow(ptr::null_mut());
    for _ in 0..4096 {
        if current == over {
            return true;
        }
        if current == under || current.is_null() {
            break;
        }
        current = GetWindow(current, GW_HWNDNEXT);
    }
    false
}

// Shell OOBE/lock surfaces can occupy a higher window band than application TOPMOST windows.
// Identify the actual owner and hit-tested surface across the fixture before reporting this case.
unsafe fn system_cover(hit: HWND, target: HWND) -> Option<String> {
    let root = GetAncestor(hit, GA_ROOT);
    if root.is_null() || IsWindowVisible(root) == 0 || !above(root, target) {
        return None;
    }
    let mut cls = [0u16; 128];
    let len = GetClassNameW(hit, cls.as_mut_ptr(), cls.len() as i32);
    if len <= 0 || String::from_utf16_lossy(&cls[..len as usize]) != "Windows.UI.Core.CoreWindow" {
        return None;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hit, &mut pid);
    if pid == 0 || pid == GetCurrentProcessId() {
        return None;
    }
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if process.is_null() {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let mut used = path.len() as u32;
    let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut used);
    CloseHandle(process);
    if ok == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&path[..used as usize]);
    let normalized = path.to_ascii_lowercase();
    let is_system = std::env::var("SystemRoot")
        .is_ok_and(|root| normalized.starts_with(&format!("{}\\", root.to_ascii_lowercase())));
    let microsoft_package = std::env::var("ProgramFiles").is_ok_and(|root| {
        normalized.starts_with(&format!(
            "{}\\windowsapps\\microsoft.",
            root.to_ascii_lowercase()
        )) || normalized.starts_with(&format!(
            "{}\\windowsapps\\microsoftwindows.",
            root.to_ascii_lowercase()
        ))
    });
    if !(is_system || microsoft_package) {
        return None;
    }
    let mut upper: RECT = mem::zeroed();
    let mut lower: RECT = mem::zeroed();
    if GetWindowRect(root, &mut upper) == 0
        || GetWindowRect(target, &mut lower) == 0
        || upper.left > lower.left
        || upper.top > lower.top
        || upper.right < lower.right
        || upper.bottom < lower.bottom
    {
        return None;
    }
    let mut pixels = Vec::new();
    for (x, y) in [
        (lower.left + 8, lower.top + 8),
        (lower.right - 9, lower.top + 8),
        (
            (lower.left + lower.right) / 2,
            (lower.top + lower.bottom) / 2,
        ),
        (lower.left + 8, lower.bottom - 9),
        (lower.right - 9, lower.bottom - 9),
    ] {
        if GetAncestor(WindowFromPhysicalPoint(POINT { x, y }), GA_ROOT) != root {
            return None;
        }
        let px = crate::capture::snapshot_recording(
            Rect {
                left: x,
                top: y,
                right: x + 1,
                bottom: y + 1,
            },
            false,
        )
        .ok()?;
        pixels.push(px.bgra);
    }
    Some(format!("system CoreWindow pid={pid} image={path}, root {}, above fixture {}, five BGRA samples {pixels:?}",describe(root),describe(target)))
}

unsafe fn wait_surface(
    point: POINT,
    source: HWND,
    cover: HWND,
    covered: bool,
    input: &str,
) -> Result<Option<String>, String> {
    let target = if covered { cover } else { source };
    let expected = if covered { 0 } else { 255 };
    let square = Rect {
        left: point.x,
        top: point.y,
        right: point.x + 1,
        bottom: point.y + 1,
    };
    let start = Instant::now();
    loop {
        let hit = WindowFromPhysicalPoint(point);
        let foremost = above(cover, source);
        let screen = crate::capture::snapshot_recording(square, false)?;
        if hit == target
            && screen.bgra == [expected, expected, expected, 255]
            && (!covered || foremost)
        {
            return Ok(None);
        }
        if start.elapsed() > Duration::from_secs(2) {
            if let Some(system) = system_cover(hit, target) {
                return Ok(Some(system));
            }
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(format!("Desktop {input}, point ({},{}), expected {} from {}, hit {}, screen BGRA {:?}, cover above target={foremost}, source {}, cover {}",
                point.x,point.y,expected,describe(target),describe(hit),screen.bgra,describe(source),describe(cover)));
        }
        DwmFlush();
        thread::sleep(Duration::from_millis(40));
    }
}

pub(super) fn verify() -> Result<(), String> {
    let desktop = unsafe { Desktop::enter()? };
    let input = desktop.label.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    let gui = thread::spawn(move || unsafe {
        let configured = Desktop::enter().and_then(|d| {
            let handles = windows(d.visible)?;
            Ok((d, handles))
        });
        let (_desktop, (white, black)) = match configured {
            Ok(v) => v,
            Err(e) => {
                let _ = tx.send(Err(e));
                return;
            }
        };
        let actual = desktop_name(GetThreadDesktop(GetCurrentThreadId()));
        let _ = tx.send(Ok((white as usize, black as usize, actual)));
        let mut msg = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        DestroyWindow(black);
        DestroyWindow(white);
    });
    let (white, black, fixture_desktop) = rx
        .recv_timeout(Duration::from_secs(15))
        .map_err(|e| e.to_string())??;
    let (white, black) = (white as HWND, black as HWND);
    let result = (|| -> Result<(), String> {
        unsafe {
            let observer = desktop_name(GetThreadDesktop(GetCurrentThreadId()));
            if observer != fixture_desktop {
                return Err(format!(
                    "Observer desktop {observer} differs from fixture desktop {fixture_desktop} ({input})"
                ));
            }
            let (outer, visible) = window_bounds(white)?;
            let center = POINT {
                x: (visible.left + visible.right) / 2,
                y: (visible.top + visible.bottom) / 2,
            };
            let mut obstructions = Vec::new();
            if desktop.visible {
                obstructions.extend(wait_surface(center, white, black, false, &input)?);
            }
            SendMessageW(black, SHOW_COVER, 0, 0);
            let mut upper: RECT = mem::zeroed();
            if GetWindowRect(black, &mut upper) == 0
                || IsWindowVisible(white) == 0
                || IsWindowVisible(black) == 0
                || upper.left > outer.left
                || upper.top > outer.top
                || upper.right < outer.right
                || upper.bottom < outer.bottom
                || !above(black, white)
            {
                return Err(format!(
                    "Fixture windows do not fully overlap in correct order on {input}: {} / {}",
                    describe(white),
                    describe(black)
                ));
            }
            let region = Rect {
                left: outer.left,
                top: outer.top,
                right: outer.right,
                bottom: outer.bottom,
            };
            for (hwnd, color) in [(white, 255), (black, 0)] {
                let printed = crate::capture::print_window(hwnd, region)?;
                if !printed
                    .bgra
                    .chunks_exact(4)
                    .all(|p| p == [color, color, color, 255])
                {
                    return Err(format!(
                        "Unexpected independent window pixels in {} on {input}",
                        describe(hwnd)
                    ));
                }
            }
            if desktop.visible {
                obstructions.extend(wait_surface(center, white, black, true, &input)?);
            }
            let (image, method) = capture_window(white, outer, visible)?;
            if method == WindowSource::Desktop {
                return Err(format!(
                    "Window capture fell back to desktop pixels on {input}"
                ));
            }
            if image.width != 160 || image.height != 110 {
                return Err(format!(
                    "Wrong window size {}×{}",
                    image.width, image.height
                ));
            }
            let offset = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
            if image.bgra[offset..offset + 4] != [255, 255, 255, 255] {
                return Err(format!(
                    "Expected white window behind black cover, got {:?}",
                    &image.bgra[offset..offset + 4]
                ));
            }
            if !above(black, white) {
                return Err("Window capture changed the source Z-order".into());
            }
            if desktop.visible {
                obstructions.extend(wait_surface(center, white, black, true, &input)?);
            }
            println!("Window capture via {method:?}, independent foreground black/background white verified; {input}");
            if !desktop.visible {
                println!("No interactive input session; presentation not sampled.");
            } else if obstructions.is_empty() {
                println!("Presented desktop pixels changed white to black and remained black.");
            } else {
                println!("The system shell obscured the fixture; desktop presentation of the fixture was not verified.");
                for obstruction in obstructions {
                    println!("{obstruction}");
                }
            }
            Ok(())
        }
    })();
    unsafe {
        PostMessageW(black, QUIT, 0, 0);
    }
    gui.join().map_err(|_| "Fixture message loop failed")?;
    result
}
