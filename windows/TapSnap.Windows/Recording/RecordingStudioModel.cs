using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace TapSnap.Windows;

internal enum RecordingStudioAspect
{
    Original = 0,
    Landscape16x9 = 1,
    Square1x1 = 2,
    Portrait9x16 = 3
}

internal enum RecordingStudioBackdrop
{
    Aurora = 0,
    Sunset = 1,
    Mint = 2,
    Obsidian = 3,
    Paper = 4,
    BlurSelf = 5
}

internal enum RecordingStudioPreset
{
    AuroraCinema = 0,
    VerticalSocial = 1,
    MinimalCard = 2,
    DarkCode = 3,
    Raw = 4
}

internal enum RecordingZoomEasing
{
    Cinema = 0,
    Snappy = 1,
    Spring = 2
}

/// <summary>
/// 仅记录鼠标点击时刻与归一化坐标 (0..1，左上为原点)，绝不存储任何键盘输入文本。
/// </summary>
internal readonly record struct RecordingClickSample(double Time, double X, double Y);

internal sealed record RecordingZoomSegment(
    Guid Id,
    double Start,
    double End,
    double Scale = 1.8,
    double FocusX = 0.5,
    double FocusY = 0.5,
    string Label = "点击聚焦")
{
    public double Duration => Math.Max(0, End - Start);

    public static RecordingZoomSegment Create(double start, double end, double scale = 1.8,
        double focusX = 0.5, double focusY = 0.5, string label = "点击聚焦")
    {
        double s = Math.Max(0, start);
        double e = Math.Max(s + 0.2, end);
        return new RecordingZoomSegment(
            Guid.NewGuid(),
            s,
            e,
            Math.Clamp(scale, 1.15, 2.6),
            Math.Clamp(focusX, 0.08, 0.92),
            Math.Clamp(focusY, 0.08, 0.92),
            label);
    }
}

internal readonly record struct RecordingStudioCameraState(
    double Scale,
    double FocusX,
    double FocusY,
    double Velocity,
    Guid? ActiveSegmentId)
{
    public static readonly RecordingStudioCameraState Identity = new(1.0, 0.5, 0.5, 0.0, null);
}

internal sealed record RecordingAudioEdits(
    bool IsMuted = false,
    int VolumePercent = 100,
    bool ConvertToMono = false)
{
    public double Gain => IsMuted ? 0.0 : Math.Clamp(VolumePercent, 0, 200) / 100.0;
    public bool IsIdentity => !IsMuted && VolumePercent == 100 && !ConvertToMono;
}

