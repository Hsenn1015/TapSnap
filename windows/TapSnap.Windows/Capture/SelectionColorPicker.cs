using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;

namespace TapSnap.Windows;

internal enum ColorCopyFormat { Hex, Rgb, Hsl, Hsv }

internal static class SelectionColorPicker
{
    public static ColorCopyFormat Next(ColorCopyFormat current) => current switch
    {
        ColorCopyFormat.Hex => ColorCopyFormat.Rgb,
        ColorCopyFormat.Rgb => ColorCopyFormat.Hsl,
        ColorCopyFormat.Hsl => ColorCopyFormat.Hsv,
        _ => ColorCopyFormat.Hex
    };

    public static string Label(ColorCopyFormat format) => format switch
    {
        ColorCopyFormat.Hex => "HEX",
        ColorCopyFormat.Rgb => "RGB",
        ColorCopyFormat.Hsl => "HSL",
        ColorCopyFormat.Hsv => "HSV",
        _ => "HEX"
    };

    public static string Format(byte r, byte g, byte b, ColorCopyFormat format) => format switch
    {
        ColorCopyFormat.Hex => $"#{r:X2}{g:X2}{b:X2}",
        ColorCopyFormat.Rgb => $"rgb({r}, {g}, {b})",
        ColorCopyFormat.Hsl => FormatHsl(r, g, b),
        ColorCopyFormat.Hsv => FormatHsv(r, g, b),
        _ => $"#{r:X2}{g:X2}{b:X2}"
    };

    private static string FormatHsl(byte r, byte g, byte b)
    {
        double rf = r / 255d, gf = g / 255d, bf = b / 255d;
        double max = Math.Max(rf, Math.Max(gf, bf));
        double min = Math.Min(rf, Math.Min(gf, bf));
        double l = (max + min) / 2d;
        double d = max - min;
        double h = 0, s = 0;
        if (d > 1e-6)
        {
            s = l > 0.5 ? d / (2d - max - min) : d / (max + min);
            if (Math.Abs(max - rf) < 1e-9) h = (gf - bf) / d + (gf < bf ? 6d : 0d);
            else if (Math.Abs(max - gf) < 1e-9) h = (bf - rf) / d + 2d;
            else h = (rf - gf) / d + 4d;
            h *= 60d;
        }
        return string.Format(CultureInfo.InvariantCulture, "hsl({0}, {1}%, {2}%)",
            (int)Math.Round(h), (int)Math.Round(s * 100d), (int)Math.Round(l * 100d));
    }

    private static string FormatHsv(byte r, byte g, byte b)
    {
        double rf = r / 255d, gf = g / 255d, bf = b / 255d;
        double max = Math.Max(rf, Math.Max(gf, bf));
        double min = Math.Min(rf, Math.Min(gf, bf));
        double d = max - min;
        double h = 0;
        double s = max > 1e-6 ? d / max : 0;
        if (d > 1e-6)
        {
            if (Math.Abs(max - rf) < 1e-9) h = (gf - bf) / d + (gf < bf ? 6d : 0d);
            else if (Math.Abs(max - gf) < 1e-9) h = (bf - rf) / d + 2d;
            else h = (rf - gf) / d + 4d;
            h *= 60d;
        }
        return string.Format(CultureInfo.InvariantCulture, "hsv({0}, {1}%, {2}%)",
            (int)Math.Round(h), (int)Math.Round(s * 100d), (int)Math.Round(max * 100d));
    }
}

internal static class SelectionSnapHierarchy
{
    public static IReadOnlyList<Rectangle> Build(IEnumerable<Rectangle> nestedCandidates, Rectangle monitor, Rectangle desktop)
    {
        var list = new List<Rectangle>();
        foreach (var raw in nestedCandidates)
        {
            var clipped = Rectangle.Intersect(desktop, raw);
            if (clipped.Width < 8 || clipped.Height < 8)
                continue;
            if (!list.Any(existing => NearEqual(existing, clipped)))
                list.Add(clipped);
        }
        list.Sort((a, b) => ((long)a.Width * a.Height).CompareTo((long)b.Width * b.Height));
        if (monitor.Width >= 8 && monitor.Height >= 8 && !list.Any(existing => NearEqual(existing, monitor)))
            list.Add(monitor);
        return list;
    }

    public static int Step(int currentIndex, int count, int wheelDelta)
    {
        if (count <= 0) return -1;
        int clamped = Math.Clamp(currentIndex, 0, count - 1);
        if (wheelDelta > 0) return Math.Min(count - 1, clamped + 1);
        if (wheelDelta < 0) return Math.Max(0, clamped - 1);
        return clamped;
    }

    private static bool NearEqual(Rectangle a, Rectangle b) =>
        Math.Abs(a.Left - b.Left) <= 4 &&
        Math.Abs(a.Top - b.Top) <= 4 &&
        Math.Abs(a.Right - b.Right) <= 4 &&
        Math.Abs(a.Bottom - b.Bottom) <= 4;
}

