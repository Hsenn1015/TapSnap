use std::collections::VecDeque;
use std::time::Duration;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const RATE: u32 = 48_000;
const CHANNELS: usize = 2;
const TICKS: i64 = 10_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Silent,
    System,
    Microphone,
    Both,
}

struct Packet {
    start: i64,
    samples: Vec<i16>,
}

struct Source {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    pending: VecDeque<Packet>,
    failed: bool,
}
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

impl Source {
    unsafe fn open(devices: &IMMDeviceEnumerator, loopback: bool) -> windows::core::Result<Self> {
        let device =
            devices.GetDefaultAudioEndpoint(if loopback { eRender } else { eCapture }, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            | if loopback {
                AUDCLNT_STREAMFLAGS_LOOPBACK
            } else {
                0
            };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            10_000_000,
            0,
            &format,
            None,
        )?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        Ok(Self {
            client,
            capture,
            pending: VecDeque::new(),
            failed: false,
        })
    }

    unsafe fn poll(&mut self, origin: i64, now: i64) -> windows::core::Result<()> {
        while self.capture.GetNextPacketSize()? > 0 {
            let mut raw = std::ptr::null_mut();
            let (mut count, mut flags, mut qpc) = (0, 0, 0);
            self.capture
                .GetBuffer(&mut raw, &mut count, &mut flags, None, Some(&mut qpc))?;
            let sample_count = count as usize * CHANNELS;
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || raw.is_null();
            let samples = if silent {
                Vec::new()
            } else {
                std::slice::from_raw_parts(raw.cast::<i16>(), sample_count).to_vec()
            };
            self.capture.ReleaseBuffer(count)?;
            if !samples.is_empty() {
                let start = if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                    now - i64::from(count)
                } else {
                    ((qpc as i64 - origin) as i128 * i128::from(RATE) / i128::from(TICKS)) as i64
                };
                self.pending.push_back(Packet { start, samples });
            }
        }
        Ok(())
    }
}

fn mix_packets(queue: &mut VecDeque<Packet>, offset: i64, out: &mut [i16]) {
    let end = offset + (out.len() / CHANNELS) as i64;
    while let Some(packet) = queue.front() {
        if packet.start >= end {
            break;
        }
        let packet_end = packet.start + (packet.samples.len() / CHANNELS) as i64;
        let left = offset.max(packet.start);
        let right = end.min(packet_end);
        if left < right {
            let source = (left - packet.start) as usize * CHANNELS;
            let dest = (left - offset) as usize * CHANNELS;
            let count = (right - left) as usize * CHANNELS;
            for (dst, src) in out[dest..dest + count]
                .iter_mut()
                .zip(&packet.samples[source..source + count])
            {
                *dst = dst.saturating_add(*src);
            }
        }
        if packet_end > end {
            break;
        }
        queue.pop_front();
    }
}

pub(super) struct Track {
    sources: Vec<Source>,
    stream: u32,
    origin: i64,
    written: i64,
    pub warning: Option<String>,
}

impl Track {
    pub unsafe fn add(writer: &IMFSinkWriter, mode: Mode) -> windows::core::Result<Option<Self>> {
        if mode == Mode::Silent {
            return Ok(None);
        }
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mut sources = Vec::new();
        if matches!(mode, Mode::System | Mode::Both) {
            sources.push(Source::open(&devices, true)?);
        }
        if matches!(mode, Mode::Microphone | Mode::Both) {
            sources.push(Source::open(&devices, false)?);
        }
        let output = audio_type(true)?;
        let stream = writer.AddStream(&output)?;
        writer.SetInputMediaType(stream, &audio_type(false)?, None)?;
        Ok(Some(Self {
            sources,
            stream,
            origin: 0,
            written: 0,
            warning: None,
        }))
    }

    pub unsafe fn begin(&mut self, position: Duration) -> windows::core::Result<()> {
        let (mut count, mut frequency) = (0, 0);
        QueryPerformanceCounter(&mut count)?;
        QueryPerformanceFrequency(&mut frequency)?;
        self.origin = (i128::from(count) * i128::from(TICKS) / i128::from(frequency)) as i64
            - (position.as_nanos() / 100) as i64;
        Ok(())
    }

    pub unsafe fn pause(
        &mut self,
        writer: &IMFSinkWriter,
        at: Duration,
    ) -> windows::core::Result<()> {
        self.write_until(writer, at, true)?;
        for source in self.sources.iter_mut().filter(|s| !s.failed) {
            source.client.Stop()?;
            source.client.Reset()?;
            source.pending.clear();
        }
        Ok(())
    }

    pub unsafe fn resume(&mut self, at: Duration) -> windows::core::Result<()> {
        self.begin(at)?;
        for source in self.sources.iter().filter(|s| !s.failed) {
            source.client.Start()?;
        }
        Ok(())
    }

    pub unsafe fn write_until(
        &mut self,
        writer: &IMFSinkWriter,
        position: Duration,
        finish: bool,
    ) -> windows::core::Result<()> {
        let now = (position.as_nanos() * u128::from(RATE) / 1_000_000_000) as i64;
        for source in &mut self.sources {
            if !source.failed {
                if let Err(error) = source.poll(self.origin, now) {
                    source.failed = true;
                    self.warning = Some(format!("录制期间音频设备断开，缺失片段已补静音。{error}"));
                }
            }
        }
        // WASAPI delivers packets after their start time. Keep a small mixing window
        // so inactive loopback devices can contribute silence without delaying video.
        let until = if finish {
            now
        } else {
            now.saturating_sub(i64::from(RATE) / 10)
        };
        while self.written < until {
            let count = (until - self.written).min(4096) as usize;
            let mut pcm = vec![0i16; count * CHANNELS];
            for source in &mut self.sources {
                mix_packets(&mut source.pending, self.written, &mut pcm);
            }
            let length = (pcm.len() * size_of::<i16>()) as u32;
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr().cast::<u8>(), data, length as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let stamp = self.written * TICKS / i64::from(RATE);
            self.written += count as i64;
            sample.SetSampleTime(stamp)?;
            sample.SetSampleDuration(self.written * TICKS / i64::from(RATE) - stamp)?;
            writer.WriteSample(self.stream, &sample)?;
        }
        Ok(())
    }
}

unsafe fn audio_type(encoded: bool) -> windows::core::Result<IMFMediaType> {
    let media = MFCreateMediaType()?;
    media.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    media.SetGUID(
        &MF_MT_SUBTYPE,
        if encoded {
            &MFAudioFormat_AAC
        } else {
            &MFAudioFormat_PCM
        },
    )?;
    media.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
    media.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
    media.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
    media.SetUINT32(
        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
        if encoded { 16_000 } else { RATE * 4 },
    )?;
    if !encoded {
        media.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
    }
    Ok(media)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_stay_silent_and_mixed_samples_clip_and_survive_block_boundaries() {
        let mut first = VecDeque::from([Packet {
            start: 1,
            samples: vec![30_000, -30_000, 101, -102],
        }]);
        let mut second = VecDeque::from([Packet {
            start: 1,
            samples: vec![4000, -4000],
        }]);
        let mut block = [0; 4];
        mix_packets(&mut first, 0, &mut block);
        mix_packets(&mut second, 0, &mut block);
        assert_eq!(block, [0, 0, i16::MAX, i16::MIN]);
        let mut next = [0; 4];
        mix_packets(&mut first, 2, &mut next);
        assert_eq!(next, [101, -102, 0, 0]);
        assert!(first.is_empty());
        assert!(second.is_empty());
    }
}
