use super::audio::{Mode, Track};
use crate::pixels::Frame;
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

pub(super) const DEFAULT_FPS: u32 = 30;

pub(super) fn bitrate(width: u32, height: u32) -> u32 {
    (u64::from(width) * u64::from(height) * 4).clamp(500_000, 40_000_000) as u32
}

pub(super) enum Encoder {
    Mp4(Mp4),
    Gif(gif::Encoder<File>),
}

impl Encoder {
    pub fn new(
        path: &Path,
        width: u32,
        height: u32,
        gif_format: bool,
        audio: Mode,
        fps: u32,
    ) -> Result<Self, String> {
        if gif_format {
            let width = u16::try_from(width).map_err(|_| "GIF 宽度超限。")?;
            let height = u16::try_from(height).map_err(|_| "GIF 高度超限。")?;
            let file = File::create(path).map_err(|e| e.to_string())?;
            let mut gif = gif::Encoder::new(file, width, height, &[]).map_err(|e| e.to_string())?;
            gif.set_repeat(gif::Repeat::Infinite)
                .map_err(|e| e.to_string())?;
            Ok(Self::Gif(gif))
        } else {
            Mp4::new(path, width, height, audio, fps)
                .map(Self::Mp4)
                .map_err(|e| format!("创建 MP4 录制流失败：{e}"))
        }
    }

    pub fn push(
        &mut self,
        frame: &Frame,
        time: Duration,
        duration: Duration,
    ) -> Result<(), String> {
        match self {
            Self::Mp4(mp4) => mp4.push(frame, time, duration).map_err(|e| e.to_string()),
            Self::Gif(gif) => {
                let rgb: Vec<u8> = frame
                    .bgra
                    .chunks_exact(4)
                    .flat_map(|p| [p[2], p[1], p[0]])
                    .collect();
                let mut image =
                    gif::Frame::from_rgb_speed(frame.width as u16, frame.height as u16, &rgb, 15);
                image.delay = ((duration.as_millis() + 5) / 10).clamp(1, u16::MAX as u128) as u16;
                gif.write_frame(&image).map_err(|e| e.to_string())
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool, at: Duration) -> Result<(), String> {
        if let Self::Mp4(mp4) = self {
            if let Some(audio) = mp4.audio.as_mut() {
                unsafe {
                    if paused {
                        audio.pause(&mp4.writer, at)
                    } else {
                        audio.resume(at)
                    }
                }
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<Option<String>, String> {
        match self {
            Self::Mp4(mut mp4) => unsafe {
                if let Some(audio) = mp4.audio.as_mut() {
                    audio
                        .write_until(&mp4.writer, mp4.last_end, true)
                        .map_err(|e| e.to_string())?;
                }
                mp4.writer.Finalize().map_err(|e| e.to_string())?;
                Ok(mp4.audio.as_mut().and_then(|a| a.warning.take()))
            },
            Self::Gif(gif) => gif.into_inner().map(|_| None).map_err(|e| e.to_string()),
        }
    }
}

pub(super) struct Foundation;
impl Foundation {
    pub(super) fn start() -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(error);
            }
        }
        Ok(Self)
    }
}

impl Drop for Foundation {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub(super) struct Mp4 {
    writer: IMFSinkWriter,
    stream: u32,
    audio: Option<Track>,
    last_end: Duration,
    _foundation: Foundation,
}

impl Mp4 {
    fn new(
        path: &Path,
        width: u32,
        height: u32,
        audio: Mode,
        fps: u32,
    ) -> windows::core::Result<Self> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let width = width.next_multiple_of(2);
        let height = height.next_multiple_of(2);
        unsafe {
            let foundation = Foundation::start()?;
            let writer = MFCreateSinkWriterFromURL(PCWSTR(wide.as_ptr()), None, None)?;
            let output = video_type(&MFVideoFormat_H264, width, height, fps)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(width, height))?;
            let stream = writer.AddStream(&output)?;
            let input = video_type(&MFVideoFormat_NV12, width, height, fps)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width)?;
            writer.SetInputMediaType(stream, &input, None)?;
            let mut audio = Track::add(&writer, audio)?;
            writer.BeginWriting()?;
            if let Some(audio) = audio.as_mut() {
                audio.begin(Duration::ZERO)?;
            }
            Ok(Self {
                writer,
                stream,
                audio,
                last_end: Duration::ZERO,
                _foundation: foundation,
            })
        }
    }

    fn push(
        &mut self,
        frame: &Frame,
        time: Duration,
        duration: Duration,
    ) -> windows::core::Result<()> {
        let size = u64::from(frame.width.next_multiple_of(2))
            * u64::from(frame.height.next_multiple_of(2))
            * 3
            / 2;
        let size = u32::try_from(size).map_err(|_| {
            windows::core::Error::new(windows::Win32::Foundation::E_BOUNDS, "录制区域太大。")
        })?;
        unsafe {
            let buffer = MFCreateMemoryBuffer(size)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            bgra_to_nv12(frame, std::slice::from_raw_parts_mut(data, size as usize));
            buffer.Unlock()?;
            buffer.SetCurrentLength(size)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime((time.as_nanos() / 100) as i64)?;
            sample.SetSampleDuration((duration.as_nanos() / 100).max(1) as i64)?;
            self.writer.WriteSample(self.stream, &sample)?;
            self.last_end = time + duration;
            if let Some(audio) = self.audio.as_mut() {
                audio.write_until(&self.writer, self.last_end, false)?;
            }
            Ok(())
        }
    }
}

