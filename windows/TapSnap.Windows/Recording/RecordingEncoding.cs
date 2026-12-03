using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using global::Windows.Media.Core;
using global::Windows.Media.MediaProperties;
using global::Windows.Media.Transcoding;
using global::Windows.Security.Cryptography;
using global::Windows.Storage;

namespace TapSnap.Windows;

internal sealed partial class RecordingPreview
{
    // MF_MT_DEFAULT_STRIDE in mfapi.h. A positive stride describes top-down WPF pixels.
    private static readonly Guid DefaultStride = new("644b4e48-1e02-4516-b0eb-c01ca9d49ac6");

    internal void SaveGif(string path, double from, double to, int fps, int longestEdge, CancellationToken cancellation,
        RecordingOverlay[] overlays, double speed = 1.0, Action<double>? onProgress = null,
        RecordingStudioSettings? studio = null)
    {
        bool useStudio = studio != null && !studio.IsVideoIdentity;
        string temporary = path + ".tapsnap-" + Guid.NewGuid().ToString("N");
        var samples = new List<(double Time, ushort Delay, int FrameIndex)>();
        var uniqueFrames = new List<int>();
        int lastFrame = -1;
        foreach (var s in RecordingOverlay.GifSamples(from, to, fps, overlays, speed))
        {
            int fi = frames.IndexAt(s.Time);
            samples.Add((s.Time, s.Delay, fi));
            if (fi != lastFrame) { uniqueFrames.Add(fi); lastFrame = fi; }
        }
        if (samples.Count == 0) throw new InvalidDataException("没有可导出的 GIF 帧。");

        using var decodeCts = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
        var channel = Channel.CreateBounded<(int FrameIndex, byte[] Pixels, int Width, int Height, int Stride)>(
            new BoundedChannelOptions(2) { SingleWriter = true, SingleReader = true });
        var pool = new ConcurrentBag<byte[]>();

        var decoderTask = Task.Run(() =>
        {
            try
            {
                using var input = frames.Open();
                foreach (int fi in uniqueFrames)
                {
                    decodeCts.Token.ThrowIfCancellationRequested();
                    var frame = frames.ReadFrame(input, fi, longestEdge);
                    var bitmap = new FormatConvertedBitmap(frame, PixelFormats.Bgra32, null, 0);
                    int stride = checked(bitmap.PixelWidth * 4);
                    int byteCount = checked(stride * bitmap.PixelHeight);
                    if (!pool.TryTake(out var buf) || buf.Length != byteCount)
                        buf = new byte[byteCount];
                    bitmap.CopyPixels(buf, stride, 0);
                    channel.Writer.WriteAsync((fi, buf, bitmap.PixelWidth, bitmap.PixelHeight, stride), decodeCts.Token)
                        .AsTask().GetAwaiter().GetResult();
                }
                channel.Writer.TryComplete();
            }
            catch (Exception ex)
            {
                channel.Writer.TryComplete(ex);
            }
        });

        try
        {
            using (var output = File.Create(temporary))
            using (var writer = new BinaryWriter(output))
            {
                RecordingGifWriter? animation = null;
                RecordingStudioRenderSession? studioSession = null;
                byte[]? pixels = null, annotated = null, studioBuf = null;
                int previousIndex = -1, srcW = 0, srcH = 0, stride = 0, outW = 0, outH = 0, outStride = 0, lastReported = -1;
                try
                {
                for (int i = 0; i < samples.Count; i++)
                {
                    cancellation.ThrowIfCancellationRequested();
                    var sample = samples[i];
                    if (sample.FrameIndex != previousIndex)
                    {
                        if (pixels != null && pool.Count < 3) pool.Add(pixels);
                        if (!channel.Reader.TryRead(out var next))
                            next = channel.Reader.ReadAsync(decodeCts.Token).AsTask().GetAwaiter().GetResult();
                        pixels = next.Pixels;
                        srcW = next.Width;
                        srcH = next.Height;
                        stride = next.Stride;
                        if (animation == null)
                        {
                            if (useStudio)
                            {
                                (outW, outH) = RecordingStudioMath.OutputSize(studio!.Aspect, srcW, srcH, longestEdge > 0 ? longestEdge : 1280);
                                outStride = checked(outW * 4);
                                studioBuf = new byte[checked(outStride * outH)];
                                studioSession = new RecordingStudioRenderSession(srcW, srcH, outW, outH, studio!);
                                animation = new RecordingGifWriter(writer, outW, outH);
                            }
                            else
                            {
                                animation = new RecordingGifWriter(writer, srcW, srcH);
                            }
                        }
                        previousIndex = sample.FrameIndex;
                    }
                    var outputPixels = pixels!;
                    foreach (var layer in overlays)
                    {
                        if (!layer.Mark.Active(sample.Time)) continue;
                        if (outputPixels == pixels)
                        {
                            annotated ??= new byte[pixels!.Length];
                            pixels!.CopyTo(annotated, 0);
                            outputPixels = annotated;
                        }
                        layer.Paint(outputPixels, stride);
                    }
                    if (useStudio)
                    {
                        studioSession!.RenderFrame(outputPixels, stride, sample.Time, studioBuf!, outStride);
                        animation!.Append(studioBuf!, sample.Delay);
                    }
                    else
                    {
                        animation!.Append(outputPixels, sample.Delay);
                    }
                    if (onProgress != null)
                    {
                        int pct = (i + 1) * 100 / samples.Count;
                        if (pct != lastReported) { lastReported = pct; onProgress((i + 1d) / samples.Count); }
                    }
                }
                if (animation == null) throw new InvalidDataException("没有可导出的 GIF 帧。");
                animation.Finish();
                }
                finally { studioSession?.Dispose(); }
            }
            cancellation.ThrowIfCancellationRequested();
            File.Move(temporary, path, true);
        }
        finally
        {
            decodeCts.Cancel();
            try { decoderTask.GetAwaiter().GetResult(); }
            catch (Exception) { }
            File.Delete(temporary);
        }
    }

