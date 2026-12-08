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
    Aurora,
    Sunset,
    Ocean,
}
impl Backdrop {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Slate,
            Self::Slate => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::Aurora,
            Self::Aurora => Self::Sunset,
            Self::Sunset => Self::Ocean,
            Self::Ocean => Self::None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无背景",
            Self::Slate => "蓝灰圆角",
            Self::Light => "浅色圆角",
            Self::Dark => "深色圆角",
            Self::Aurora => "极光渐变",
            Self::Sunset => "暮光暖橙",
            Self::Ocean => "深海微光",
        }
    }
    fn gradient(self) -> ([u8; 4], [u8; 4]) {
        match self {
            Self::Slate => ([62, 81, 113, 255], [62, 81, 113, 255]),
            Self::Light => ([237, 239, 243, 255], [237, 239, 243, 255]),
            Self::Aurora => ([56, 189, 248, 255], [139, 92, 246, 255]),
            Self::Sunset => ([251, 146, 60, 255], [236, 72, 153, 255]),
            Self::Ocean => ([15, 23, 42, 255], [14, 116, 144, 255]),
            _ => ([24, 26, 32, 255], [24, 26, 32, 255]),
        }
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AspectRatio {
    #[default]
    Original,
    Wide16x9,
    Square1x1,
    Vertical9x16,
}

impl AspectRatio {
    pub fn next(self) -> Self {
        match self {
            Self::Original => Self::Wide16x9,
            Self::Wide16x9 => Self::Square1x1,
            Self::Square1x1 => Self::Vertical9x16,
            Self::Vertical9x16 => Self::Original,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "原比例",
            Self::Wide16x9 => "16:9",
            Self::Square1x1 => "1:1",
            Self::Vertical9x16 => "9:16",
        }
    }
    fn ratio(self) -> Option<f64> {
        match self {
            Self::Original => None,
            Self::Wide16x9 => Some(16.0 / 9.0),
            Self::Square1x1 => Some(1.0),
            Self::Vertical9x16 => Some(9.0 / 16.0),
        }
    }
}

// Frame size stays unchanged. Scale the entire recording inside the backing canvas
// before clipping its corners so that no edge of a user's desktop is cropped.
pub fn backdrop(pixels: &mut Vec<u8>, width: u32, height: u32, theme: Backdrop, bgra: bool) {
    backdrop_framed(pixels, width, height, theme, AspectRatio::Original, bgra);
}

pub fn backdrop_framed(
    pixels: &mut Vec<u8>,
    width: u32,
    height: u32,
    theme: Backdrop,
    aspect: AspectRatio,
    bgra: bool,
) {
    let effective_theme = if theme == Backdrop::None && aspect != AspectRatio::Original {
        Backdrop::Dark
    } else {
        theme
    };
    if effective_theme == Backdrop::None || width < 8 || height < 8 {
        return;
    }
    let pad = (width.min(height) / 20).clamp(2, 64);
    let max_w = width - 2 * pad;
    let max_h = height - 2 * pad;
    let (w, h) = if let Some(target_r) = aspect.ratio() {
        let cur_r = f64::from(max_w) / f64::from(max_h);
        if cur_r > target_r {
            let nw = (f64::from(max_h) * target_r).round().max(4.0) as u32;
            (nw.min(max_w), max_h)
        } else {
            let nh = (f64::from(max_w) / target_r).round().max(4.0) as u32;
            (max_w, nh.min(max_h))
        }
    } else {
        (max_w, max_h)
    };
    let off_x = (width - w) / 2;
    let off_y = (height - h) / 2;
    let radius = (w.min(h) / 15).clamp(1, 24);
    let (mut c0, mut c1) = effective_theme.gradient();
    if bgra {
        c0.swap(0, 2);
        c1.swap(0, 2);
    }
    let mut out = vec![0u8; width as usize * height as usize * 4];
    if c0 == c1 {
        for chunk in out.chunks_exact_mut(4) {
            chunk.copy_from_slice(&c0);
        }
    } else {
        let denom = (width + height).max(2) as f32;
        for y in 0..height {
            for x in 0..width {
                let t = (x + y) as f32 / denom;
                let dst = (y as usize * width as usize + x as usize) * 4;
                for ch in 0..3 {
                    out[dst + ch] = (f32::from(c0[ch]) * (1.0 - t) + f32::from(c1[ch]) * t)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                out[dst + 3] = 255;
            }
        }
    }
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
            let to = ((y + off_y) as usize * width as usize + (x + off_x) as usize) * 4;
            out[to..to + 4].copy_from_slice(&pixels[from..from + 4]);
        }
    }
    *pixels = out;
}