pub(super) unsafe fn video_type(
    format: &GUID,
    width: u32,
    height: u32,
    fps: u32,
) -> windows::core::Result<IMFMediaType> {
    let media = MFCreateMediaType()?;
    media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    media.SetGUID(&MF_MT_SUBTYPE, format)?;
    media.SetUINT64(
        &MF_MT_FRAME_SIZE,
        (u64::from(width) << 32) | u64::from(height),
    )?;
    media.SetUINT64(&MF_MT_FRAME_RATE, (u64::from(fps) << 32) | 1)?;
    media.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
    media.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    media.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32)?;
    Ok(media)
}

// NV12 uses one chroma sample per 2x2 luma block. Extend the right and bottom
// edges by one pixel when an odd-sized selection needs an even H.264 frame.
pub(super) fn bgra_to_nv12(frame: &Frame, dest: &mut [u8]) {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let stride = width.next_multiple_of(2);
    let (luma, chroma) = dest.split_at_mut(stride * height.next_multiple_of(2));
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let (mut red, mut green, mut blue) = (0, 0, 0);
            for dy in 0..2 {
                let sy = (y + dy).min(height - 1);
                for dx in 0..2 {
                    let sx = (x + dx).min(width - 1);
                    let p = &frame.bgra[(sy * width + sx) * 4..];
                    let (b, g, r) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
                    luma[(y + dy) * stride + x + dx] =
                        (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
                    red += r;
                    green += g;
                    blue += b;
                }
            }
            let (r, g, b) = ((red + 2) / 4, (green + 2) / 4, (blue + 2) / 4);
            let uv = (y / 2) * stride + x;
            chroma[uv] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
            chroma[uv + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_odd_sized_nv12_and_keeps_bgra_channels_in_order() {
        let frame = Frame {
            x: -7,
            y: 0,
            width: 1,
            height: 1,
            bgra: vec![0, 0, 255, 255],
        };
        let mut nv12 = [0; 6];
        bgra_to_nv12(&frame, &mut nv12);
        assert_eq!(nv12, [82, 82, 82, 82, 90, 240]);
    }

    #[test]
    fn writes_playable_animated_gif_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gif");
        let frame = Frame {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            bgra: [0, 0, 255, 255].repeat(4),
        };
        let mut encoder = Encoder::new(&path, 2, 2, true, Mode::Silent, 10).unwrap();
        let interval = Duration::from_millis(100);
        encoder.push(&frame, Duration::ZERO, interval).unwrap();
        encoder.push(&frame, interval, interval).unwrap();
        encoder.finish().unwrap();
        let mut decoder = gif::DecodeOptions::new()
            .read_info(File::open(&path).unwrap())
            .unwrap();
        for _ in 0..2 {
            assert_eq!(decoder.read_next_frame().unwrap().unwrap().delay, 10);
        }
        assert!(decoder.read_next_frame().unwrap().is_none());
    }

    #[test]
    fn windows_can_decode_the_saved_mp4_with_precise_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("原生录屏.mp4");
        let frame = Frame {
            x: -20,
            y: 0,
            width: 63,
            height: 63,
            bgra: [10, 80, 220, 255].repeat(63 * 63),
        };
        let mut encoder = Encoder::new(&path, 63, 63, false, Mode::Silent, 10).unwrap();
        for i in 0..5 {
            encoder
                .push(
                    &frame,
                    Duration::from_millis(i * 100),
                    Duration::from_millis(100),
                )
                .unwrap();
        }
        encoder.finish().unwrap();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let _foundation = Foundation::start().unwrap();
            let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None).unwrap();
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let native = reader.GetNativeMediaType(stream, 0).unwrap();
            assert_eq!(native.GetGUID(&MF_MT_SUBTYPE).unwrap(), MFVideoFormat_H264);
            assert_eq!(
                native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap(),
                (64u64 << 32) | 64
            );
            let decoded = MFCreateMediaType().unwrap();
            decoded
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .unwrap();
            decoded
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .unwrap();
            reader.SetCurrentMediaType(stream, None, &decoded).unwrap();
            let mut frames = 0;
            for _ in 0..16 {
                let (mut sample, mut flags) = (None, 0);
                reader
                    .ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .unwrap();
                if let Some(sample) = sample {
                    assert!(sample.GetTotalLength().unwrap() >= 64 * 64 * 3 / 2);
                    frames += 1;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            assert_eq!(frames, 5);
        }
    }
}
