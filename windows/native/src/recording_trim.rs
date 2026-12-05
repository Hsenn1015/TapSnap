use crate::pixels::{Frame, Rect};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Error, HSTRING};
use windows::Foundation::TimeSpan;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Media::Editing::{
    MediaClip, MediaComposition, MediaOverlay, MediaOverlayLayer, MediaTrimmingPreference,
    VideoFramePrecision,
};
use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::TranscodeFailureReason;
use windows::Storage::StorageFile;
use windows::Win32::Foundation::E_FAIL;

const TICKS: f64 = 10_000_000.0;

#[derive(Clone, Copy)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub seconds: f64,
    pub fps: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Edit {
    pub start: f64,
    pub end: f64,
    pub mask: Option<Rect>,
    pub mask_start: f64,
    pub mask_end: f64,
}
impl Edit {
    pub fn validate(&self, duration: f64) -> Result<(), String> {
        let valid = |start: f64, end: f64| {
            start.is_finite()
                && end.is_finite()
                && start >= 0.0
                && end > start
                && end <= duration + 0.001
        };
        if !valid(self.start, self.end) {
            return Err("请填写范围内的裁剪起止时间，结束时间应大于开始时间。".into());
        }
        if self.mask.is_some() && !valid(self.mask_start, self.mask_end) {
            return Err("请填写范围内的打码起止时间。".into());
        }
        Ok(())
    }
}

fn ticks(seconds: f64) -> TimeSpan {
    TimeSpan {
        Duration: (seconds * TICKS).round() as i64,
    }
}

fn system_file(path: &Path) -> windows::core::Result<StorageFile> {
    StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()
}

fn mp4_clip(path: &Path) -> windows::core::Result<MediaClip> {
    MediaClip::CreateFromFileAsync(&system_file(path)?)?.get()
}

fn gif_reader(path: &Path) -> Result<gif::Decoder<BufReader<File>>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options
        .read_info(BufReader::new(file))
        .map_err(|e| e.to_string())
}

pub fn info(path: &Path, gif: bool) -> Result<Info, String> {
    if gif {
        let mut reader = gif_reader(path)?;
        let (width, height) = (reader.width() as u32, reader.height() as u32);
        let mut ticks = 0u64;
        while let Some(frame) = reader.read_next_frame().map_err(|e| e.to_string())? {
            ticks += u64::from(frame.delay.max(1));
        }
        return Ok(Info {
            width,
            height,
            seconds: ticks as f64 / 100.0,
            fps: 0,
        });
    }
    crate::capture::imaging_worker(|| {
        let clip = mp4_clip(path)?;
        let video = clip.GetVideoEncodingProperties()?;
        let fps = video
            .FrameRate()
            .and_then(|rate| Ok((rate.Numerator()?, rate.Denominator()?)))
            .ok()
            .and_then(|(n, d)| n.checked_div(d))
            .filter(|n| (1..=120).contains(n))
            .unwrap_or(super::video::DEFAULT_FPS);
        Ok(Info {
            fps,
            width: video.Width()?,
            height: video.Height()?,
            seconds: clip.OriginalDuration()?.Duration as f64 / TICKS,
        })
    })
}

pub struct GifPlayback {
    reader: gif::Decoder<BufReader<File>>,
    until: f64,
}

pub fn frame_times(path: &Path, gif: bool) -> Result<Vec<f64>, String> {
    if gif {
        let mut reader = gif_reader(path)?;
        let mut ticks = 0u64;
        let mut times = Vec::new();
        while let Some(frame) = reader.read_next_frame().map_err(|e| e.to_string())? {
            times.push(ticks as f64 / 100.0);
            ticks += u64::from(frame.delay.max(1));
        }
        return Ok(times);
    }
    use windows::Win32::Media::MediaFoundation::*;
    let _foundation = super::video::Foundation::start().map_err(|e| e.to_string())?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let reader = MFCreateSourceReaderFromURL(windows::core::PCWSTR(wide.as_ptr()), None)
            .map_err(|e| e.to_string())?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut times = Vec::new();
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader
                .ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .map_err(|e| e.to_string())?;
            if sample.is_some() {
                times.push(time as f64 / TICKS);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("无法读取录屏时间轴。".into());
            }
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        Ok(times)
    }
}

impl GifPlayback {
    pub fn new(path: &Path) -> Result<Self, String> {
        Ok(Self {
            reader: gif_reader(path)?,
            until: 0.0,
        })
    }

    pub fn advance_to(&mut self, sec: f64) -> Result<Option<Frame>, String> {
        while self.until <= sec {
            let Some(frame) = self.reader.read_next_frame().map_err(|e| e.to_string())? else {
                break;
            };
            self.until += f64::from(frame.delay.max(1)) / 100.0;
            if self.until > sec {
                let mut pixels = frame.buffer.to_vec();
                for pixel in pixels.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
                return Ok(Some(Frame {
                    x: 0,
                    y: 0,
                    width: frame.width.into(),
                    height: frame.height.into(),
                    bgra: pixels,
                }));
            }
        }
        Ok(None)
    }
}

