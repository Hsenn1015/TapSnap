use super::gif_export::{rgba_frame, sample_bytes, sample_nv12};
use super::{audio, video};
use crate::pixels::Frame;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    None,
    Slate,
    Light,
    Dark,
}
impl Backdrop {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Slate,
            Self::Slate => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无背景",
            Self::Slate => "蓝灰圆角",
            Self::Light => "浅色圆角",
            Self::Dark => "深色圆角",
        }
    }
    fn color(self) -> [u8; 4] {
        match self {
            Self::Slate => [62, 81, 113, 255],
            Self::Light => [237, 239, 243, 255],
            _ => [24, 26, 32, 255],
        }
    }
}

// Frame size stays unchanged. Scale the entire recording inside the backing canvas
// before clipping its corners so that no edge of a user's desktop is cropped.
pub fn backdrop(pixels: &mut Vec<u8>, width: u32, height: u32, theme: Backdrop, bgra: bool) {
    if theme == Backdrop::None || width < 8 || height < 8 {
        return;
    }
    let pad = (width.min(height) / 20).clamp(2, 64);
    let (w, h) = (width - 2 * pad, height - 2 * pad);
    let radius = (w.min(h) / 15).clamp(1, 24);
    let mut color = theme.color();
    if bgra {
        color.swap(0, 2);
    }
    let mut out = color.repeat(width as usize * height as usize);
    for y in 0..h {
        for x in 0..w {
            let dx = radius.saturating_sub(x.min(w - 1 - x));
            let dy = radius.saturating_sub(y.min(h - 1 - y));
            if dx * dx + dy * dy > radius * radius {
                continue;
            }
            let sx = (u64::from(x) * u64::from(width) / u64::from(w)) as usize;
            let sy = (u64::from(y) * u64::from(height) / u64::from(h)) as usize;
            let from = (sy * width as usize + sx) * 4;
            let to = ((y + pad) as usize * width as usize + (x + pad) as usize) * 4;
            out[to..to + 4].copy_from_slice(&pixels[from..from + 4]);
        }
    }
    *pixels = out;
}

#[derive(Copy, Clone, Debug)]
pub struct Style {
    pub speed: f64,
    pub backdrop: Backdrop,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            speed: 1.0,
            backdrop: Backdrop::None,
        }
    }
}
impl Style {
    pub fn edited(self) -> bool {
        self.backdrop != Backdrop::None || (self.speed - 1.0).abs() > 0.00001
    }
    pub fn gif_delay(self, start: u64, end: u64, origin: u64) -> u64 {
        let tick = |value: u64| ((value.saturating_sub(origin) as f64) / self.speed).round() as u64;
        tick(end).saturating_sub(tick(start))
    }
}

unsafe fn write_sample(
    writer: &IMFSinkWriter,
    stream: u32,
    buf: &[u8],
    time: i64,
    duration: i64,
) -> windows::core::Result<()> {
    if buf.is_empty() {
        return Ok(());
    }
    let len = u32::try_from(buf.len()).map_err(|_| Error::new(E_FAIL, "媒体帧太大。"))?;
    let memory = MFCreateMemoryBuffer(len)?;
    let mut raw = std::ptr::null_mut();
    memory.Lock(&mut raw, None, None)?;
    std::ptr::copy_nonoverlapping(buf.as_ptr(), raw, buf.len());
    memory.Unlock()?;
    memory.SetCurrentLength(len)?;
    let sample = MFCreateSample()?;
    sample.AddBuffer(&memory)?;
    sample.SetSampleTime(time)?;
    sample.SetSampleDuration(duration.max(1))?;
    writer.WriteSample(stream, &sample)
}

