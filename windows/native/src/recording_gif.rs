use super::{
    trim::{Edit, Mark},
    video::Foundation,
};
use crate::pixels::Rect;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Error, Interface, PCWSTR};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Media::MediaFoundation::*;

pub(super) unsafe fn sample_bytes(sample: &IMFSample) -> windows::core::Result<Vec<u8>> {
    let buffer = sample.ConvertToContiguousBuffer()?;
    if let Ok(image) = buffer.cast::<IMF2DBuffer>() {
        let size = image.GetContiguousLength()?;
        let mut bytes = vec![0; size as usize];
        image.ContiguousCopyTo(&mut bytes)?;
        return Ok(bytes);
    }
    let mut data = std::ptr::null_mut();
    let mut length = 0;
    buffer.Lock(&mut data, None, Some(&mut length))?;
    if data.is_null() || length == 0 {
        buffer.Unlock()?;
        return Err(Error::new(E_INVALIDARG, "视频帧没有数据。"));
    }
    let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
    buffer.Unlock()?;
    Ok(bytes)
}

pub(super) fn rgba_frame(
    nv12: &[u8],
    width: usize,
    height: usize,
    out_w: u16,
    out_h: u16,
) -> Result<Vec<u8>, String> {
    let rows = height + height.div_ceil(2);
    let stride = nv12.len() / rows;
    if stride < width.next_multiple_of(2) || nv12.len() % rows != 0 {
        return Err("视频帧的 NV12 行跨度无效。".into());
    }
    let (y, uv) = nv12.split_at(stride * height);
    let mut rgb = Vec::with_capacity(usize::from(out_w) * usize::from(out_h) * 4);
    for dy in 0..usize::from(out_h) {
        let sy = dy * height / usize::from(out_h);
        for dx in 0..usize::from(out_w) {
            let sx = dx * width / usize::from(out_w);
            let c = 298 * (i32::from(y[sy * stride + sx]) - 16);
            let chroma = (sy / 2) * stride + (sx & !1);
            let d = i32::from(uv[chroma]) - 128;
            let e = i32::from(uv[chroma + 1]) - 128;
            let channel = |n: i32| ((n + 128) >> 8).clamp(0, 255) as u8;
            rgb.extend_from_slice(&[
                channel(c + 409 * e),
                channel(c - 100 * d - 208 * e),
                channel(c + 516 * d),
                255,
            ]);
        }
    }
    Ok(rgb)
}