pub fn thumbnail(path: &Path, gif: bool, sec: f64, info: Info) -> Result<Frame, String> {
    if gif {
        return GifPlayback::new(path)?
            .advance_to(sec.min((info.seconds - 0.001).max(0.0)))?
            .ok_or_else(|| "找不到预览帧。".into());
    }
    crate::capture::imaging_worker(|| {
        let composition = MediaComposition::new()?;
        composition.Clips()?.Append(&mp4_clip(path)?)?;
        let width = info.width.min(720);
        let height =
            (u64::from(info.height) * u64::from(width) / u64::from(info.width)).max(1) as i32;
        let stream = composition
            .GetThumbnailAsync(
                ticks(sec),
                width as i32,
                height,
                VideoFramePrecision::NearestFrame,
            )?
            .get()?;
        let frame = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let pixels = frame
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Ignore,
                &BitmapTransform::new()?,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )?
            .get()?;
        Ok(Frame {
            x: 0,
            y: 0,
            width: frame.PixelWidth()?,
            height: frame.PixelHeight()?,
            bgra: pixels.DetachPixelData()?.to_vec(),
        })
    })
}

pub fn export(src: &Path, dest: &Path, gif: bool, info: Info, edit: Edit) -> Result<(), String> {
    edit.validate(info.seconds)?;
    if edit.mask.is_none() && edit.start == 0.0 && (edit.end - info.seconds).abs() < 0.001 {
        return fs::copy(src, dest).map(drop).map_err(|e| e.to_string());
    }
    if gif {
        return export_gif(src, dest, edit);
    }
    crate::capture::imaging_worker(|| {
        let clip = mp4_clip(src)?;
        clip.SetTrimTimeFromStart(ticks(edit.start))?;
        clip.SetTrimTimeFromEnd(ticks((info.seconds - edit.end).max(0.0)))?;
        let composition = MediaComposition::new()?;
        composition.Clips()?.Append(&clip)?;
        let first = edit.mask_start.max(edit.start);
        let last = edit.mask_end.min(edit.end);
        if let Some(mask) = edit.mask.filter(|_| last > first) {
            let solid = MediaClip::CreateFromColor(
                windows::UI::Color {
                    A: 255,
                    R: 0,
                    G: 0,
                    B: 0,
                },
                ticks(last - first),
            )?;
            let overlay = MediaOverlay::CreateWithPositionAndOpacity(
                &solid,
                windows::Foundation::Rect {
                    X: mask.left as f32,
                    Y: mask.top as f32,
                    Width: (mask.right - mask.left) as f32,
                    Height: (mask.bottom - mask.top) as f32,
                },
                1.0,
            )?;
            overlay.SetDelay(ticks(first - edit.start))?;
            let layer = MediaOverlayLayer::new()?;
            layer.Overlays()?.Append(&overlay)?;
            composition.OverlayLayers()?.Append(&layer)?;
        }
        // The captured MP4 can lack optional bitrate or frame-rate attributes.
        // Use the same concrete H.264 profile as the recorder for the new file.
        let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD720p)?;
        let video = profile.Video()?;
        video.SetWidth(info.width)?;
        video.SetHeight(info.height)?;
        video.SetBitrate(super::video::bitrate(info.width, info.height))?;
        video.FrameRate()?.SetNumerator(info.fps)?;
        video.FrameRate()?.SetDenominator(1)?;
        if clip.EmbeddedAudioTracks()?.Size()? == 0 {
            profile.SetAudio(None)?;
        }
        let result = composition
            .RenderToFileWithProfileAsync(
                &system_file(dest)?,
                MediaTrimmingPreference::Precise,
                &profile,
            )
            .map_err(|e| Error::new(e.code(), format!("准备录屏裁剪失败：{e}")))?
            .get()
            .map_err(|e| Error::new(e.code(), format!("渲染录屏裁剪失败：{e}")))?;
        if result != TranscodeFailureReason::None {
            return Err(Error::new(
                E_FAIL,
                format!("Windows 裁剪编码失败 ({})。", result.0),
            ));
        }
        Ok(())
    })
}