    internal async Task SaveMp4(string path, double from, double to, CancellationToken cancellation,
        RecordingOverlay[]? overlays = null, double speed = 1.0, Action<double>? onProgress = null,
        RecordingStudioSettings? studio = null)
    {
        cancellation.ThrowIfCancellationRequested();
        bool useStudioVideo = studio != null && !studio.IsVideoIdentity;
        var audioEdits = studio?.AudioEdits ?? new RecordingAudioEdits();
        int fps = videoRate;
        int srcW = frames.Width & ~1, srcH = frames.Height & ~1;
        if (srcW == 0 || srcH == 0) throw new InvalidOperationException("录屏区域太小。");
        var (w, h) = useStudioVideo ? RecordingStudioMath.OutputSize(studio!.Aspect, srcW, srcH, 1920) : (srcW, srcH);
        double clampedSpeed = Math.Clamp(speed, 0.25, 4.0);
        bool unitySpeed = Math.Abs(clampedSpeed - 1.0) < 1e-6;
        double outDuration = Math.Max(1d / fps, (to - from) / clampedSpeed);
        int count = Math.Max(1, (int)Math.Ceiling(outDuration * fps));
        int srcStride = checked(srcW * 4);
        int srcFrameBytes = checked(srcStride * srcH);
        int stride = checked(w * 4);
        int frameBytes = checked(stride * h);

        double SourceTimeAt(int framePos)
        {
            double offset = framePos / (double)fps;
            return unitySpeed ? from + offset : Math.Min(to, from + offset * clampedSpeed);
        }

        // 预先收集有序唯一帧索引，在后台线程提前解码 JPEG 与硬件 H.264 编码流水线并行。
        var uniqueFrames = new List<int>();
        int lastQueued = -1;
        for (int i = 0; i < count; i++)
        {
            int fi = frames.IndexAt(SourceTimeAt(i));
            if (fi != lastQueued) { uniqueFrames.Add(fi); lastQueued = fi; }
        }

        var props = VideoEncodingProperties.CreateUncompressed(MediaEncodingSubtypes.Bgra8, (uint)w, (uint)h);
        props.Properties[DefaultStride] = (uint)stride;
        props.FrameRate.Numerator = (uint)fps;
        props.FrameRate.Denominator = 1;
        var source = new MediaStreamSource(new VideoStreamDescriptor(props))
        {
            BufferTime = TimeSpan.Zero, Duration = TimeSpan.FromSeconds(outDuration)
        };

        using var decodeCts = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
        var channel = Channel.CreateBounded<(int FrameIndex, byte[] Pixels)>(
            new BoundedChannelOptions(3) { SingleWriter = true, SingleReader = true });
        var pool = new ConcurrentBag<byte[]>();

        var decoderTask = Task.Run(() =>
        {
            try
            {
                using var videoFile = frames.Open();
                foreach (int fi in uniqueFrames)
                {
                    decodeCts.Token.ThrowIfCancellationRequested();
                    if (!pool.TryTake(out var buf)) buf = new byte[srcFrameBytes];
                    var bitmap = new FormatConvertedBitmap(frames.ReadFrame(videoFile, fi), PixelFormats.Bgra32, null, 0);
                    bitmap.CopyPixels(new Int32Rect(0, 0, srcW, srcH), buf, srcStride, 0);
                    channel.Writer.WriteAsync((fi, buf), decodeCts.Token).AsTask().GetAwaiter().GetResult();
                }
                channel.Writer.TryComplete();
            }
            catch (Exception ex)
            {
                channel.Writer.TryComplete(ex);
            }
        });

        using var sound = (audio == null || audioEdits.IsMuted)
            ? null
            : File.OpenHandle(audio, FileMode.Open, FileAccess.Read, FileShare.Read, FileOptions.RandomAccess);
        AudioStreamDescriptor? audioStream = null;
        if (sound != null)
        {
            audioStream = new AudioStreamDescriptor(AudioEncodingProperties.CreatePcm(RecordingAudio.SampleRate, 2, 16));
            source.AddStreamDescriptor(audioStream);
        }
        source.Starting += (_, e) => e.Request.SetActualStartPosition(TimeSpan.Zero);
        int index = 0;
        int previousFrame = -1;
        byte[]? currentPixels = null;
        byte[]? annotated = null;
        byte[]? studioPixels = useStudioVideo ? new byte[frameBytes] : null;
        using var mp4StudioSession = useStudioVideo ? new RecordingStudioRenderSession(srcW, srcH, w, h, studio!) : null;
        long audioOffset = 0;
        int lastReportedPct = -1;
        const int sampleRate = RecordingAudio.SampleRate, soundFrameBytes = RecordingAudio.FrameBytes;
        Exception? playbackError = null;
        source.SampleRequested += (_, e) =>
        {
            if (cancellation.IsCancellationRequested) { e.Request.Sample = null; return; }
            try
            {
                if (e.Request.StreamDescriptor is AudioStreamDescriptor && sound != null)
                {
                    long maxFrames = (long)(outDuration * sampleRate);
                    if (audioOffset >= maxFrames) { e.Request.Sample = null; return; }
                    int length = (int)Math.Min(960L, maxFrames - audioOffset);
                    byte[] buffer = new byte[length * soundFrameBytes];
                    if (unitySpeed)
                    {
                        long originalOffset = checked(((long)(from * sampleRate) + audioOffset) * soundFrameBytes);
                        for (int offset = 0; offset < buffer.Length;)
                        {
                            int read = RandomAccess.Read(sound, buffer.AsSpan(offset), originalOffset + offset);
                            if (read == 0) break;
                            offset += read;
                        }
                    }
                    else
                    {
                        long firstSrc = (long)(from * sampleRate + audioOffset * clampedSpeed);
                        long lastSrc = (long)(from * sampleRate + (audioOffset + length - 1) * clampedSpeed);
                        int srcSpanFrames = (int)Math.Max(1, lastSrc - firstSrc + 1);
                        byte[] srcBuf = new byte[srcSpanFrames * soundFrameBytes];
                        long byteStart = checked(firstSrc * soundFrameBytes);
                        for (int offset = 0; offset < srcBuf.Length;)
                        {
                            int read = RandomAccess.Read(sound, srcBuf.AsSpan(offset), byteStart + offset);
                            if (read == 0) break;
                            offset += read;
                        }
                        for (int j = 0; j < length; j++)
                        {
                            long sIdx = (long)(from * sampleRate + (audioOffset + j) * clampedSpeed) - firstSrc;
                            if (sIdx >= 0 && sIdx < srcSpanFrames)
                                Buffer.BlockCopy(srcBuf, (int)(sIdx * soundFrameBytes), buffer, j * soundFrameBytes, soundFrameBytes);
                        }
                    }
                    if (!audioEdits.IsIdentity)
                        RecordingAudioPcm.ProcessStereo16(buffer, audioEdits);
                    var audioSample = MediaStreamSample.CreateFromBuffer(CryptographicBuffer.CreateFromByteArray(buffer),
                        TimeSpan.FromSeconds(audioOffset / (double)sampleRate));
                    audioSample.Duration = TimeSpan.FromSeconds(length / (double)sampleRate);
                    audioOffset += length;
                    e.Request.Sample = audioSample;
                    return;
                }
                if (index >= count) { e.Request.Sample = null; return; }
                int currentIdx = index++;
                double offsetSeconds = currentIdx / (double)fps;
                double sourceTime = SourceTimeAt(currentIdx);
                int frameIndex = frames.IndexAt(sourceTime);
                if (frameIndex != previousFrame)
                {
                    if (currentPixels != null && pool.Count < 4) pool.Add(currentPixels);
                    if (!channel.Reader.TryRead(out var next))
                        next = channel.Reader.ReadAsync(decodeCts.Token).AsTask().GetAwaiter().GetResult();
                    currentPixels = next.Pixels;
                    previousFrame = frameIndex;
                }
                var outputPixels = currentPixels!;
                if (overlays != null)
                    foreach (var layer in overlays)
                    {
                        if (!layer.Mark.Active(sourceTime)) continue;
                        if (outputPixels == currentPixels)
                        {
                            annotated ??= new byte[srcFrameBytes];
                            currentPixels!.CopyTo(annotated, 0);
                            outputPixels = annotated;
                        }
                        layer.Paint(outputPixels, srcStride);
                    }
                byte[] finalPixels = outputPixels;
                if (useStudioVideo)
                {
                    mp4StudioSession!.RenderFrame(outputPixels, srcStride, sourceTime, studioPixels!, stride);
                    finalPixels = studioPixels!;
                }
                var sample = MediaStreamSample.CreateFromBuffer(CryptographicBuffer.CreateFromByteArray(finalPixels), TimeSpan.FromSeconds(offsetSeconds));
                sample.Duration = TimeSpan.FromSeconds(Math.Max(0.001, Math.Min(1d / fps, outDuration - offsetSeconds)));
                e.Request.Sample = sample;
                if (onProgress != null)
                {
                    int pct = (currentIdx + 1) * 100 / count;
                    if (pct != lastReportedPct) { lastReportedPct = pct; onProgress((currentIdx + 1d) / count); }
                }
            }
            catch (Exception error)
            {
                Interlocked.CompareExchange(ref playbackError, error, null);
                source.NotifyError(MediaStreamSourceErrorStatus.Other);
            }
        };
        string temporary = path + ".tapsnap-" + Guid.NewGuid().ToString("N") + ".mp4";
        try
        {
            using (File.Create(temporary)) { }
            var file = await StorageFile.GetFileFromPathAsync(temporary);
            using (var output = await file.OpenAsync(FileAccessMode.ReadWrite))
            {
                var transcoder = new MediaTranscoder { HardwareAccelerationEnabled = true };
                var profile = MediaEncodingProfile.CreateMp4(VideoEncodingQuality.HD720p);
                // Media Foundation shifts the first presentation timestamp when it
                // reorders B-frames. Keep the exported timeline anchored to zero.
                profile.Video.ProfileId = H264ProfileIds.Baseline;
                profile.Video.Width = (uint)w;
                profile.Video.Height = (uint)h;
                profile.Video.Bitrate = 8_000_000;
                profile.Video.FrameRate.Numerator = (uint)fps;
                profile.Video.FrameRate.Denominator = 1;
                if (audioStream == null) profile.Audio = null;
                else
                {
                    profile.Audio.SampleRate = sampleRate;
                    profile.Audio.ChannelCount = 2;
                    profile.Audio.Bitrate = 128_000;
                }
                var prepared = await transcoder.PrepareMediaStreamSourceTranscodeAsync(source, output, profile);
                if (!prepared.CanTranscode) throw new InvalidOperationException(prepared.FailureReason.ToString());
                try { await prepared.TranscodeAsync().AsTask(cancellation); }
                catch (Exception) when (playbackError != null) { throw new IOException("无法读取录制数据。", playbackError); }
            }
            cancellation.ThrowIfCancellationRequested();
            File.Move(temporary, path, true);
        }
        finally
        {
            decodeCts.Cancel();
            try { await decoderTask; }
            catch (Exception) { }
            File.Delete(temporary);
        }
    }
}