internal sealed record RecordingStudioSettings(
    RecordingStudioAspect Aspect = RecordingStudioAspect.Original,
    RecordingStudioBackdrop Backdrop = RecordingStudioBackdrop.Aurora,
    double Padding = 0.0,
    double CornerRadius = 0.0,
    double ShadowIntensity = 0.0,
    bool AutoZoomEnabled = false,
    bool MotionBlurEnabled = true,
    RecordingZoomEasing ZoomEasing = RecordingZoomEasing.Cinema,
    double DefaultZoomScale = 1.5,
    double ZoomRampDuration = 0.38,
    RecordingZoomSegment[]? ZoomSegments = null,
    RecordingAudioEdits? Audio = null)
{
    public static readonly RecordingStudioSettings Raw = new();

    public RecordingZoomSegment[] Segments => ZoomSegments ?? [];
    public RecordingAudioEdits AudioEdits => Audio ?? new RecordingAudioEdits();

    public bool IsVideoIdentity =>
        Aspect == RecordingStudioAspect.Original &&
        Padding <= 0.0001 &&
        CornerRadius <= 0.01 &&
        ShadowIntensity <= 0.01 &&
        (!AutoZoomEnabled || Segments.Length == 0);

    public bool IsIdentity => IsVideoIdentity && AudioEdits.IsIdentity;

    public RecordingStudioSettings ApplyPreset(RecordingStudioPreset preset) => preset switch
    {
        RecordingStudioPreset.AuroraCinema => this with
        {
            Aspect = RecordingStudioAspect.Landscape16x9,
            Backdrop = RecordingStudioBackdrop.Aurora,
            Padding = 0.085,
            CornerRadius = 16,
            ShadowIntensity = 0.65,
            AutoZoomEnabled = true
        },
        RecordingStudioPreset.VerticalSocial => this with
        {
            Aspect = RecordingStudioAspect.Portrait9x16,
            Backdrop = RecordingStudioBackdrop.Sunset,
            Padding = 0.06,
            CornerRadius = 18,
            ShadowIntensity = 0.55,
            AutoZoomEnabled = true
        },
        RecordingStudioPreset.MinimalCard => this with
        {
            Aspect = RecordingStudioAspect.Square1x1,
            Backdrop = RecordingStudioBackdrop.Paper,
            Padding = 0.10,
            CornerRadius = 14,
            ShadowIntensity = 0.35,
            AutoZoomEnabled = false
        },
        RecordingStudioPreset.DarkCode => this with
        {
            Aspect = RecordingStudioAspect.Landscape16x9,
            Backdrop = RecordingStudioBackdrop.Obsidian,
            Padding = 0.075,
            CornerRadius = 14,
            ShadowIntensity = 0.72,
            AutoZoomEnabled = true
        },
        _ => this with
        {
            Aspect = RecordingStudioAspect.Original,
            Padding = 0,
            CornerRadius = 0,
            ShadowIntensity = 0,
            AutoZoomEnabled = false
        }
    };

    public string Fingerprint()
    {
        if (IsIdentity) return "raw";
        var segStr = string.Join(",", Segments.Select(s => $"{s.Start:F2}-{s.End:F2}@{s.Scale:F2}({s.FocusX:F2},{s.FocusY:F2})"));
        var a = AudioEdits;
        return $"{(int)Aspect}|{(int)Backdrop}|{Padding:F3}|{CornerRadius:F1}|{ShadowIntensity:F2}|{AutoZoomEnabled}|{MotionBlurEnabled}|{(int)ZoomEasing}|{ZoomRampDuration:F2}|{segStr}|{a.IsMuted}:{a.VolumePercent}:{a.ConvertToMono}";
    }
}

internal static class RecordingStudioMath
{
    public static string AspectTitle(RecordingStudioAspect aspect) => aspect switch
    {
        RecordingStudioAspect.Original => "原始",
        RecordingStudioAspect.Landscape16x9 => "16:9",
        RecordingStudioAspect.Square1x1 => "1:1",
        RecordingStudioAspect.Portrait9x16 => "9:16",
        _ => "原始"
    };

    public static string BackdropTitle(RecordingStudioBackdrop backdrop) => backdrop switch
    {
        RecordingStudioBackdrop.Aurora => "极光蓝",
        RecordingStudioBackdrop.Sunset => "落日霓虹",
        RecordingStudioBackdrop.Mint => "薄荷青",
        RecordingStudioBackdrop.Obsidian => "暗夜黑",
        RecordingStudioBackdrop.Paper => "极简纸白",
        RecordingStudioBackdrop.BlurSelf => "原片虚化",
        _ => "极光蓝"
    };

    public static string PresetTitle(RecordingStudioPreset preset) => preset switch
    {
        RecordingStudioPreset.AuroraCinema => "极光电影",
        RecordingStudioPreset.VerticalSocial => "竖屏爆款",
        RecordingStudioPreset.MinimalCard => "极简白卡",
        RecordingStudioPreset.DarkCode => "暗夜代码",
        RecordingStudioPreset.Raw => "纯原片",
        _ => "纯原片"
    };

    public static string EasingTitle(RecordingZoomEasing easing) => easing switch
    {
        RecordingZoomEasing.Cinema => "电影柔缓",
        RecordingZoomEasing.Snappy => "干脆利落",
        RecordingZoomEasing.Spring => "轻弹跟焦",
        _ => "电影柔缓"
    };

    public static uint[] BackdropGradientRgb(RecordingStudioBackdrop backdrop) => backdrop switch
    {
        RecordingStudioBackdrop.Aurora => [0x1D4ED8u, 0x3B82F6u, 0x7C3AEDu],
        RecordingStudioBackdrop.Sunset => [0xFB7185u, 0xF97316u, 0xF59E0Bu],
        RecordingStudioBackdrop.Mint => [0x0D9488u, 0x14B8A6u, 0x38BDF8u],
        RecordingStudioBackdrop.Obsidian => [0x0F172Au, 0x1E293Bu, 0x312E81u],
        RecordingStudioBackdrop.Paper => [0xF8FAFCu, 0xE2E8F0u, 0xF1F5F9u],
        RecordingStudioBackdrop.BlurSelf => [0x1E293Bu, 0x334155u, 0x0F172Au],
        _ => [0x1D4ED8u, 0x3B82F6u, 0x7C3AEDu]
    };

