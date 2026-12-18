using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using Forms = System.Windows.Forms;
using Point = System.Drawing.Point;
using Rectangle = System.Drawing.Rectangle;

namespace TapSnap.Windows;

internal static class Desktop
{
    public static Rectangle CursorMonitor => Forms.Screen.FromPoint(Forms.Cursor.Position).Bounds;
    public static Point Cursor => Forms.Cursor.Position;

    public static IReadOnlyList<(string Name, Rectangle Bounds)> Monitors()
    {
        var monitors = new List<(string, Rectangle)>();
        foreach (var screen in Forms.Screen.AllScreens)
            monitors.Add((screen.DeviceName, screen.Bounds));
        return monitors;
    }

    public static BitmapSource Capture(Rectangle region)
    {
        if (region.Width <= 0 || region.Height <= 0)
            throw new ArgumentException("截图区域为空。", nameof(region));

        using var bitmap = new Bitmap(region.Width, region.Height, PixelFormat.Format32bppRgb);
        var sourceDc = GetDC(IntPtr.Zero);
        if (sourceDc == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try
        {
            using var graphics = Graphics.FromImage(bitmap);
            var destinationDc = graphics.GetHdc();
            try
            {
                if (!BitBlt(destinationDc, 0, 0, region.Width, region.Height, sourceDc, region.X, region.Y, 0x40CC0020))
                    throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            finally { graphics.ReleaseHdc(destinationDc); }
        }
        finally { ReleaseDC(IntPtr.Zero, sourceDc); }
        var data = bitmap.LockBits(new Rectangle(Point.Empty, bitmap.Size), ImageLockMode.ReadOnly, bitmap.PixelFormat);
        try
        {
            double dpi = 96d * ScaleForMonitor(region);
            var source = BitmapSource.Create(region.Width, region.Height, dpi, dpi,
                System.Windows.Media.PixelFormats.Bgr32, null, data.Scan0, data.Stride * data.Height, data.Stride);
            source.Freeze();
            return source;
        }
        finally { bitmap.UnlockBits(data); }
    }

    public static BitmapSource CaptureWithoutWindow(Rectangle region, Window window)
    {
        var handle = new WindowInteropHelper(window).Handle;
        bool restore = ShowWindow(handle, 0);
        try
        {
            Flush();
            return Capture(region);
        }
        finally
        {
            if (restore) ShowWindow(handle, 4); // SW_SHOWNOACTIVATE
        }
    }

    public static BitmapSource CaptureDesktop(Rectangle region, bool hideDesktopIcons, bool includePins = false) =>
        CaptureDesktop([region], hideDesktopIcons, includePins)[0];

    public static BitmapSource[] CaptureDesktop(IReadOnlyList<Rectangle> regions, bool hideDesktopIcons, bool includePins = false)
    {
        IntPtr icons = IntPtr.Zero;
        if (hideDesktopIcons)
        {
            for (var window = GetTopWindow(IntPtr.Zero); window != IntPtr.Zero; window = GetWindow(window, 2))
            {
                var view = FindWindowExW(window, IntPtr.Zero, "SHELLDLL_DefView", null);
                if (view == IntPtr.Zero) continue;
                var list = FindWindowExW(view, IntPtr.Zero, "SysListView32", null);
                if (list == IntPtr.Zero || !IsWindowVisible(list)) continue;
                icons = list;
                ShowWindow(icons, 0);
                Flush();
                break;
            }
        }
        // Only expose visible pins for this desktop snapshot. Recording and other
        // floating windows keep their normal protection.
        var changedPins = new List<(IntPtr Handle, uint Affinity)>();
        var hiddenPins = new List<IntPtr>();
        try
        {
            if (!AllowSelfCapture && Application.Current is { } app)
            {
                foreach (Window window in app.Windows)
                {
                    if (window is not PinWindow || !window.IsVisible) continue;
                    IntPtr handle = new WindowInteropHelper(window).Handle;
                    bool hasAffinity = GetWindowDisplayAffinity(handle, out uint affinity);
                    if (includePins && (!hasAffinity || affinity != 0) && SetWindowDisplayAffinity(handle, 0))
                        changedPins.Add((handle, hasAffinity ? affinity : 0x11u));
                    // Some Windows compositors reject display affinity on layered
                    // windows. Hide just those pins while taking an excluded snapshot.
                    else if (!includePins && (!hasAffinity || affinity != 0x11u) && ShowWindow(handle, 0))
                        hiddenPins.Add(handle);
                }
                if (changedPins.Count != 0 || hiddenPins.Count != 0) Flush();
            }
            var frames = new BitmapSource[regions.Count];
            for (int i = 0; i < regions.Count; i++) frames[i] = Capture(regions[i]);
            return frames;
        }
        finally
        {
            foreach (var (handle, affinity) in changedPins) SetWindowDisplayAffinity(handle, affinity);
            foreach (var handle in hiddenPins) ShowWindow(handle, 8);
            if (icons != IntPtr.Zero) ShowWindow(icons, 8);
            if (changedPins.Count != 0 || hiddenPins.Count != 0) Flush();
        }
    }

    public static BitmapSource CaptureWindow(IntPtr window, Rectangle bounds)
    {
        var requested = WindowBounds(window, 0) ?? bounds;
        if (!requested.Contains(bounds)) return Capture(bounds);
        using var bitmap = new Bitmap(requested.Width, requested.Height, PixelFormat.Format32bppRgb);
        using (var graphics = Graphics.FromImage(bitmap))
        {
            IntPtr dc = graphics.GetHdc();
            bool printed;
            try { printed = PrintWindow(window, dc, 2); }
            finally { graphics.ReleaseHdc(dc); }
            if (!printed) return Capture(bounds);
        }
        using var stream = new MemoryStream();
        using var cropped = requested == bounds ? null : bitmap.Clone(
            new Rectangle(bounds.X - requested.X, bounds.Y - requested.Y, bounds.Width, bounds.Height),
            bitmap.PixelFormat);
        (cropped ?? bitmap).Save(stream, ImageFormat.Png);
        stream.Position = 0;
        var image = BitmapFrame.Create(stream, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);
        image.Freeze();
        return image;
    }

    public static IReadOnlyList<(IntPtr Handle, Rectangle Bounds)> VisibleWindows(IntPtr excluded)
    {
        var list = new List<(IntPtr, Rectangle)>();
        for (IntPtr window = GetTopWindow(IntPtr.Zero); window != IntPtr.Zero; window = GetWindow(window, 2))
        {
            if (window == excluded || !IsWindowVisible(window) || IsIconic(window) ||
                (GetWindowLongW(window, -20) & 0x20) != 0 ||
                DwmGetWindowAttribute(window, 14, out int cloaked, 4) == 0 && cloaked != 0 ||
                GetWindowThreadProcessId(window, out uint pid) == 0 || pid == Environment.ProcessId)
                continue;
            var bounds = WindowBounds(window, 9);
            if (bounds is { Width: > 2, Height: > 2 } rect)
                list.Add((window, rect));
        }
        return list;
    }

    public static (IntPtr Handle, Rectangle Bounds)? WindowUnder(Point point, IntPtr excluded)
    {
        foreach (var entry in VisibleWindows(excluded))
            if (entry.Bounds.Contains(point))
                return entry;
        return null;
    }

    public static (IntPtr Handle, Rectangle Bounds, string? AppName)? ForegroundWindow()
    {
        IntPtr window = GetForegroundWindow();
        if (window == IntPtr.Zero || !IsWindowVisible(window) || IsIconic(window) ||
            GetWindowThreadProcessId(window, out uint pid) == 0 || pid == Environment.ProcessId)
            return null;
        if (DwmGetWindowAttribute(window, 14, out int cloaked, 4) == 0 && cloaked != 0)
            return null;
        var bounds = WindowBounds(window, 9);
        if (bounds is not { Width: > 2, Height: > 2 } rect)
            return null;
        string? appName = null;
        try
        {
            using var process = System.Diagnostics.Process.GetProcessById((int)pid);
            if (!string.IsNullOrWhiteSpace(process.ProcessName))
                appName = process.ProcessName;
        }
        catch { }
        return (window, rect, appName);
    }

    public static System.Drawing.Size GetWindowChromePixels(Window window)
    {
        IntPtr handle = new WindowInteropHelper(window).Handle;
        if (handle != IntPtr.Zero && GetWindowRect(handle, out var outer) && GetClientRect(handle, out var client))
        {
            int chromeW = Math.Max(0, (outer.Right - outer.Left) - (client.Right - client.Left));
            int chromeH = Math.Max(0, (outer.Bottom - outer.Top) - (client.Bottom - client.Top));
            return new System.Drawing.Size(chromeW, chromeH);
        }
        return System.Drawing.Size.Empty;
    }

    private static Rectangle? WindowBounds(IntPtr window, int attribute)
    {
        NativeRect bounds;
        if (attribute != 0 && DwmGetWindowAttribute(window, attribute, out bounds, 16) == 0 ||
            GetWindowRect(window, out bounds))
            return Rectangle.FromLTRB(bounds.Left, bounds.Top, bounds.Right, bounds.Bottom);
        return null;
    }

    public static void Place(Window window, Rectangle bounds, bool keepSize = false, bool raiseTopmost = false)
    {
        IntPtr handle = new WindowInteropHelper(window).EnsureHandle();
        if (!SetWindowPos(handle, raiseTopmost ? new IntPtr(-1) : IntPtr.Zero, bounds.X, bounds.Y, bounds.Width, bounds.Height,
                          0x0010 | (raiseTopmost ? 0 : 0x0004u) | (keepSize ? 0x0001u : 0)))
            throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    /// <summary>将窗口提到普通窗口 Z-order 最顶层并激活，避免被已有编辑器窗口或刚关闭的选区覆盖层抢走层级。</summary>
    public static void BringToFront(Window window)
    {
        if (!window.IsVisible) return;
        if (window.WindowState == WindowState.Minimized) window.WindowState = WindowState.Normal;
        IntPtr handle = new WindowInteropHelper(window).EnsureHandle();
        const uint flags = 0x0001 | 0x0002; // SWP_NOSIZE | SWP_NOMOVE
        if (window.Topmost)
        {
            SetWindowPos(handle, new IntPtr(-1), 0, 0, 0, 0, flags);
        }
        else
        {
            SetWindowPos(handle, new IntPtr(-1), 0, 0, 0, 0, flags); // HWND_TOPMOST
            SetWindowPos(handle, new IntPtr(-2), 0, 0, 0, 0, flags); // HWND_NOTOPMOST（稳居普通窗口最顶层）
        }
        SetForegroundWindow(handle);
        window.Activate();
    }

    public static double ScaleForMonitor(Rectangle bounds)
    {
        var monitor = MonitorFromPoint(new Point(bounds.X + 1, bounds.Y + 1), 2);
        return GetDpiForMonitor(monitor, 0, out uint x, out _) == 0 ? x / 96d : 1;
    }

    public static bool TryWindowBounds(Window window, out Rectangle bounds)
    {
        var result = WindowBounds(new WindowInteropHelper(window).Handle, 0);
        bounds = result.GetValueOrDefault();
        return result.HasValue;
    }

    [DllImport("user32.dll")] private static extern IntPtr MonitorFromPoint(Point point, uint flags);
    [DllImport("shcore.dll")] private static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint x, out uint y);

    public static bool AllowSelfCapture { get; set; }

    public static bool Exclude(Window window)
        => SetWindowDisplayAffinity(new WindowInteropHelper(window).EnsureHandle(), AllowSelfCapture ? 0u : 0x11u);

    public static void ApplyCaptureVisibility(Window window) => _ = Exclude(window);

    public static void RefreshCaptureVisibility(Application app)
    {
        foreach (Window window in app.Windows)
        {
            if (!window.IsLoaded) continue;
            // 正在录屏的控制条和选区虚线框始终保持不可录，避免录进自己的演示视频里；其余 TapSnap 窗口按演示模式实时刷新。
            if (window is RecordingWindow or LongShotWindow || Equals(window.Tag, "RecordingHud"))
                continue;
            _ = Exclude(window);
        }
        Flush();
    }

    public static void RemoveFromCapture(Window window)
        => SetWindowDisplayAffinity(new WindowInteropHelper(window).EnsureHandle(), 0);

    public static string? ForegroundAppName()
    {
        try
        {
            IntPtr window = GetForegroundWindow();
            if (window == IntPtr.Zero || GetWindowThreadProcessId(window, out uint pid) == 0 || pid == Environment.ProcessId)
                return null;
            using var process = System.Diagnostics.Process.GetProcessById((int)pid);
            string name = process.ProcessName;
            return string.IsNullOrWhiteSpace(name) ? null : name;
        }
        catch { return null; }
    }

    public static void Flush() => DwmFlush();

    public static bool ExcludeFromCapture(Window window) =>
        OperatingSystem.IsWindowsVersionAtLeast(10, 0, 19041) &&
        SetWindowDisplayAffinity(new WindowInteropHelper(window).EnsureHandle(), 0x11u);

    public static bool IsExcludedFromCapture(IntPtr handle) =>
        GetWindowDisplayAffinity(handle, out uint affinity) && affinity == 0x11u;

    public static void DisableTransitions(Window window)
    {
        IntPtr handle = new WindowInteropHelper(window).EnsureHandle();
        int disable = 1;
        _ = DwmSetWindowAttribute(handle, 3, ref disable, sizeof(int));
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRect { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll", SetLastError = true)] private static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr window, IntPtr dc);
    [DllImport("gdi32.dll", SetLastError = true)]
    private static extern bool BitBlt(IntPtr destination, int x, int y, int width, int height,
        IntPtr source, int sourceX, int sourceY, uint rasterOperation);

    [DllImport("user32.dll", SetLastError = true)]
    private static extern bool SetWindowPos(IntPtr window, IntPtr relative, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")]
    private static extern bool SetWindowDisplayAffinity(IntPtr window, uint affinity);
    [DllImport("user32.dll")]
    private static extern bool GetWindowDisplayAffinity(IntPtr window, out uint affinity);
    [DllImport("dwmapi.dll")]
    private static extern int DwmFlush();
    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out NativeRect result, int size);
    [DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int result, int size);
    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr window, int attribute, ref int value, int size);
    [DllImport("user32.dll")]
    private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")]
    private static extern IntPtr GetTopWindow(IntPtr window);
    [DllImport("user32.dll")]
    private static extern IntPtr GetWindow(IntPtr window, uint command);
    [DllImport("user32.dll")]
    private static extern bool GetWindowRect(IntPtr window, out NativeRect rect);
    [DllImport("user32.dll")]
    private static extern bool GetClientRect(IntPtr window, out NativeRect rect);
    [DllImport("user32.dll")]
    private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")]
    private static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")]
    private static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr window, out uint id);
    [DllImport("user32.dll")]
    private static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string className, string? title);
    [DllImport("user32.dll")]
    private static extern bool ShowWindow(IntPtr window, int command);
}