internal enum AppSnapshotTriggerKind { Off, DoubleCtrl, DoubleAlt, DoubleShift, CustomShortcut }
internal enum AppSnapshotOutputKind { Copy, Pin, Edit, Save }

internal static class AppSnapshotCatalog
{
    public static readonly (AppSnapshotTriggerKind Kind, string Title)[] Triggers =
    [
        (AppSnapshotTriggerKind.DoubleCtrl, "双击 Ctrl"),
        (AppSnapshotTriggerKind.DoubleAlt, "双击 Alt"),
        (AppSnapshotTriggerKind.DoubleShift, "双击 Shift"),
        (AppSnapshotTriggerKind.CustomShortcut, "自定义快捷键"),
        (AppSnapshotTriggerKind.Off, "关闭")
    ];

    public static readonly (AppSnapshotOutputKind Kind, string Title)[] Outputs =
    [
        (AppSnapshotOutputKind.Copy, "复制到剪贴板"),
        (AppSnapshotOutputKind.Pin, "贴图到桌面"),
        (AppSnapshotOutputKind.Edit, "打开编辑器"),
        (AppSnapshotOutputKind.Save, "保存到默认目录")
    ];

    public static AppSnapshotTriggerKind ParseTrigger(string? raw) =>
        Enum.TryParse<AppSnapshotTriggerKind>(raw, true, out var kind) ? kind : AppSnapshotTriggerKind.DoubleCtrl;

    public static AppSnapshotOutputKind ParseOutput(string? raw) =>
        Enum.TryParse<AppSnapshotOutputKind>(raw, true, out var kind) ? kind : AppSnapshotOutputKind.Copy;

    public static string TriggerTitle(AppSnapshotTriggerKind kind) =>
        Triggers.FirstOrDefault(x => x.Kind == kind).Title ?? "双击 Ctrl";

    public static string OutputTitle(AppSnapshotOutputKind kind) =>
        Outputs.FirstOrDefault(x => x.Kind == kind).Title ?? "复制到剪贴板";
}

internal sealed class DoubleTapDetector
{
    public const long MaxPressDurationMs = 320;
    public const long MaxTapIntervalMs = 400;

    private AppSnapshotTriggerKind target;
    private bool isDown;
    private bool cleanPress;
    private long pressDownMs;
    private long lastTapUpMs = long.MinValue;

    public DoubleTapDetector(AppSnapshotTriggerKind target = AppSnapshotTriggerKind.DoubleCtrl)
    {
        this.target = target;
    }

    public AppSnapshotTriggerKind Target
    {
        get => target;
        set
        {
            if (target == value) return;
            target = value;
            Reset();
        }
    }

    public void Reset()
    {
        isDown = false;
        cleanPress = false;
        pressDownMs = 0;
        lastTapUpMs = long.MinValue;
    }

    /// <summary>
    /// Feeds a low-level keyboard event (Windows VK code). Returns true when a clean double-tap completes.
    /// </summary>
    public bool Feed(uint vkCode, bool isKeyUp, long timestampMs, bool otherModifiersHeld)
    {
        if (target is AppSnapshotTriggerKind.Off or AppSnapshotTriggerKind.CustomShortcut)
            return false;

        if (!MatchesTarget(vkCode, target))
        {
            if (!isKeyUp)
            {
                cleanPress = false;
                lastTapUpMs = long.MinValue;
            }
            return false;
        }

        if (!isKeyUp)
        {
            if (isDown) return false; // Ignore key autorepeat while held.
            isDown = true;
            if (otherModifiersHeld)
            {
                cleanPress = false;
                lastTapUpMs = long.MinValue;
            }
            else
            {
                cleanPress = true;
                pressDownMs = timestampMs;
            }
            return false;
        }

        // Key up of target modifier
        if (!isDown) return false;
        isDown = false;
        bool wasClean = cleanPress && !otherModifiersHeld &&
            timestampMs >= pressDownMs && (timestampMs - pressDownMs) <= MaxPressDurationMs;
        cleanPress = false;

        if (!wasClean)
        {
            lastTapUpMs = long.MinValue;
            return false;
        }

        if (lastTapUpMs != long.MinValue && timestampMs >= lastTapUpMs && (timestampMs - lastTapUpMs) <= MaxTapIntervalMs)
        {
            lastTapUpMs = long.MinValue;
            return true;
        }

        lastTapUpMs = timestampMs;
        return false;
    }

    public static bool MatchesTarget(uint vkCode, AppSnapshotTriggerKind kind) => kind switch
    {
        AppSnapshotTriggerKind.DoubleCtrl => vkCode is 0xA2 or 0xA3 or 0x11,
        AppSnapshotTriggerKind.DoubleAlt => vkCode is 0xA4 or 0xA5 or 0x12,
        AppSnapshotTriggerKind.DoubleShift => vkCode is 0xA0 or 0xA1 or 0x10,
        _ => false
    };
}
