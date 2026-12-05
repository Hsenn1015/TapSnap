use crate::pixels::{Frame, Rect};
use std::{
    mem, ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{factory, Error, Interface, Result as WinResult},
    Foundation::{EventRegistrationToken, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{E_BOUNDS, E_FAIL, E_POINTER, HMODULE, HWND, RPC_E_CHANGED_MODE},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
        },
    },
};
use windows_sys::Win32::{
    Foundation as sys,
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::*,
    },
    UI::WindowsAndMessaging::{GetWindowRect, IsIconic},
};

struct Apartment(bool);
impl Apartment {
    fn open() -> WinResult<Self> {
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self(true)),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(Self(false)),
            Err(e) => Err(e),
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() };
        }
    }
}

enum Source {
    Window(HWND),
    Monitor(HMONITOR),
}

pub(crate) struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    item: GraphicsCaptureItem,
    device: IDirect3DDevice,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    size: SizeInt32,
    source_box: D3D11_BOX,
    x: i32,
    y: i32,
    ready: bool,
    arrived: Receiver<()>,
    closed: Arc<AtomicBool>,
    frame_token: EventRegistrationToken,
    close_token: EventRegistrationToken,
    // Drop the native/WinRT objects before balancing RoInitialize on their owning thread.
    _apartment: Apartment,
}

