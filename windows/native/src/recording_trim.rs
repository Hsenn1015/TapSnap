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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Redact,
    Outline,
    Underline,
    Highlight,
    Arrow,
    Ellipse,
    Line,
    Text,
    Pen,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Redact => "实心打码",
            Self::Outline => "红色矩形",
            Self::Underline => "下划线",
            Self::Highlight => "黄色高亮",
            Self::Arrow => "箭头",
            Self::Ellipse => "椭圆",
            Self::Line => "直线",
            Self::Text => "文字",
            Self::Pen => "自由画笔",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Redact => Self::Outline,
            Self::Outline => Self::Underline,
            Self::Underline => Self::Highlight,
            Self::Highlight => Self::Arrow,
            Self::Arrow => Self::Ellipse,
            Self::Ellipse => Self::Line,
            Self::Line => Self::Text,
            Self::Text => Self::Pen,
            Self::Pen => Self::Redact,
        }
    }
    pub fn ink_tool(self) -> Option<&'static str> {
        match self {
            Self::Arrow => Some("Arrow"),
            Self::Ellipse => Some("Ellipse"),
            Self::Line => Some("Line"),
            Self::Text => Some("Text"),
            Self::Pen => Some("Pen"),
            _ => None,
        }
    }
    pub fn rgba(self) -> [u8; 4] {
        match self {
            Self::Redact => [0, 0, 0, 255],
            Self::Highlight => [255, 214, 0, 98],
            _ => [245, 65, 60, 255],
        }
    }
    pub fn paint(self, rect: Rect, pixels: &mut [u8], width: u32, height: u32, bgra: bool) {
        let mut color = self.rgba();
        if bgra {
            color.swap(0, 2);
        }
        for r in self.strips(rect) {
            for y in r.top.max(0)..r.bottom.min(height as i32) {
                for x in r.left.max(0)..r.right.min(width as i32) {
                    let i = (y as usize * width as usize + x as usize) * 4;
                    for c in 0..3 {
                        pixels[i + c] = ((u32::from(color[c]) * u32::from(color[3])
                            + u32::from(pixels[i + c]) * u32::from(255 - color[3])
                            + 127)
                            / 255) as u8;
                    }
                    pixels[i + 3] = 255;
                }
            }
        }
    }
    // Every editor and exporter draws the same strips with source-image coordinates.
    pub fn strips(self, r: Rect) -> Vec<Rect> {
        if matches!(self, Self::Redact | Self::Highlight) {
            return vec![r];
        }
        let stroke = ((r.right - r.left).min(r.bottom - r.top) / 14).clamp(2, 6);
        let bottom = Rect {
            top: (r.bottom - stroke).max(r.top),
            ..r
        };
        if self == Self::Underline {
            return vec![bottom];
        }
        let top = Rect {
            bottom: (r.top + stroke).min(r.bottom),
            ..r
        };
        if top.bottom >= bottom.top {
            return vec![r];
        }
        vec![
            top,
            bottom,
            Rect {
                top: top.bottom,
                bottom: bottom.top,
                right: (r.left + stroke).min(r.right),
                ..r
            },
            Rect {
                top: top.bottom,
                bottom: bottom.top,
                left: (r.right - stroke).max(r.left),
                ..r
            },
        ]
    }
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub ink: Option<std::sync::Arc<Frame>>,
    pub rect: Rect,
    pub kind: Kind,
    pub start: f64,
    pub end: f64,
}

impl Mark {
    pub fn paint(&self, rect: Rect, pixels: &mut [u8], w: u32, h: u32, bgra: bool) {
        let Some(ink) = &self.ink else {
            self.kind.paint(rect, pixels, w, h, bgra);
            return;
        };
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 {
            return;
        }
        for y in rect.top.max(0)..rect.bottom.min(h as i32) {
            let sy = i64::from(y - rect.top) * i64::from(ink.height) / i64::from(height);
            for x in rect.left.max(0)..rect.right.min(w as i32) {
                let sx = i64::from(x - rect.left) * i64::from(ink.width) / i64::from(width);
                let i = (sy as usize * ink.width as usize + sx as usize) * 4;
                let alpha = u32::from(ink.bgra[i + 3]);
                if alpha == 0 {
                    continue;
                }
                let o = (y as usize * w as usize + x as usize) * 4;
                for c in 0..3 {
                    let src = u32::from(ink.bgra[i + if bgra { c } else { 2 - c }]);
                    pixels[o + c] = ((src * alpha + u32::from(pixels[o + c]) * (255 - alpha) + 127)
                        / 255) as u8;
                }
                pixels[o + 3] = 255;
            }
        }
    }
    // GIF uses hundredths. Expand a privacy mask outwards to cover partial ticks.
    pub(super) fn gif_span(&self) -> [u64; 2] {
        if self.kind == Kind::Redact {
            [
                (self.start * 100.0 + 1e-8).floor() as u64,
                (self.end * 100.0 - 1e-8).ceil() as u64,
            ]
        } else {
            [
                (self.start * 100.0).round() as u64,
                (self.end * 100.0).round() as u64,
            ]
        }
    }
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub style: super::studio::Style,
    pub start: f64,
    pub end: f64,
    pub marks: Vec<Mark>,
}
impl Edit {
    pub fn gif_delay(&self, start: u64, end: u64, origin: u64) -> u64 {
        let delay = self.style.gif_delay(start, end, origin);
        if delay == 0
            && self.marks.iter().any(|m| {
                let [a, b] = m.gif_span();
                m.kind == Kind::Redact && a <= start && start < b
            })
        {
            1
        } else {
            delay
        }
    }