pub fn transcode(src: &Path, dst: &Path, style: Style, fps: u32) -> Result<(), String> {
    let _foundation = video::Foundation::start().map_err(|e| e.to_string())?;
    let url = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let src = url(src);
    let dst = url(dst);
    unsafe {
        (|| -> windows::core::Result<()> {
            let reader = MFCreateSourceReaderFromURL(PCWSTR(src.as_ptr()), None)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            let writer = MFCreateSinkWriterFromURL(PCWSTR(dst.as_ptr()), None, None)?;
            let mut image = None;
            let mut sound = None;
            for index in 0..32 {
                let Ok(native) = reader.GetNativeMediaType(index, 0) else {
                    break;
                };
                let major = native.GetGUID(&MF_MT_MAJOR_TYPE)?;
                if major == MFMediaType_Video && image.is_none() {
                    let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
                    let (w, h) = ((size >> 32) as u32, size as u32);
                    let output = video::video_type(&MFVideoFormat_H264, w, h, fps)?;
                    output.SetUINT32(&MF_MT_AVG_BITRATE, video::bitrate(w, h))?;
                    let id = writer.AddStream(&output)?;
                    let input = video::video_type(&MFVideoFormat_NV12, w, h, fps)?;
                    input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
                    writer.SetInputMediaType(id, &input, None)?;
                    let decoded = MFCreateMediaType()?;
                    decoded.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    decoded.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                    reader.SetCurrentMediaType(index, None, &decoded)?;
                    reader.SetStreamSelection(index, true)?;
                    image = Some((index, id, w, h));
                } else if major == MFMediaType_Audio && sound.is_none() {
                    let id = writer.AddStream(&audio::audio_type(true)?)?;
                    let pcm = audio::audio_type(false)?;
                    writer.SetInputMediaType(id, &pcm, None)?;
                    reader.SetCurrentMediaType(index, None, &pcm)?;
                    reader.SetStreamSelection(index, true)?;
                    sound = Some((index, id));
                }
            }
            let (video_index, video_out, w, h) =
                image.ok_or_else(|| Error::new(E_FAIL, "录屏没有图像轨道。"))?;
            if w > u16::MAX as u32 || h > u16::MAX as u32 || w % 2 != 0 || h % 2 != 0 {
                return Err(Error::new(E_FAIL, "无效的视频尺寸。"));
            }
            writer.BeginWriting()?;
            let mut video_done = false;
            let mut audio_done = sound.is_none();
            let mut pcm_written = 0i64;
            while !video_done || !audio_done {
                let (mut index, mut flags, mut stamp, mut sample) = (0, 0, 0, None);
                reader.ReadSample(
                    MF_SOURCE_READER_ANY_STREAM.0 as u32,
                    0,
                    Some(&mut index),
                    Some(&mut flags),
                    Some(&mut stamp),
                    Some(&mut sample),
                )?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(Error::new(E_FAIL, "读取成片失败。"));
                }
                if let Some(sample) = sample {
                    if index == video_index {
                        let bytes = sample_nv12(&reader, index, &sample, w, h)?;
                        let length = w as usize * h as usize * 3 / 2;
                        let encoded = if style.backdrop == Backdrop::None && bytes.len() == length {
                            bytes
                        } else {
                            let mut rgba =
                                rgba_frame(&bytes, w as usize, h as usize, w as u16, h as u16)
                                    .map_err(|s| Error::new(E_FAIL, s))?;
                            backdrop(&mut rgba, w, h, style.backdrop, false);
                            for p in rgba.chunks_exact_mut(4) {
                                p.swap(0, 2);
                            }
                            let frame = Frame {
                                x: 0,
                                y: 0,
                                width: w,
                                height: h,
                                bgra: rgba,
                            };
                            let mut encoded = vec![0; w as usize * h as usize * 3 / 2];
                            video::bgra_to_nv12(&frame, &mut encoded);
                            encoded
                        };
                        let duration = sample
                            .GetSampleDuration()
                            .unwrap_or(10_000_000 / i64::from(fps));
                        let remap = |t: i64| (t as f64 / style.speed).round() as i64;
                        write_sample(
                            &writer,
                            video_out,
                            &encoded,
                            remap(stamp),
                            remap(stamp + duration) - remap(stamp),
                        )?;
                    } else if let Some((_, id)) = sound.filter(|(stream, _)| *stream == index) {
                        let bytes = sample_bytes(&sample)?;
                        let source_start =
                            ((stamp as f64) * 48_000.0 / 10_000_000.0).round() as i64;
                        let source_end = source_start + (bytes.len() / 4) as i64;
                        let first =
                            pcm_written.max((source_start as f64 / style.speed).ceil() as i64);
                        let end = (source_end as f64 / style.speed).ceil() as i64;
                        let mut pcm = Vec::with_capacity((end - first).max(0) as usize * 4);
                        for i in first..end {
                            let p = ((i as f64 * style.speed).floor() as i64 - source_start)
                                .clamp(0, (bytes.len() / 4) as i64 - 1)
                                as usize
                                * 4;
                            pcm.extend_from_slice(&bytes[p..p + 4]);
                        }
                        let time = first * 10_000_000 / 48_000;
                        write_sample(&writer, id, &pcm, time, end * 10_000_000 / 48_000 - time)?;
                        pcm_written = end.max(pcm_written);
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    if index == video_index {
                        video_done = true;
                    } else if sound.is_some_and(|(s, _)| s == index) {
                        audio_done = true;
                    }
                    if !video_done || !audio_done {
                        reader.SetStreamSelection(index, false)?;
                    }
                }
            }
            writer.Finalize()
        })()
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{audio::Mode, trim, video::Encoder};
    use std::time::Duration;

    #[test]
    fn mp4_speed_and_rounded_background_preserve_the_audio_track() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("source.mp4");
        let dst = tmp.path().join("styled.mp4");
        let f = Frame {
            x: 0,
            y: 0,
            width: 160,
            height: 120,
            bgra: [10, 40, 230, 255].repeat(160 * 120),
        };
        let mut writer = Encoder::new(&src, 160, 120, false, Mode::SilentAudioTrack, 10).unwrap();
        for i in 0..10 {
            writer
                .push(
                    &f,
                    Duration::from_millis(i * 100),
                    Duration::from_millis(100),
                )
                .unwrap();
        }
        writer.finish().unwrap();
        transcode(
            &src,
            &dst,
            Style {
                speed: 2.0,
                backdrop: Backdrop::Slate,
            },
            10,
        )
        .unwrap();
        let info = trim::info(&dst, false).unwrap();
        assert!(
            (info.seconds - 0.5).abs() < 0.13,
            "{} seconds",
            info.seconds
        );
        assert_eq!((info.width, info.height), (160, 120));
        let frame = trim::thumbnail(&dst, false, 0.23, info).unwrap();
        assert!(frame.bgra[2] < 110);
        assert!(frame.bgra[(60 * 160 + 80) * 4 + 2] > 170);
        let tracks = crate::capture::imaging_worker(|| {
            let f = windows::Storage::StorageFile::GetFileFromPathAsync(
                &windows::core::HSTRING::from(dst.as_path()),
            )?
            .get()?;
            windows::Media::Editing::MediaClip::CreateFromFileAsync(&f)?
                .get()?
                .EmbeddedAudioTracks()?
                .Size()
        })
        .unwrap();
        assert_eq!(tracks, 1);
    }

    #[test]
    fn rounded_corners_keep_the_content_center_and_canvas_size() {
        let mut rgba = [230, 40, 10, 255].repeat(80 * 60);
        backdrop(&mut rgba, 80, 60, Backdrop::Light, false);
        assert_eq!(rgba.len(), 80 * 60 * 4);
        assert_eq!(&rgba[..4], &[237, 239, 243, 255]);
        assert_eq!(
            &rgba[(3 * 80 + 3) * 4..(3 * 80 + 3) * 4 + 4],
            &[237, 239, 243, 255]
        );
        assert_eq!(
            &rgba[(30 * 80 + 40) * 4..(30 * 80 + 40) * 4 + 4],
            &[230, 40, 10, 255]
        );
    }
}