    public static (int Width, int Height) OutputSize(RecordingStudioAspect aspect, int sourceWidth, int sourceHeight, int maxLongEdge = 1920)
    {
        static int Even(double v) => Math.Max(2, ((int)Math.Round(v)) & ~1);
        int sw = Math.Max(2, sourceWidth);
        int sh = Math.Max(2, sourceHeight);
        double? ratio = aspect switch
        {
            RecordingStudioAspect.Original => null,
            RecordingStudioAspect.Landscape16x9 => 16.0 / 9.0,
            RecordingStudioAspect.Square1x1 => 1.0,
            RecordingStudioAspect.Portrait9x16 => 9.0 / 16.0,
            _ => null
        };
        if (ratio == null)
        {
            if (maxLongEdge > 0 && Math.Max(sw, sh) > maxLongEdge)
            {
                double s = maxLongEdge / (double)Math.Max(sw, sh);
                return (Even(sw * s), Even(sh * s));
            }
            return (Even(sw), Even(sh));
        }

        double limit = maxLongEdge > 0 ? Math.Min(1920, maxLongEdge) : 1920;
        double longEdge = Math.Min(limit, Math.Max(Math.Min(720, limit), Math.Max(sw, sh)));
        if (ratio.Value >= 1.0)
        {
            int w = Even(longEdge);
            int h = Even(w / ratio.Value);
            return (w, h);
        }
        else
        {
            int h = Even(Math.Min(limit, Math.Max(Math.Min(1080, limit), longEdge)));
            int w = Even(h * ratio.Value);
            return (w, h);
        }
    }

    public static (double X, double Y, double Width, double Height) CardRect(
        double sourceWidth, double sourceHeight, double canvasWidth, double canvasHeight, double padding)
    {
        double shortEdge = Math.Min(canvasWidth, canvasHeight);
        double pad = shortEdge * Math.Clamp(padding, 0, 0.22);
        double availW = Math.Max(2, canvasWidth - pad * 2);
        double availH = Math.Max(2, canvasHeight - pad * 2);
        double scale = Math.Min(availW / Math.Max(1, sourceWidth), availH / Math.Max(1, sourceHeight));
        double w = sourceWidth * scale;
        double h = sourceHeight * scale;
        return ((canvasWidth - w) / 2.0, (canvasHeight - h) / 2.0, w, h);
    }

    public static double EvaluateEasing(RecordingZoomEasing easing, double rawT)
    {
        double t = Math.Clamp(rawT, 0.0, 1.0);
        return easing switch
        {
            RecordingZoomEasing.Cinema => t * t * t * (t * (t * 6.0 - 15.0) + 10.0),
            RecordingZoomEasing.Snappy => t < 0.5 ? 4.0 * t * t * t : 1.0 - Math.Pow(-2.0 * t + 2.0, 3.0) / 2.0,
            RecordingZoomEasing.Spring => Math.Clamp(1.0 + 2.4 * Math.Pow(t - 1.0, 3.0) + 1.4 * Math.Pow(t - 1.0, 2.0), 0.0, 1.06),
            _ => t
        };
    }