#[derive(Clone, Debug)]
pub struct Style {
    pub shots: Vec<super::zoom::Shot>,
    pub easing: super::zoom::Easing,
    pub audio: AudioEdits,
    pub speed: f64,
    pub backdrop: Backdrop,
    pub aspect: AspectRatio,
    pub motion_blur: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            speed: 1.0,
            shots: Vec::new(),
            easing: Default::default(),
            audio: Default::default(),
            backdrop: Backdrop::None,
            aspect: AspectRatio::Original,
            motion_blur: false,
        }
    }
}
impl Style {
    pub fn edited(&self) -> bool {
        !self.shots.is_empty()
            || self.audio != AudioEdits::default()
            || self.backdrop != Backdrop::None
            || self.aspect != AspectRatio::Original
            || (self.speed - 1.0).abs() > 0.00001
    }
    pub fn gif_delay(&self, start: u64, end: u64, origin: u64) -> u64 {
        let tick = |value: u64| ((value.saturating_sub(origin) as f64) / self.speed).round() as u64;
        tick(end).saturating_sub(tick(start))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioEdits {
    pub volume: u16,
    pub mono: bool,
    pub mute: bool,
}
impl Default for AudioEdits {
    fn default() -> Self {
        Self {
            volume: 100,
            mono: false,
            mute: false,
        }
    }
}
impl AudioEdits {
    fn apply(self, pcm: &mut [u8]) {
        if self == Self::default() {
            return;
        }
        let gain = if self.mute {
            0.0
        } else {
            f64::from(self.volume.min(200)) / 100.
        };
        let sample = |s: f64| {
            ((s * gain)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16)
                .to_le_bytes()
        };
        for stereo in pcm.chunks_exact_mut(4) {
            let l = f64::from(i16::from_le_bytes([stereo[0], stereo[1]]));
            let r = f64::from(i16::from_le_bytes([stereo[2], stereo[3]]));
            let (l, r) = if self.mono {
                let m = (l + r) * 0.5;
                (m, m)
            } else {
                (l, r)
            };
            stereo[..2].copy_from_slice(&sample(l));
            stereo[2..].copy_from_slice(&sample(r));
        }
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

pub fn transcode(
    src: &Path,
    dst: &Path,
    style: &Style,
    fps: u32,
    timeline_origin: f64,
    marks: &[super::trim::Mark],
) -> Result<(), String> {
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
                } else if major == MFMediaType_Audio && sound.is_none() && !style.audio.mute {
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
                        let duration = sample
                            .GetSampleDuration()
                            .unwrap_or(10_000_000 / i64::from(fps));
                        let length = w as usize * h as usize * 3 / 2;
                        let encoded = if marks.is_empty()
                            && style.backdrop == Backdrop::None
                            && style.aspect == AspectRatio::Original
                            && style.shots.is_empty()
                            && bytes.len() == length
                        {
                            bytes
                        } else {
                            let mut rgba =
                                rgba_frame(&bytes, w as usize, h as usize, w as u16, h as u16)
                                    .map_err(|s| Error::new(E_FAIL, s))?;
                            let at = timeline_origin + stamp as f64 / 10_000_000.;
                            let end = at + duration as f64 / 10_000_000.;
                            for mark in marks {
                                let active = if mark.kind == super::trim::Kind::Redact {
                                    mark.start < end && at < mark.end
                                } else {
                                    mark.start <= at && at < mark.end
                                };
                                if active {
                                    mark.paint(mark.rect, &mut rgba, w, h, false);
                                }
                            }
                            super::zoom::render_with_blur(
                                &mut rgba,
                                w,
                                h,
                                &style.shots,
                                timeline_origin + stamp as f64 / 10_000_000.,
                                style.easing,
                                style.motion_blur,
                            );
                            backdrop_framed(&mut rgba, w, h, style.backdrop, style.aspect, false);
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
                        style.audio.apply(&mut pcm);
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
            &Style {
                speed: 2.0,
                backdrop: Backdrop::Slate,
                ..Default::default()
            },
            10,
            0.,
            &[],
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

#[cfg(test)]
mod zoom_audio_tests {
    use super::*;
    use crate::recording::{gif_export, trim, zoom};

    // A stereo 500 Hz tone with a 3:1 left/right amplitude ratio, plus a red
    // desktop whose far-right quarter is blue. Both signals can be measured
    // again after the actual AAC and H.264 codecs have run.
    unsafe fn source(path: &Path) -> windows::core::Result<()> {
        let u: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let writer = MFCreateSinkWriterFromURL(PCWSTR(u.as_ptr()), None, None)?;
        let video = video::video_type(&MFVideoFormat_H264, 160, 120, 10)?;
        video.SetUINT32(&MF_MT_AVG_BITRATE, 500_000)?;
        let vs = writer.AddStream(&video)?;
        let nv12 = video::video_type(&MFVideoFormat_NV12, 160, 120, 10)?;
        nv12.SetUINT32(&MF_MT_DEFAULT_STRIDE, 160)?;
        writer.SetInputMediaType(vs, &nv12, None)?;
        let audio = audio::audio_type(true)?;
        let aid = writer.AddStream(&audio)?;
        writer.SetInputMediaType(aid, &audio::audio_type(false)?, None)?;
        writer.BeginWriting()?;
        let mut screen = Frame {
            x: 0,
            y: 0,
            width: 160,
            height: 120,
            bgra: [10, 20, 225, 255].repeat(160 * 120),
        };
        for y in 0..120 {
            for x in 106..160 {
                screen.bgra[(y * 160 + x) * 4..(y * 160 + x) * 4 + 4]
                    .copy_from_slice(&[225, 20, 10, 255]);
            }
        }
        let mut video_bytes = vec![0; 160 * 120 * 3 / 2];
        video::bgra_to_nv12(&screen, &mut video_bytes);
        for i in 0..12 {
            write_sample(&writer, vs, &video_bytes, i * 1_000_000, 1_000_000)?;
            let mut pcm = Vec::with_capacity(4800 * 4);
            for j in 0..4800 {
                let phase = (i * 4800 + j) as f64 * std::f64::consts::TAU * 500. / 48000.;
                pcm.extend_from_slice(&((phase.sin() * 12000.) as i16).to_le_bytes());
                pcm.extend_from_slice(&((phase.sin() * 4000.) as i16).to_le_bytes());
            }
            write_sample(&writer, aid, &pcm, i * 1_000_000, 1_000_000)?;
        }
        writer.Finalize()
    }

    unsafe fn channel_levels(path: &Path) -> windows::core::Result<(f64, f64)> {
        let url: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let reader = MFCreateSourceReaderFromURL(PCWSTR(url.as_ptr()), None)?;
        let id = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(id, true)?;
        reader.SetCurrentMediaType(id, None, &audio::audio_type(false)?)?;
        let (mut left, mut right, mut count) = (0., 0., 0usize);
        loop {
            let (mut flags, mut sample, mut stamp) = (0, None, 0);
            reader.ReadSample(
                id,
                0,
                None,
                Some(&mut flags),
                Some(&mut stamp),
                Some(&mut sample),
            )?;
            if let Some(s) = sample.filter(|_| (2_000_000..8_000_000).contains(&stamp)) {
                for p in sample_bytes(&s)?.chunks_exact(4) {
                    left += f64::from(i16::from_le_bytes([p[0], p[1]])).powi(2);
                    right += f64::from(i16::from_le_bytes([p[2], p[3]])).powi(2);
                    count += 1;
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        assert!(count > 10000);
        Ok(((left / count as f64).sqrt(), (right / count as f64).sqrt()))
    }

    #[test]
    fn exported_mp4_and_gif_zoom_into_the_chosen_focus_and_aac_reflects_the_mono_gain() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("input.mp4");
        let mp4 = dir.path().join("out.mp4");
        let gif = dir.path().join("out.gif");
        let _mf = video::Foundation::start().unwrap();
        unsafe {
            source(&original).unwrap();
        }
        let split = unsafe { channel_levels(&original) }.unwrap();
        assert!(split.0 / split.1 > 2.5);
        let shot = zoom::manual(0.6, 1.2, &[], 2.0, 0.80, 0.5).unwrap();
        let edit = trim::Edit {
            start: 0.,
            end: 1.2,
            marks: vec![],
            style: Style {
                shots: vec![shot],
                audio: AudioEdits {
                    volume: 50,
                    mono: true,
                    mute: false,
                },
                ..Default::default()
            },
        };
        std::fs::File::create(&mp4).unwrap();
        trim::export(
            &original,
            &mp4,
            false,
            trim::info(&original, false).unwrap(),
            &edit,
        )
        .unwrap();
        gif_export::convert(&original, &gif, 10, 160, &edit).unwrap();
        for (path, is_gif) in [(&mp4, false), (&gif, true)] {
            let info = trim::info(path, is_gif).unwrap();
            let center = |sec| {
                let frame = trim::thumbnail(path, is_gif, sec, info).unwrap();
                let p = (60 * 160 + 80) * 4;
                [frame.bgra[p], frame.bgra[p + 2]]
            };
            let before = center(0.0);
            assert!(before[1] > 160 && before[0] < 90, "{before:?}");
            let zoomed = center(0.6);
            assert!(zoomed[0] > 160 && zoomed[1] < 90, "{zoomed:?}");
        }
        let out = unsafe { channel_levels(&mp4) }.unwrap();
        let expected = (split.0 + split.1) * 0.25;
        assert!(
            (out.0 - expected).abs() < expected * 0.18,
            "{out:?} expected {expected}"
        );
        assert!((out.1 - out.0).abs() < out.0 * 0.03, "{out:?}");
    }

    #[test]
    fn mono_gain_clips_safely_and_mute_is_silent() {
        let mut pcm = [30000i16, 10000, -30000, -10000]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>();
        AudioEdits {
            volume: 200,
            mono: true,
            mute: false,
        }
        .apply(&mut pcm);
        let samples: Vec<_> = pcm
            .chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect();
        assert_eq!(samples, [i16::MAX, i16::MAX, i16::MIN, i16::MIN]);
        AudioEdits {
            volume: 100,
            mono: false,
            mute: true,
        }
        .apply(&mut pcm);
        assert!(pcm.iter().all(|&v| v == 0));
    }
}
