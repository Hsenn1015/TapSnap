using System;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using PixelRect = System.Drawing.Rectangle;

namespace TapSnap.Windows;

/// Click-through perimeter frame drawn strictly outside the LongShot capture region so the user
/// always sees what is being captured without blocking input or entering GDI BitBlt frames.
internal sealed class LongShotFrameOverlay : Window
{
    private readonly PixelRect outerBounds;
    private readonly Border frameBorder;

    public LongShotFrameOverlay(PixelRect selection)
    {
        double scale = System.Windows.Forms.Screen.AllScreens.Where(screen => screen.Bounds.IntersectsWith(selection))
            .Select(screen => Desktop.ScaleForMonitor(screen.Bounds)).DefaultIfEmpty(1).Max();
        int pad = Math.Max(6, (int)Math.Ceiling(6 * scale));
        outerBounds = new PixelRect(
            selection.X - pad,
            selection.Y - pad,
            selection.Width + pad * 2,
            selection.Height + pad * 2);

        Title = "TapSnap 长截图选区框";
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ResizeMode = ResizeMode.NoResize;
        Topmost = true;
        ShowInTaskbar = false;
        ShowActivated = false;
        IsHitTestVisible = false;
        Focusable = false;
        WindowStartupLocation = WindowStartupLocation.Manual;
        UseLayoutRounding = true;

        frameBorder = new Border
        {
            BorderThickness = new Thickness(2.5),
            CornerRadius = new CornerRadius(4),
            Margin = new Thickness(1),
            Background = Brushes.Transparent,
            BorderBrush = SnapTheme.Brush(0x0a84ffu, 225),
            IsHitTestVisible = false
        };
        Content = frameBorder;

        SourceInitialized += (_, _) =>
        {
            var hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd != IntPtr.Zero)
            {
                int exStyle = GetWindowLongW(hwnd, -20);
                // WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                SetWindowLongW(hwnd, -20, exStyle | 0x20 | 0x80 | 0x08000000);
            }
            Desktop.Place(this, outerBounds, keepSize: false, raiseTopmost: true);
        };
        Loaded += (_, _) => Desktop.Place(this, outerBounds, keepSize: false, raiseTopmost: true);
        DpiChanged += (_, _) => Dispatcher.InvokeAsync(() =>
        {
            if (IsLoaded) Desktop.Place(this, outerBounds, raiseTopmost: true);
        });
    }

    public void SetState(bool autoScrolling, bool warning)
    {
        uint rgb = warning ? 0xf59e0bu : autoScrolling ? 0x10b981u : 0x0a84ffu;
        frameBorder.BorderBrush = SnapTheme.Brush(rgb, 230);
    }

    [DllImport("user32.dll")]
    private static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")]
    private static extern int SetWindowLongW(IntPtr window, int index, int value);
}