    public static RecordingZoomSegment[] GenerateZoomSegments(
        IReadOnlyList<RecordingClickSample> clicks, double duration, double defaultScale = 1.5)
    {
        if (duration < 0.6 || clicks.Count == 0) return [];
        var sorted = clicks
            .Where(c => double.IsFinite(c.Time) && c.Time >= 0 && c.Time <= duration)
            .OrderBy(c => c.Time)
            .ToList();
        if (sorted.Count == 0) return [];

        var clusters = new List<List<RecordingClickSample>>();
        foreach (var sample in sorted)
        {
            if (clusters.Count > 0)
            {
                var last = clusters[^1];
                var prev = last[^1];
                double dx = sample.X - prev.X, dy = sample.Y - prev.Y;
                if (sample.Time - prev.Time <= 1.35 && Math.Sqrt(dx * dx + dy * dy) <= 0.28)
                {
                    last.Add(sample);
                    continue;
                }
            }
            clusters.Add([sample]);
        }

        var segments = new List<RecordingZoomSegment>();
        for (int i = 0; i < clusters.Count; i++)
        {
            var cluster = clusters[i];
            double first = cluster[0].Time;
            double last = cluster[^1].Time;
            double avgX = cluster.Average(c => c.X);
            double avgY = cluster.Average(c => c.Y);
            double start = Math.Max(0, first - 0.35);
            double end = Math.Min(duration, Math.Max(last + 0.85, start + 1.45));
            if (end - start < 0.8)
            {
                end = Math.Min(duration, start + 0.8);
                start = Math.Max(0, end - 0.8);
            }

            if (segments.Count > 0)
            {
                var prev = segments[^1];
                if (start < prev.End + 0.35)
                {
                    double mid = (prev.End + start) / 2.0;
                    const double minGap = 0.08;
                    if (mid - prev.Start >= 0.7 && end - mid >= 0.7)
                    {
                        segments[^1] = prev with { End = Math.Max(prev.Start + 0.6, mid - minGap) };
                        start = Math.Min(end - 0.6, mid + minGap);
                    }
                    else
                    {
                        segments[^1] = prev with
                        {
                            End = Math.Max(prev.End, end),
                            FocusX = Math.Clamp((prev.FocusX + avgX) / 2.0, 0.12, 0.88),
                            FocusY = Math.Clamp((prev.FocusY + avgY) / 2.0, 0.12, 0.88)
                        };
                        continue;
                    }
                }
            }

            if (end - start < 0.45) continue;
            segments.Add(RecordingZoomSegment.Create(
                start, end, defaultScale,
                Math.Clamp(avgX, 0.12, 0.88),
                Math.Clamp(avgY, 0.12, 0.88),
                $"点击聚焦 #{i + 1}"));
        }
        return segments.ToArray();
    }

    public static RecordingZoomSegment? InsertNonOverlappingZoom(
        double time, double duration, IReadOnlyList<RecordingZoomSegment> existing,
        double scale = 1.5, double focusX = 0.5, double focusY = 0.5)
    {
        if (duration < 0.5) return null;
        var sorted = existing.OrderBy(s => s.Start).ToList();
        double desired = Math.Clamp(duration * 0.22, 0.7, 1.8);
        const double gap = 0.08;
        double target = Math.Clamp(time, 0, duration);

        var slots = new List<(double Start, double End)>();
        double cursor = 0;
        foreach (var seg in sorted)
        {
            double slotEnd = Math.Max(cursor, seg.Start - gap);
            if (slotEnd - cursor >= 0.45) slots.Add((cursor, slotEnd));
            cursor = Math.Max(cursor, seg.End + gap);
        }
        if (duration - cursor >= 0.45) slots.Add((cursor, duration));
        if (slots.Count == 0) return null;

        var chosen = slots.OrderBy(slot =>
            target < slot.Start ? slot.Start - target : (target > slot.End ? target - slot.End : 0)).First();

        double span = Math.Min(desired, chosen.End - chosen.Start);
        double center = Math.Clamp(target, chosen.Start + span / 2.0, chosen.End - span / 2.0);
        double start = Math.Max(chosen.Start, center - span / 2.0);
        double end = Math.Min(chosen.End, start + span);
        if (end - start < 0.4) return null;
        return RecordingZoomSegment.Create(start, end, scale, focusX, focusY, $"手动缩放 @ {start:F1}s");
    }

    public static RecordingStudioCameraState EvaluateCamera(
        double time, IReadOnlyList<RecordingZoomSegment> segments, bool enabled, RecordingZoomEasing easing,
        double rampDuration = 0.38)
    {
        if (!enabled || segments.Count == 0 || !double.IsFinite(time))
            return RecordingStudioCameraState.Identity;

        double clampedRamp = Math.Clamp(rampDuration, 0.10, 0.85);
        foreach (var seg in segments)
        {
            if (time < seg.Start || time > seg.End) continue;
            double segDur = Math.Max(0.001, seg.End - seg.Start);
            double ramp = Math.Min(clampedRamp, segDur * 0.32);
            double weight;
            double slope = 0;
            if (time < seg.Start + ramp)
            {
                double u = (time - seg.Start) / ramp;
                weight = EvaluateEasing(easing, u);
                double wNext = EvaluateEasing(easing, Math.Min(1.0, u + 0.02));
                slope = Math.Abs(wNext - weight) / (0.02 * ramp);
            }
            else if (time > seg.End - ramp)
            {
                double u = (seg.End - time) / ramp;
                weight = EvaluateEasing(easing, u);
                double wNext = EvaluateEasing(easing, Math.Min(1.0, u + 0.02));
                slope = Math.Abs(wNext - weight) / (0.02 * ramp);
            }
            else
            {
                weight = 1.0;
            }
            double scale = Math.Max(1.0, 1.0 + (seg.Scale - 1.0) * weight);
            double velocity = Math.Abs(seg.Scale - 1.0) * slope;
            return new RecordingStudioCameraState(scale, seg.FocusX, seg.FocusY, velocity, seg.Id);
        }
        return RecordingStudioCameraState.Identity;
    }
}