fn export_gif(src: &Path, dest: &Path, edit: Edit) -> Result<(), String> {
    let mut input = gif_reader(src)?;
    let (width, height) = (input.width(), input.height());
    let file = File::create(dest).map_err(|e| e.to_string())?;
    let mut output =
        gif::Encoder::new(BufWriter::new(file), width, height, &[]).map_err(|e| e.to_string())?;
    output
        .set_repeat(gif::Repeat::Infinite)
        .map_err(|e| e.to_string())?;
    let (clip_start, clip_end) = (
        (edit.start * 100.0).round() as u64,
        (edit.end * 100.0).round() as u64,
    );
    if clip_end <= clip_start {
        return Err("GIF 保留时长至少为 0.01 秒。".into());
    }
    let mut next = 0;
    while let Some(frame) = input.read_next_frame().map_err(|e| e.to_string())? {
        let start = next;
        next += u64::from(frame.delay.max(1));
        let (left, right) = (start.max(clip_start), next.min(clip_end));
        if left >= right {
            if start >= clip_end {
                break;
            }
            continue;
        }
        let mut pixels = frame.buffer.to_vec();
        let mask_start = (edit.mask_start * 100.0).round() as u64;
        let mask_end = (edit.mask_end * 100.0).round() as u64;
        // Split display time when a redaction begins or ends halfway through a GIF frame.
        let mut boundaries = vec![left, right];
        if edit.mask.is_some() {
            boundaries.extend(
                [mask_start, mask_end]
                    .into_iter()
                    .filter(|&v| left < v && v < right),
            );
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for span in boundaries.windows(2) {
            pixels.copy_from_slice(&frame.buffer);
            if let Some(rect) = edit
                .mask
                .filter(|_| span[0] >= mask_start && span[0] < mask_end)
            {
                for y in rect.top.max(0)..rect.bottom.min(i32::from(frame.height)) {
                    for x in rect.left.max(0)..rect.right.min(i32::from(frame.width)) {
                        let offset = (y as usize * usize::from(frame.width) + x as usize) * 4;
                        pixels[offset..offset + 4].copy_from_slice(&[0, 0, 0, 255]);
                    }
                }
            }
            let mut result =
                gif::Frame::from_rgba_speed(frame.width, frame.height, &mut pixels, 15);
            result.delay = (span[1] - span[0]) as u16;
            output.write_frame(&result).map_err(|e| e.to_string())?;
        }
    }
    use std::io::Write;
    output
        .into_inner()
        .map_err(|e| e.to_string())?
        .flush()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{audio::Mode, video::Encoder};
    use std::time::Duration;

    fn red_frame() -> Frame {
        Frame {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
            bgra: [0, 0, 240, 255].repeat(64 * 64),
        }
    }

    fn source(path: &Path, gif: bool) {
        let mode = if gif {
            Mode::Silent
        } else {
            Mode::SilentAudioTrack
        };
        let mut encoder = Encoder::new(path, 64, 64, gif, mode, 10).unwrap();
        for i in 0..10 {
            encoder
                .push(
                    &red_frame(),
                    Duration::from_millis(i * 100),
                    Duration::from_millis(100),
                )
                .unwrap();
        }
        encoder.finish().unwrap();
    }

    #[test]
    fn gif_trim_splits_a_frame_at_both_redaction_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src.gif"), tmp.path().join("dst.gif"));
        source(&src, true);
        let region = Some(Rect {
            left: 10,
            top: 10,
            right: 20,
            bottom: 20,
        });
        let edit = Edit {
            start: 0.05,
            end: 0.25,
            mask: region,
            mask_start: 0.08,
            mask_end: 0.17,
        };
        export(&src, &dst, true, info(&src, true).unwrap(), edit).unwrap();
        let output = info(&dst, true).unwrap();
        assert!((output.seconds - 0.2).abs() < 0.001);
        for (at, red) in [(0.0, 240), (0.04, 0), (0.15, 240)] {
            let frame = thumbnail(&dst, true, at, output).unwrap();
            assert_eq!(frame.bgra[(15 * 64 + 15) * 4 + 2], red);
            assert_eq!(frame.bgra[2], 240);
        }
    }

    #[test]
    fn mp4_review_reexports_the_selected_time_and_resolution() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("原始.mp4"), tmp.path().join("裁剪.mp4"));
        source(&src, false);
        File::create(&dst).unwrap();
        let edit = Edit {
            start: 0.1,
            end: 0.7,
            mask: Some(Rect {
                left: 8,
                top: 8,
                right: 40,
                bottom: 40,
            }),
            mask_start: 0.1,
            mask_end: 0.7,
        };
        export(&src, &dst, false, info(&src, false).unwrap(), edit).unwrap();
        let output = info(&dst, false).unwrap();
        assert_eq!(
            crate::capture::imaging_worker(|| mp4_clip(&dst)?.EmbeddedAudioTracks()?.Size())
                .unwrap(),
            1,
            "a trimmed recording must retain its AAC track, including silence"
        );
        assert_eq!((output.width, output.height), (64, 64));
        assert!((output.seconds - 0.6).abs() <= 0.12);
        let frame = thumbnail(&dst, false, 0.3, output).unwrap();
        assert!(
            frame.bgra[(24 * 64 + 24) * 4 + 2] < 50,
            "mask must be burned into the video"
        );
        assert!(
            frame.bgra[(55 * 64 + 55) * 4 + 2] > 150,
            "other pixels must remain visible"
        );
    }
}