    pub fn validate(&self, duration: f64) -> Result<(), String> {
        let valid = |start: f64, end: f64| {
            start.is_finite()
                && end.is_finite()
                && start >= 0.0
                && end > start
                && end <= duration + 0.001
        };
        if !(0.25..=4.0).contains(&self.style.speed) {
            return Err("成片倍速应在 0.25 到 4 之间。".into());
        }
        if !valid(self.start, self.end) {
            return Err("请填写范围内的裁剪起止时间，结束时间应大于开始时间。".into());
        }
        if self.marks.iter().any(|mark| {
            mark.kind.ink_tool().is_some() != mark.ink.is_some()
                || mark.rect.left >= mark.rect.right
                || mark.rect.top >= mark.rect.bottom
        }) {
            return Err("标注图形不完整。".into());
        }
        if self.marks.iter().any(|mark| !valid(mark.start, mark.end)) {
            return Err("请填写范围内的标注起止时间。".into());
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

pub fn export(src: &Path, dest: &Path, gif: bool, info: Info, edit: &Edit) -> Result<(), String> {
    edit.validate(info.seconds)?;
    if !gif && edit.style.edited() {
        let raw = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile_in(dest.parent().unwrap_or(Path::new(".")))
            .map_err(|e| e.to_string())?
            .into_temp_path();
        let mut unstyled = edit.clone();
        unstyled.style = Default::default();
        export(src, &raw, false, info, &unstyled)?;
        return super::studio::transcode(&raw, dest, &edit.style, info.fps, edit.start);
    }
    if !edit.style.edited()
        && edit.marks.is_empty()
        && edit.start == 0.0
        && (edit.end - info.seconds).abs() < 0.001
    {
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
        let mut ink_files = Vec::new();
        for mark in &edit.marks {
            let first = mark.start.max(edit.start);
            let last = mark.end.min(edit.end);
            if last <= first {
                continue;
            }
            let [r, g, b, a] = mark.kind.rgba();
            let strips = if mark.ink.is_some() {
                vec![mark.rect]
            } else {
                mark.kind.strips(mark.rect)
            };
            for strip in strips {
                let solid = if let Some(ink) = &mark.ink {
                    let file = tempfile::Builder::new()
                        .suffix(".png")
                        .tempfile()
                        .map_err(|e| Error::new(E_FAIL, e.to_string()))?
                        .into_temp_path();
                    std::fs::write(
                        &file,
                        crate::capture::encode_png(ink).map_err(|e| Error::new(E_FAIL, e))?,
                    )
                    .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
                    let clip = MediaClip::CreateFromImageFileAsync(
                        &system_file(&file)?,
                        ticks(last - first),
                    )?
                    .get()?;
                    ink_files.push(file);
                    clip
                } else {
                    MediaClip::CreateFromColor(
                        windows::UI::Color {
                            A: 255,
                            R: r,
                            G: g,
                            B: b,
                        },
                        ticks(last - first),
                    )?
                };
                let overlay = MediaOverlay::CreateWithPositionAndOpacity(
                    &solid,
                    windows::Foundation::Rect {
                        X: strip.left as f32,
                        Y: strip.top as f32,
                        Width: (strip.right - strip.left) as f32,
                        Height: (strip.bottom - strip.top) as f32,
                    },
                    f64::from(a) / 255.0,
                )?;
                overlay.SetDelay(ticks(first - edit.start))?;
                // Separate layers permit several marks to cover the same playback time.
                let layer = MediaOverlayLayer::new()?;
                layer.Overlays()?.Append(&overlay)?;
                composition.OverlayLayers()?.Append(&layer)?;
            }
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

fn export_gif(src: &Path, dest: &Path, edit: &Edit) -> Result<(), String> {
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
        // Split display time when any mark changes halfway through a GIF frame.
        let mut boundaries = vec![left, right];
        boundaries.extend(
            edit.marks
                .iter()
                .flat_map(|m| m.gif_span())
                .filter(|&tick| left < tick && tick < right),
        );
        for shot in &edit.style.shots {
            let a = left.max((shot.start * 100.).round() as u64);
            let b = right.min((shot.end * 100.).round() as u64);
            if a < b {
                boundaries.extend((a..b).step_by(5));
                boundaries.push(b);
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for span in boundaries.windows(2) {
            pixels.copy_from_slice(&frame.buffer);
            for mark in &edit.marks {
                let [from, to] = mark.gif_span();
                if span[0] < from || span[0] >= to {
                    continue;
                }
                mark.paint(
                    mark.rect,
                    &mut pixels,
                    u32::from(frame.width),
                    u32::from(frame.height),
                    false,
                );
            }
            super::zoom::render(
                &mut pixels,
                u32::from(frame.width),
                u32::from(frame.height),
                &edit.style.shots,
                span[0] as f64 / 100.0,
                edit.style.easing,
            );
            super::studio::backdrop(
                &mut pixels,
                u32::from(frame.width),
                u32::from(frame.height),
                edit.style.backdrop,
                false,
            );
            let mut result =
                gif::Frame::from_rgba_speed(frame.width, frame.height, &mut pixels, 15);
            let mut duration = edit.gif_delay(span[0], span[1], clip_start);
            while duration > 0 {
                result.delay = duration.min(u64::from(u16::MAX)) as u16;
                output.write_frame(&result).map_err(|e| e.to_string())?;
                duration -= u64::from(result.delay);
            }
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
        let region = Rect {
            left: 10,
            top: 10,
            right: 20,
            bottom: 20,
        };
        let edit = Edit {
            style: Default::default(),
            start: 0.05,
            end: 0.25,
            marks: vec![
                Mark {
                    ink: None,
                    rect: region,
                    kind: Kind::Redact,
                    start: 0.08,
                    end: 0.17,
                },
                Mark {
                    ink: None,
                    rect: Rect {
                        left: 34,
                        top: 34,
                        right: 54,
                        bottom: 54,
                    },
                    kind: Kind::Outline,
                    start: 0.10,
                    end: 0.25,
                },
            ],
        };
        export(&src, &dst, true, info(&src, true).unwrap(), &edit).unwrap();
        let output = info(&dst, true).unwrap();
        assert!((output.seconds - 0.2).abs() < 0.001);
        for (at, red) in [(0.0, 240), (0.04, 0), (0.15, 240)] {
            let frame = thumbnail(&dst, true, at, output).unwrap();
            assert_eq!(frame.bgra[(15 * 64 + 15) * 4 + 2], red);
            assert_eq!(frame.bgra[2], 240);
            let edge = (34 * 64 + 40) * 4;
            assert_eq!(frame.bgra[edge + 1], if at >= 0.05 { 65 } else { 0 });
            assert_eq!(frame.bgra[(40 * 64 + 40) * 4 + 1], 0);
        }
    }

    #[test]
    fn mp4_preserves_both_transparent_ink_and_underlying_screen_pixels() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src.mp4");
        let dst = tmp.path().join("outlined.mp4");
        source(&src, false);
        File::create(&dst).unwrap();
        let rect = Rect {
            left: 8,
            top: 8,
            right: 56,
            bottom: 56,
        };
        let mut pixels = [255, 255, 255, 0].repeat(48 * 48);
        for y in 12..36 {
            for x in 12..36 {
                pixels[(y * 48 + x) * 4..(y * 48 + x) * 4 + 4]
                    .copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let ink = std::sync::Arc::new(Frame {
            x: 0,
            y: 0,
            width: 48,
            height: 48,
            bgra: pixels,
        });
        let edit = Edit {
            style: Default::default(),
            start: 0.,
            end: 0.8,
            marks: vec![Mark {
                kind: Kind::Pen,
                rect,
                ink: Some(ink),
                start: 0.,
                end: 0.8,
            }],
        };
        export(&src, &dst, false, info(&src, false).unwrap(), &edit).unwrap();
        let f = thumbnail(&dst, false, 0.3, info(&dst, false).unwrap()).unwrap();
        let (middle, clear) = ((30 * 64 + 30) * 4, (12 * 64 + 12) * 4);
        assert!(
            f.bgra[middle] > 170 && f.bgra[middle + 1] > 170,
            "opaque stroke must be white"
        );
        assert!(
            f.bgra[clear + 2] > 150 && f.bgra[clear + 1] < 80,
            "transparent area must show the red desktop"
        );
    }

    #[test]
    fn mp4_review_reexports_the_selected_time_and_resolution() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("原始.mp4"), tmp.path().join("裁剪.mp4"));
        source(&src, false);
        File::create(&dst).unwrap();
        let edit = Edit {
            style: Default::default(),
            start: 0.1,
            end: 0.7,
            marks: vec![Mark {
                ink: None,
                rect: Rect {
                    left: 8,
                    top: 8,
                    right: 40,
                    bottom: 40,
                },
                kind: Kind::Redact,
                start: 0.1,
                end: 0.7,
            }],
        };
        export(&src, &dst, false, info(&src, false).unwrap(), &edit).unwrap();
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