impl Capture {
    pub(crate) fn monitor(region: Rect, cursor: bool) -> WinResult<Self> {
        let rect = sys::RECT {
            left: region.left,
            top: region.top,
            right: region.right,
            bottom: region.bottom,
        };
        let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
        let mut info: MONITORINFO = unsafe { mem::zeroed() };
        info.cbSize = mem::size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return Err(Error::new(E_BOUNDS, "找不到录屏显示器"));
        }
        let a = info.rcMonitor;
        if region.left < a.left
            || region.top < a.top
            || region.right > a.right
            || region.bottom > a.bottom
            || region.right <= region.left
            || region.bottom <= region.top
        {
            return Err(Error::new(E_BOUNDS, "选区跨越显示器"));
        }
        Self::open(
            Source::Monitor(HMONITOR(monitor)),
            Some((region, a.left, a.top)),
            cursor,
        )
    }

    fn open(source: Source, region: Option<(Rect, i32, i32)>, cursor: bool) -> WinResult<Self> {
        let apartment = Apartment::open()?;
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(Error::new(E_FAIL, "设备不支持 Windows 图形捕获"));
        }
        let interop: IGraphicsCaptureItemInterop =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match source {
                Source::Window(hwnd) => interop.CreateForWindow(hwnd)?,
                Source::Monitor(h) => interop.CreateForMonitor(h)?,
            }
        };
        let size = item.Size()?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(Error::new(E_BOUNDS, "图形捕获源没有有效像素"));
        }
        let (area, x, y) = if let Some((r, l, t)) = region {
            (
                Rect {
                    left: r.left - l,
                    top: r.top - t,
                    right: r.right - l,
                    bottom: r.bottom - t,
                },
                r.left,
                r.top,
            )
        } else {
            (
                Rect {
                    left: 0,
                    top: 0,
                    right: size.Width,
                    bottom: size.Height,
                },
                0,
                0,
            )
        };
        if area.right > size.Width || area.bottom > size.Height {
            return Err(Error::new(E_BOUNDS, "录屏区域与显示器尺寸不一致"));
        }
        let (w, h) = (
            (area.right - area.left) as u32,
            (area.bottom - area.top) as u32,
        );
        if Frame::byte_len(w, h)
            .filter(|bytes| *bytes <= 512 * 1024 * 1024)
            .is_none()
        {
            return Err(Error::new(E_BOUNDS, "图像超过 512 MiB"));
        }
        let mut d3d = None;
        let mut context = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut context),
            )?;
        }
        let d3d = d3d.ok_or_else(|| Error::from(E_POINTER))?;
        let context = context.ok_or_else(|| Error::from(E_POINTER))?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut staging = None;
        unsafe {
            d3d.CreateTexture2D(&desc, None, Some(&mut staging))?;
        }
        let staging = staging.ok_or_else(|| Error::from(E_POINTER))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        if let Err(e) = session.SetIsCursorCaptureEnabled(cursor) {
            if !cursor {
                return Err(e);
            }
        }
        let (send, arrived) = mpsc::sync_channel(1);
        let frame_token = pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = send.try_send(());
            Ok(())
        }))?;
        let closed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&closed);
        let close_token = item.Closed(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Release);
            Ok(())
        }))?;
        let capture = Self {
            session,
            pool,
            item,
            device,
            context,
            staging,
            size,
            source_box: D3D11_BOX {
                left: area.left as u32,
                top: area.top as u32,
                front: 0,
                right: area.right as u32,
                bottom: area.bottom as u32,
                back: 1,
            },
            x,
            y,
            ready: false,
            arrived,
            closed,
            frame_token,
            close_token,
            _apartment: apartment,
        };
        capture.session.StartCapture()?;
        Ok(capture)
    }

    fn update(&mut self, frame: &Direct3D11CaptureFrame) -> WinResult<()> {
        let content = frame.ContentSize()?;
        if content.Width != self.size.Width || content.Height != self.size.Height {
            return Err(Error::new(E_BOUNDS, "图形捕获源的尺寸已改变"));
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut src = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut src);
        }
        if src.Width < self.source_box.right
            || src.Height < self.source_box.bottom
            || src.Format != DXGI_FORMAT_B8G8R8A8_UNORM
        {
            return Err(Error::new(E_BOUNDS, "图形捕获纹理不匹配"));
        }
        unsafe {
            self.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&self.source_box),
            );
        }
        self.ready = true;
        Ok(())
    }

    pub(crate) fn frame(&mut self) -> WinResult<Frame> {
        let deadline = Instant::now() + Duration::from_millis(850);
        loop {
            if self.closed.load(Ordering::Acquire) {
                return Err(Error::new(E_FAIL, "图形捕获源已关闭"));
            }
            // A static desktop can leave the pool empty for as long as the pixels remain unchanged.
            // The GPU staging texture retains its last contents without retaining a frame-pool lease.
            let signaled = if self.ready {
                self.arrived.try_recv().is_ok()
            } else {
                self.arrived
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| Error::new(E_FAIL, "等待图形捕获画面超时"))?;
                true
            };
            if signaled {
                for _ in 0..2 {
                    match self.pool.TryGetNextFrame() {
                        Ok(frame) => {
                            let result = self.update(&frame);
                            let closed = frame.Close();
                            result?;
                            closed?;
                        }
                        Err(e) if e.code() == E_POINTER || e.code() == Error::empty().code() => {
                            break
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            if self.ready {
                break;
            }
            if Instant::now() >= deadline {
                return Err(Error::new(E_FAIL, "未收到图形捕获画面"));
            }
        }
        let (w, h) = (
            self.source_box.right - self.source_box.left,
            self.source_box.bottom - self.source_box.top,
        );
        read_staging(&self.context, &self.staging, self.x, self.y, w, h)
    }
}

fn read_staging(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> WinResult<Frame> {
    let stride = w as usize * 4;
    let mut bgra = vec![0u8; stride * h as usize];
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        // Do not wait indefinitely for an unresponsive driver. The caller can fall back to GDI.
        let deadline = Instant::now() + Duration::from_millis(300);
        loop {
            match context.Map(
                staging,
                0,
                D3D11_MAP_READ,
                D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                Some(&mut mapped),
            ) {
                Ok(()) => break,
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < deadline => {
                    context.Flush();
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(e),
            }
        }
        if mapped.pData.is_null() || (mapped.RowPitch as usize) < stride {
            context.Unmap(staging, 0);
            return Err(Error::new(E_BOUNDS, "图形捕获像素步幅无效"));
        }
        for (i, row) in bgra.chunks_exact_mut(stride).enumerate() {
            ptr::copy_nonoverlapping(
                mapped.pData.cast::<u8>().add(i * mapped.RowPitch as usize),
                row.as_mut_ptr(),
                stride,
            );
        }
        context.Unmap(staging, 0);
    }
    for pixel in bgra.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(Frame {
        x,
        y,
        width: w,
        height: h,
        bgra,
    })
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.item.RemoveClosed(self.close_token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        let _ = self.device.Close();
    }
}

fn window_bounds(hwnd: sys::HWND) -> Result<(sys::RECT, sys::RECT), String> {
    let mut outer: sys::RECT = unsafe { mem::zeroed() };
    if hwnd.is_null()
        || unsafe { IsIconic(hwnd) != 0 || GetWindowRect(hwnd, &mut outer) == 0 }
        || outer.right <= outer.left
        || outer.bottom <= outer.top
    {
        return Err("未找到可截取的活动窗口".into());
    }
    let mut visible = outer;
    let status = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut visible as *mut sys::RECT).cast(),
            mem::size_of::<sys::RECT>() as u32,
        )
    };
    if status < 0 || visible.right <= visible.left || visible.bottom <= visible.top {
        visible = outer;
    }
    Ok((outer, visible))
}

pub(crate) fn window(hwnd: sys::HWND) -> Result<Frame, String> {
    use windows_sys::Win32::{
        System::Threading::GetCurrentProcessId, UI::WindowsAndMessaging::GetWindowThreadProcessId,
    };
    let (outer, visible) = window_bounds(hwnd)?;
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid == GetCurrentProcessId() } {
        return Err("请选择其他应用的窗口".into());
    }
    capture_window(hwnd, outer, visible)
}