pub fn convert(
    src: &Path,
    dest: &Path,
    fps: u32,
    max_edge: u32,
    edit: &Edit,
) -> Result<(), String> {
    let _foundation = Foundation::start().map_err(|e| e.to_string())?;
    let wide: Vec<_> = src.as_os_str().encode_wide().chain([0]).collect();
    let (reader, width, height) = unsafe {
        (|| -> windows::core::Result<_> {
            let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None)?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(stream, true)?;
            let native = reader.GetNativeMediaType(stream, 0)?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(stream, None, &output)?;
            let (w, h) = ((size >> 32) as u32, size as u32);
            if w == 0 || h == 0 {
                return Err(Error::new(E_INVALIDARG, "录屏帧尺寸无效。"));
            }
            Ok((reader, w, h))
        })()
        .map_err(|e| e.to_string())?
    };
    let longest = width.max(height);
    let edge = if max_edge == 0 {
        longest
    } else {
        longest.min(max_edge)
    };
    let scale = |dim| {
        u16::try_from((u64::from(dim) * u64::from(edge) / u64::from(longest)).max(1))
            .map_err(|_| "GIF 尺寸超限。")
    };
    let (w, h) = (scale(width)?, scale(height)?);
    let marks: Vec<_> = edit
        .marks
        .iter()
        .map(|mark| {
            let lower =
                |p: i32, n: u16, s: u32| (i64::from(p) * i64::from(n) / i64::from(s)) as i32;
            let upper = |p: i32, n: u16, s: u32| {
                ((i64::from(p) * i64::from(n) + i64::from(s) - 1) / i64::from(s)) as i32
            };
            let r = mark.rect;
            Mark {
                rect: Rect {
                    left: lower(r.left, w, width),
                    top: lower(r.top, h, height),
                    right: upper(r.right, w, width),
                    bottom: upper(r.bottom, h, height),
                },
                ..mark.clone()
            }
        })
        .collect();
    let clip_start = (edit.start * 100.0).round() as u64;
    let clip_end = (edit.end * 100.0).round() as u64;
    if clip_end <= clip_start {
        return Err("GIF 保留时长至少为 0.01 秒。".into());
    }
    let file = File::create(dest).map_err(|e| e.to_string())?;
    let mut out = gif::Encoder::new(BufWriter::new(file), w, h, &[]).map_err(|e| e.to_string())?;
    out.set_repeat(gif::Repeat::Infinite)
        .map_err(|e| e.to_string())?;
    let mut pending = None::<(i64, Vec<u8>)>;
    let mut end = 0i64;
    let min_interval = 10_000_000 / i64::from(fps.clamp(1, 100));
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut advance = |start: i64, next: i64, rgb: &[u8]| -> Result<(), String> {
        let left = (((start.max(0) + 50_000) / 100_000) as u64).max(clip_start);
        let right = (((next.max(0) + 50_000) / 100_000) as u64).min(clip_end);
        if left >= right {
            return Ok(());
        }
        let mut boundaries = vec![left, right];
        boundaries.extend(
            marks
                .iter()
                .flat_map(|m| m.gif_span())
                .filter(|&t| left < t && t < right),
        );
        boundaries.sort_unstable();
        boundaries.dedup();
        for span in boundaries.windows(2) {
            let mut pixels = rgb.to_vec();
            for mark in &marks {
                let [from, to] = mark.gif_span();
                if from <= span[0] && span[0] < to {
                    mark.paint(mark.rect, &mut pixels, u32::from(w), u32::from(h), false);
                }
            }
            super::studio::backdrop(
                &mut pixels,
                u32::from(w),
                u32::from(h),
                edit.style.backdrop,
                false,
            );
            let mut image = gif::Frame::from_rgba_speed(w, h, &mut pixels, 15);
            let mut ticks = edit.gif_delay(span[0], span[1], clip_start);
            while ticks > 0 {
                image.delay = ticks.min(u64::from(u16::MAX)) as u16;
                out.write_frame(&image).map_err(|e| e.to_string())?;
                ticks -= u64::from(image.delay);
            }
        }
        Ok(())
    };
    loop {
        let (mut flags, mut stamp, mut sample) = (0, 0, None);
        unsafe {
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut stamp),
                Some(&mut sample),
            )
        }
        .map_err(|e| e.to_string())?;
        if let Some(sample) = sample {
            end = end.max(stamp + unsafe { sample.GetSampleDuration() }.unwrap_or(min_interval));
            if stamp >= (edit.end * 10_000_000.0).ceil() as i64 {
                break;
            }
            if stamp <= (edit.start * 10_000_000.0).round() as i64
                || pending
                    .as_ref()
                    .is_none_or(|(last, _)| stamp - last >= min_interval)
            {
                let bytes = unsafe { sample_bytes(&sample) }.map_err(|e| e.to_string())?;
                let rgb = rgba_frame(&bytes, width as usize, height as usize, w, h)?;
                if let Some((prev, image)) = pending.replace((stamp, rgb)) {
                    advance(prev, stamp, &image)?;
                }
            }
        }
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err("无法解码录屏帧。".into());
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
    }
    let (last, image) = pending.ok_or("录屏没有可导出的图像。")?;
    advance(last, end.max(last + 1), &image)?;
    out.into_inner()
        .map_err(|e| e.to_string())?
        .flush()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::Frame;
    use crate::recording::{audio::Mode, video::Encoder};
    use std::time::Duration;

    #[test]
    fn decodes_mp4_to_resized_gif_with_the_selected_rate_and_color() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("录屏.mp4");
        let dst = tmp.path().join("成片.gif");
        let source = Frame {
            x: 0,
            y: 0,
            width: 64,
            height: 48,
            bgra: [10, 80, 225, 255].repeat(64 * 48),
        };
        let mut writer = Encoder::new(&src, 64, 48, false, Mode::Silent, 10).unwrap();
        for i in 0..6 {
            writer
                .push(
                    &source,
                    Duration::from_millis(i * 100),
                    Duration::from_millis(100),
                )
                .unwrap();
        }
        writer.finish().unwrap();
        let edit = Edit {
            style: Default::default(),
            start: 0.0,
            end: 0.6,
            marks: vec![Mark {
                ink: None,
                rect: Rect {
                    left: 8,
                    top: 8,
                    right: 20,
                    bottom: 20,
                },
                kind: super::super::trim::Kind::Redact,
                start: 0.121,
                end: 0.147,
            }],
        };
        convert(&src, &dst, 5, 32, &edit).unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut reader = options.read_info(File::open(dst).unwrap()).unwrap();
        assert_eq!((reader.width(), reader.height()), (32, 24));
        let mut duration = 0;
        let mut count = 0;
        while let Some(frame) = reader.read_next_frame().unwrap() {
            let protected = &frame.buffer[(6 * 32 + 6) * 4..(6 * 32 + 6) * 4 + 3];
            if duration == 12 {
                assert_eq!(
                    protected,
                    &[0, 0, 0],
                    "privacy mask shorter than one GIF frame was lost"
                );
                assert_eq!(frame.delay, 3);
            } else {
                assert!(protected[0] > 180);
            }
            duration += u32::from(frame.delay);
            count += 1;
            for (&actual, expected) in frame.buffer[..3].iter().zip([225, 80, 10]) {
                assert!(
                    actual.abs_diff(expected) <= 12,
                    "decoded pixel {:?}",
                    &frame.buffer[..3]
                );
            }
        }
        assert_eq!(count, 5);
        assert!(duration.abs_diff(60) <= 1, "GIF duration {duration} cs");
    }
}
