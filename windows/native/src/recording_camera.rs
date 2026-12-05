use crate::pixels::Frame;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Error, Result};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Graphics::Imaging::BitmapSize;
use windows::Media::Capture::{
    Frames::*, MediaCapture, MediaCaptureInitializationSettings, MediaCaptureMemoryPreference,
    MediaCaptureSharingMode, StreamingCaptureMode,
};
use windows::Media::MediaProperties::MediaEncodingSubtypes;
use windows::Storage::Streams::{Buffer, DataReader};
use windows::Win32::Foundation::{E_BOUNDS, E_FAIL};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

pub(super) struct Camera {
    capture: MediaCapture,
    reader: MediaFrameReader,
    event: EventRegistrationToken,
    latest: Arc<Mutex<Option<(Instant, Frame)>>>,
    _apartment: Apartment,
}

impl Camera {
    pub(super) fn start() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let apartment = Apartment;
        let groups = MediaFrameSourceGroup::FindAllAsync()?.get()?;
        for group in groups {
            for device in group.SourceInfos()? {
                if device.SourceKind()? != MediaFrameSourceKind::Color {
                    continue;
                }
                let settings = MediaCaptureInitializationSettings::new()?;
                settings.SetSourceGroup(&group)?;
                settings.SetSharingMode(MediaCaptureSharingMode::SharedReadOnly)?;
                settings.SetStreamingCaptureMode(StreamingCaptureMode::Video)?;
                settings.SetMemoryPreference(MediaCaptureMemoryPreference::Cpu)?;
                let capture = MediaCapture::new()?;
                capture.InitializeWithSettingsAsync(&settings)?.get()?;
                let source = capture.FrameSources()?.Lookup(&device.Id()?)?;
                let format = source.CurrentFormat()?.VideoFormat()?;
                let (width, height) = (format.Width()?, format.Height()?);
                let longest = width.max(height).max(1);
                let scale = |n| {
                    (u64::from(n) * u64::from(longest.min(320)) / u64::from(longest)).max(1) as u32
                };
                let subtype = MediaEncodingSubtypes::Bgra8()?;
                let size = BitmapSize {
                    Width: scale(width),
                    Height: scale(height),
                };
                let reader = capture
                    .CreateFrameReaderWithSubtypeAndSizeAsync(&source, &subtype, size)
                    .and_then(|op| op.get())
                    .or_else(|_| {
                        capture
                            .CreateFrameReaderWithSubtypeAsync(&source, &subtype)?
                            .get()
                    })?;
                reader.SetAcquisitionMode(MediaFrameReaderAcquisitionMode::Realtime)?;
                let latest = Arc::new(Mutex::new(None));
                let receiver = Arc::clone(&latest);
                let event = reader.FrameArrived(&TypedEventHandler::new(
                    move |sender: &Option<MediaFrameReader>, _| {
                        if let Some(frame) =
                            sender.as_ref().and_then(|sender| read_frame(sender).ok())
                        {
                            if let Ok(mut slot) = receiver.lock() {
                                *slot = Some((Instant::now(), frame));
                            }
                        }
                        Ok(())
                    },
                ))?;
                let camera = Self {
                    capture,
                    reader,
                    event,
                    latest,
                    _apartment: apartment,
                };
                if camera.reader.StartAsync()?.get()? != MediaFrameReaderStartStatus::Success {
                    return Err(Error::new(E_FAIL, "摄像头被占用或未获授权。"));
                }
                return Ok(camera);
            }
        }
        Err(Error::new(E_FAIL, "没有找到可用摄像头。"))
    }

    pub(super) fn draw(&self, screen: &mut Frame) {
        if let Ok(current) = self.latest.lock() {
            if let Some((_, image)) = current
                .as_ref()
                .filter(|(time, _)| time.elapsed() < Duration::from_secs(2))
            {
                composite(screen, image);
            }
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.reader.RemoveFrameArrived(self.event);
        let _ = self.reader.StopAsync().and_then(|action| action.get());
        let _ = self.reader.Close();
        let _ = self.capture.Close();
    }
}

fn read_frame(reader: &MediaFrameReader) -> Result<Frame> {
    let frame = reader.TryAcquireLatestFrame()?;
    let result = (|| {
        let image = frame.VideoMediaFrame()?.SoftwareBitmap()?;
        let width = image.PixelWidth()? as u32;
        let height = image.PixelHeight()? as u32;
        let length = Frame::byte_len(width, height)
            .filter(|&n| n != 0 && n <= 512 * 1024 * 1024)
            .ok_or_else(|| Error::new(E_BOUNDS, "摄像头尺寸无效。"))? as u32;
        let buffer = Buffer::Create(length)?;
        buffer.SetLength(length)?;
        image.CopyToBuffer(&buffer)?;
        let mut bgra = vec![0; length as usize];
        DataReader::FromBuffer(&buffer)?.ReadBytes(&mut bgra)?;
        Ok(Frame {
            x: 0,
            y: 0,
            width,
            height,
            bgra,
        })
    })();
    let _ = frame.Close();
    result
}

fn composite(screen: &mut Frame, camera: &Frame) {
    if camera.width == 0 || camera.height == 0 {
        return;
    }
    let scale = (f64::from(300.min(screen.width / 4)) / f64::from(camera.width))
        .min(f64::from(screen.height / 4) / f64::from(camera.height));
    let w = (f64::from(camera.width) * scale) as u32;
    let h = (f64::from(camera.height) * scale) as u32;
    let x0 = screen.width.saturating_sub(w + 12);
    let y0 = screen.height.saturating_sub(h + 12);
    for y in 0..h {
        for x in 0..w {
            let source =
                ((y * camera.height / h) * camera.width + (x * camera.width / w)) as usize * 4;
            let dest = (((y0 + y) * screen.width) + x0 + x) as usize * 4;
            if w >= 8 && h >= 8 && (x == 0 || y == 0 || x + 1 == w || y + 1 == h) {
                screen.bgra[dest..dest + 4].fill(255);
            } else {
                screen.bgra[dest..dest + 3].copy_from_slice(&camera.bgra[source..source + 3]);
                screen.bgra[dest + 3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_is_scaled_proportionally_and_composited_inside_the_recording() {
        let mut screen = Frame {
            x: -400,
            y: -50,
            width: 160,
            height: 120,
            bgra: [2, 3, 4, 255].repeat(160 * 120),
        };
        let camera = Frame {
            x: 0,
            y: 0,
            width: 16,
            height: 8,
            bgra: [90, 100, 110, 0].repeat(16 * 8),
        };
        composite(&mut screen, &camera);
        let pixel = |x: usize, y: usize| &screen.bgra[(y * 160 + x) * 4..(y * 160 + x) * 4 + 4];
        assert_eq!(pixel(107, 87), &[2, 3, 4, 255]);
        assert_eq!(pixel(108, 88), &[255, 255, 255, 255]);
        assert_eq!(pixel(115, 100), &[90, 100, 110, 255]);
        assert_eq!(pixel(148, 108), &[2, 3, 4, 255]);
    }
}