fn capture_window(hwnd: sys::HWND, outer: sys::RECT, visible: sys::RECT) -> Result<Frame, String> {
    let to_rect = |r: sys::RECT| Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let visible_rect = to_rect(visible);
    // A foreign window may never answer WM_PRINT. Keep at most one such worker and
    // let the caller take a normal desktop snapshot if the compositor or client stalls.
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_ok()
    {
        let address = hwnd as usize;
        let (send, result) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("tapsnap-window-capture".into())
            .spawn(move || {
                struct Reset;
                impl Drop for Reset {
                    fn drop(&mut self) {
                        BUSY.store(false, Ordering::Release);
                    }
                }
                let _reset = Reset;
                let captured = Capture::open(Source::Window(HWND(address as _)), None, false)
                    .and_then(|mut c| c.frame());
                let frame = match captured {
                    Ok(mut frame) => {
                        let r = if (outer.right - outer.left) as u32 == frame.width
                            && (outer.bottom - outer.top) as u32 == frame.height
                        {
                            outer
                        } else {
                            visible
                        };
                        frame.x = r.left;
                        frame.y = r.top;
                        Some(frame)
                    }
                    Err(_) => {
                        let full = to_rect(outer);
                        crate::capture::print_window(address as _, full)
                            .ok()
                            .and_then(|image| {
                                if full == visible_rect {
                                    Some(image)
                                } else {
                                    image.crop(visible_rect)
                                }
                            })
                    }
                };
                let _ = send.send(frame);
            });
        if worker.is_err() {
            BUSY.store(false, Ordering::Release);
        } else if let Ok(Some(frame)) = result.recv_timeout(Duration::from_millis(2200)) {
            return Ok(frame);
        }
    }
    crate::capture::snapshot_region(visible_rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_texture_copies_only_requested_pixels_with_gpu_pitch() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        unsafe {
            let mut d3d = None;
            let mut ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                Some(&mut ctx),
            )
            .unwrap();
            let d3d = d3d.unwrap();
            let ctx = ctx.unwrap();
            let pixels = (0..9u8)
                .flat_map(|y| (0..13).flat_map(move |x| [x, y, 137, 0]))
                .collect::<Vec<_>>();
            let input = D3D11_SUBRESOURCE_DATA {
                pSysMem: pixels.as_ptr().cast(),
                SysMemPitch: 13 * 4,
                SysMemSlicePitch: 0,
            };
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 13,
                Height: 9,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let mut src = None;
            d3d.CreateTexture2D(&desc, Some(&input), Some(&mut src))
                .unwrap();
            let out = D3D11_TEXTURE2D_DESC {
                Width: 5,
                Height: 3,
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            };
            let mut dst = None;
            d3d.CreateTexture2D(&out, None, Some(&mut dst)).unwrap();
            let dst = dst.unwrap();
            let crop = D3D11_BOX {
                left: 3,
                top: 2,
                front: 0,
                right: 8,
                bottom: 5,
                back: 1,
            };
            ctx.CopySubresourceRegion(&dst, 0, 0, 0, 0, &src.unwrap(), 0, Some(&crop));
            let frame = read_staging(&ctx, &dst, -203, 8, 5, 3).unwrap();
            assert_eq!(
                (frame.x, frame.y, frame.width, frame.height),
                (-203, 8, 5, 3)
            );
            assert_eq!(
                frame.bgra,
                (2..5u8)
                    .flat_map(|y| (3..8).flat_map(move |x| [x, y, 137, 255]))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_covered_window_keeps_its_own_pixels() {
        use windows_sys::{
            w,
            Win32::{Graphics::Dwm::DwmFlush, UI::WindowsAndMessaging::*},
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let gui = std::thread::spawn(move || unsafe {
            let create = |style: u32| {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("TapSnap capture fixture"),
                    WS_POPUP | WS_VISIBLE | style,
                    70,
                    70,
                    160,
                    110,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            let white = create(6);
            let black = create(4); // SS_WHITERECT, SS_BLACKRECT
            if white.is_null() || black.is_null() {
                let _ = tx.send(None);
                return;
            }
            SetWindowPos(black, HWND_TOPMOST, 70, 70, 160, 110, SWP_SHOWWINDOW);
            UpdateWindow(white);
            UpdateWindow(black);
            DwmFlush();
            let _ = tx.send(Some((white as usize, black as usize)));
            let mut msg = mem::zeroed();
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_APP + 9 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            DestroyWindow(black);
            DestroyWindow(white);
        });
        let (white, black) = rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .expect("desktop windows");
        let result = (|| -> Result<(), String> {
            let (outer, visible) = window_bounds(white as _)?;
            let center = sys::POINT {
                x: (visible.left + visible.right) / 2,
                y: (visible.top + visible.bottom) / 2,
            };
            if unsafe { WindowFromPoint(center) } != black as _ {
                return Err("Target fixture is not occluded".into());
            }
            let image = capture_window(white as _, outer, visible)?;
            if image.width != 160 || image.height != 110 {
                return Err(format!(
                    "Wrong window size {}x{}",
                    image.width, image.height
                ));
            }
            let offset = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
            if image.bgra[offset..offset + 4] != [255, 255, 255, 255] {
                return Err(format!(
                    "Expected white under black cover, got {:?}",
                    &image.bgra[offset..offset + 4]
                ));
            }
            Ok(())
        })();
        unsafe {
            PostMessageW(black as _, WM_APP + 9, 0, 0);
        }
        gui.join().unwrap();
        result.unwrap();
    }
}