internal static class RecordingAudioPcm
{
    /// <summary>
    /// 对 16-bit 交错立体声 PCM 缓冲原地应用静音、增益（0..200% 带防破音限幅）以及立体声转单声道。
    /// </summary>
    public static void ProcessStereo16(Span<byte> pcmBytes, RecordingAudioEdits edits)
    {
        if (edits.IsIdentity || pcmBytes.Length < 4) return;
        if (edits.IsMuted)
        {
            pcmBytes.Clear();
            return;
        }
        double gain = edits.Gain;
        int frames = pcmBytes.Length / 4;
        for (int i = 0; i < frames; i++)
        {
            int offset = i * 4;
            short left = (short)(pcmBytes[offset] | (pcmBytes[offset + 1] << 8));
            short right = (short)(pcmBytes[offset + 2] | (pcmBytes[offset + 3] << 8));
            short outL, outR;
            if (edits.ConvertToMono)
            {
                double mono = ((left + right) * 0.5) * gain;
                short clamped = (short)Math.Clamp((int)Math.Round(mono), short.MinValue, short.MaxValue);
                outL = outR = clamped;
            }
            else
            {
                outL = (short)Math.Clamp((int)Math.Round(left * gain), short.MinValue, short.MaxValue);
                outR = (short)Math.Clamp((int)Math.Round(right * gain), short.MinValue, short.MaxValue);
            }
            pcmBytes[offset] = (byte)(outL & 0xFF);
            pcmBytes[offset + 1] = (byte)((outL >> 8) & 0xFF);
            pcmBytes[offset + 2] = (byte)(outR & 0xFF);
            pcmBytes[offset + 3] = (byte)((outR >> 8) & 0xFF);
        }
    }

    /// <summary>
    /// 从原始 48kHz 16-bit 立体声 PCM 文件提取归一化峰值波形（0..1）。
    /// </summary>
    public static float[] ExtractWaveformPeaks(string? pcmPath, int bucketCount = 72)
    {
        if (string.IsNullOrWhiteSpace(pcmPath) || bucketCount <= 0 || !File.Exists(pcmPath))
            return [];
        try
        {
            using var stream = File.Open(pcmPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            long totalFrames = stream.Length / 4;
            if (totalFrames <= 0) return [];

            var peaks = new float[bucketCount];
            float maxPeak = 0.001f;
            var buffer = new byte[64 * 1024];
            long frameCursor = 0;
            int read;
            while ((read = stream.Read(buffer, 0, buffer.Length)) >= 4)
            {
                int chunkFrames = read / 4;
                int step = Math.Max(1, chunkFrames / 64);
                for (int f = 0; f < chunkFrames; f += step)
                {
                    int off = f * 4;
                    short l = (short)(buffer[off] | (buffer[off + 1] << 8));
                    short r = (short)(buffer[off + 2] | (buffer[off + 3] << 8));
                    float amp = Math.Max(Math.Abs(l), Math.Abs(r)) / 32768f;
                    int bucket = (int)Math.Clamp(((frameCursor + f) * bucketCount) / totalFrames, 0, bucketCount - 1);
                    if (amp > peaks[bucket]) peaks[bucket] = amp;
                    if (amp > maxPeak) maxPeak = amp;
                }
                frameCursor += chunkFrames;
            }
            float scale = maxPeak > 0.02f ? 1f / maxPeak : 1f;
            for (int i = 0; i < peaks.Length; i++)
                peaks[i] = Math.Clamp(peaks[i] * scale, 0.06f, 1.0f);
            return peaks;
        }
        catch
        {
            return [];
        }
    }
}
