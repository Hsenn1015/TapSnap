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

// NV12 stores all padded Y rows before the UV plane. A 160x120 H.264 picture
// can decode to a 160x128 surface, also with its own (driver-dependent) pitch.
fn unpack_nv12(
    data: &[u8],
    pitch: usize,
    coded_height: usize,
    width: usize,
    height: usize,
) -> Result<Vec<u8>, String> {
    let minimum = width.next_multiple_of(2);
    if width == 0 || height == 0 || height > coded_height || pitch < minimum {
        return Err(format!(
            "NV12 尺寸无效：可见 {width}×{height}，编码高 {coded_height}，行跨度 {pitch}。"
        ));
    }
    let packed_rows = coded_height
        .checked_add(coded_height.div_ceil(2))
        .ok_or("NV12 尺寸过大。")?;
    let mut plane_rows = coded_height;
    // Some decoders expose the display height even though the allocated luma
    // plane has extra macroblock rows. The locked 2D extent describes both planes.
    if data.len() % pitch == 0 {
        let rows = data.len() / pitch;
        if rows > packed_rows && rows % 3 == 0 {
            plane_rows = rows / 3 * 2;
        }
    }
    let uv = pitch.checked_mul(plane_rows).ok_or("NV12 尺寸过大。")?;
    let needed = uv
        .checked_add(
            pitch
                .checked_mul(height.div_ceil(2) - 1)
                .ok_or("NV12 尺寸过大。")?,
        )
        .and_then(|n| n.checked_add(minimum))
        .ok_or("NV12 尺寸过大。")?;
    if needed > data.len() {
        return Err(format!("NV12 表面不完整：{width}×{height}，编码高 {coded_height}，行跨度 {pitch}，实际 {} 字节。",data.len()));
    }
    let mut output = Vec::with_capacity(minimum * (height + height.div_ceil(2)));
    for row in 0..height {
        output.extend_from_slice(&data[row * pitch..row * pitch + minimum]);
    }
    for row in 0..height.div_ceil(2) {
        let begin = uv + row * pitch;
        output.extend_from_slice(&data[begin..begin + minimum]);
    }
    Ok(output)
}

pub(super) unsafe fn sample_nv12(
    reader: &IMFSourceReader,
    stream: u32,
    sample: &IMFSample,
    width: u32,
    height: u32,
) -> windows::core::Result<Vec<u8>> {
    let media = reader.GetCurrentMediaType(stream)?;
    let size = media.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (coded_width, coded_height) = ((size >> 32) as u32 as usize, (size as u32) as usize);
    let (w, h) = (width as usize, height as usize);
    let unpack = |data: &[u8], pitch: usize| {
        unpack_nv12(data, pitch, coded_height, w, h).map_err(|e| Error::new(E_INVALIDARG, e))
    };
    let buffer = sample.ConvertToContiguousBuffer()?;
    if let Ok(surface) = buffer.cast::<IMF2DBuffer2>() {
        let (mut scan, mut base, mut pitch, mut length) =
            (std::ptr::null_mut(), std::ptr::null_mut(), 0, 0);
        if surface
            .Lock2DSize(
                MF2DBuffer_LockFlags_Read,
                &mut scan,
                &mut pitch,
                &mut base,
                &mut length,
            )
            .is_ok()
        {
            let offset = (scan as usize).checked_sub(base as usize);
            let result =
                if !base.is_null() && pitch > 0 && offset.is_some_and(|n| n < length as usize) {
                    let bytes = std::slice::from_raw_parts(base, length as usize);
                    unpack(&bytes[offset.unwrap()..], pitch as usize)
                } else {
                    Err(Error::new(E_INVALIDARG, "解码器的视频表面无效。"))
                };
            surface.Unlock2D()?;
            return result;
        }
    }
    let bytes = sample_bytes(sample)?;
    let reported = media
        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
        .ok()
        .and_then(|n| usize::try_from(n as i32).ok());
    let stride = if buffer.cast::<IMF2DBuffer>().is_ok() {
        coded_width
    } else {
        reported.unwrap_or(coded_width)
    };
    unpack(&bytes, stride)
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
            let mut pixels = rgb.to_vec();
            for mark in &marks {
                let [from, to] = mark.gif_span();
                if from <= span[0] && span[0] < to {
                    mark.paint(mark.rect, &mut pixels, u32::from(w), u32::from(h), false);
                }
            }
            super::zoom::render(
                &mut pixels,
                u32::from(w),
                u32::from(h),
                &edit.style.shots,
                span[0] as f64 / 100.0,
                edit.style.easing,
            );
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
                let bytes = unsafe { sample_nv12(&reader, stream, &sample, width, height) }
                    .map_err(|e| e.to_string())?;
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
    fn padded_decoder_height_and_pitch_do_not_move_the_chroma_plane() {
        let (w, h, pitch, coded_height) = (160, 120, 192, 128);
        let mut input = vec![7; pitch * coded_height * 3 / 2];
        for row in 0..h {
            input[row * pitch..row * pitch + w].fill(82);
        }
        for row in 0..h / 2 {
            for pair in input[pitch * (coded_height + row)..pitch * (coded_height + row) + w]
                .chunks_exact_mut(2)
            {
                pair.copy_from_slice(&[90, 240]);
            }
        }
        for reported_height in [h, coded_height] {
            let bytes = unpack_nv12(&input, pitch, reported_height, w, h).unwrap();
            assert_eq!(bytes.len(), w * h * 3 / 2);
            let pixels = rgba_frame(&bytes, w, h, 160, 120).unwrap();
            assert!(pixels
                .chunks_exact(4)
                .all(|p| p[0] > 250 && p[1] < 4 && p[2] < 4));
        }
        assert!(unpack_nv12(&input[..pitch * 64], pitch, h, w, h).is_err());
    }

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
