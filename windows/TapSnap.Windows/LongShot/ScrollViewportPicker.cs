using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using PixelRect = System.Drawing.Rectangle;
using WinButton = System.Windows.Controls.Button;
using WinImage = System.Windows.Controls.Image;
using PixelPoint = System.Drawing.Point;
using WinShape = System.Windows.Shapes.Rectangle;

namespace TapSnap.Windows;

internal sealed class ScrollViewportPicker : Window
{
    private readonly Canvas canvas = new() { Cursor = Cursors.Cross };
    private readonly WinShape selectionBox = new()
    {
        Stroke = Brushes.MediumPurple,
        StrokeThickness = 2,
        Fill = new SolidColorBrush(Color.FromArgb(48, 130, 96, 222)),
        Visibility = Visibility.Collapsed,
        IsHitTestVisible = false
    };
    private readonly WinButton apply = new() { Content = "确认滚动区域", IsDefault = true, IsEnabled = false, Padding = new Thickness(10, 4, 10, 4) };
    private readonly bool horizontal;
    private readonly PixelRect placement;
    private PixelPoint? anchor;
    private bool rightClickCancel;

    public PixelRect? Selection { get; private set; }

    public ScrollViewportPicker(BitmapSource source, PixelRect placement, string style, bool horizontal = false)
    {
        this.horizontal = horizontal;
        this.placement = placement;
        Title = "选择会滚动的部分";
        WindowStartupLocation = WindowStartupLocation.Manual;
        WindowStyle = WindowStyle.None;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        ShowInTaskbar = false;
        SizeToContent = SizeToContent.Manual;
        SourceInitialized += (_, _) => Desktop.Place(this, placement);
        Loaded += (_, _) => Desktop.Place(this, placement);
        DpiChanged += (_, _) => Dispatcher.InvokeAsync(() => { if (IsLoaded) Desktop.Place(this, placement); });
        var image = new WinImage { Source = source, Stretch = Stretch.Fill, IsHitTestVisible = false };
        var outline = new SelectionBorder(style);
        SizeChanged += (_, _) =>
        {
            image.Width = outline.Width = ActualWidth;
            image.Height = outline.Height = ActualHeight;
        };
        canvas.ClipToBounds = true;
        canvas.Background = Brushes.White;
        canvas.Children.Add(image);
        var scrim = new WinShape { Fill = new SolidColorBrush(Color.FromArgb(68, 12, 16, 24)), IsHitTestVisible = false };
        canvas.Children.Add(scrim);
        canvas.Children.Add(selectionBox);
        canvas.Children.Add(outline);
        SizeChanged += (_, _) =>
        {
            scrim.Width = ActualWidth;
            scrim.Height = ActualHeight;
        };
        canvas.MouseLeftButtonDown += (_, e) =>
        {
            if (canvas.CaptureMouse())
            {
                anchor = Desktop.Cursor;
                UpdateSelection(anchor.Value);
            }
        };
        canvas.MouseMove += (_, e) =>
        {
            if (anchor.HasValue)
                UpdateSelection(Desktop.Cursor);
        };
        canvas.MouseLeftButtonUp += (_, e) =>
        {
            if (!anchor.HasValue)
                return;
            UpdateSelection(Desktop.Cursor);
            anchor = null;
            canvas.ReleaseMouseCapture();
        };
        canvas.LostMouseCapture += (_, _) => anchor = null;

        var controls = new WrapPanel { Cursor = Cursors.Arrow, HorizontalAlignment = HorizontalAlignment.Center };
        var hint = new TextBlock { Text = "框选会滚动的正文", Foreground = Brushes.White,
            Margin = new Thickness(8, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
        var cancel = RecordingWindow.Button("取消 Esc", Close);
        apply.Click += (_, _) => { if (Selection.HasValue) DialogResult = true; };
        controls.Children.Add(hint);
        controls.Children.Add(cancel);
        controls.Children.Add(apply);
        controls.MouseLeftButtonDown += (_, e) => e.Handled = true;
        var footer = new Border { Background = SelectionBorder.BrushFor(0x151720, .92), Padding = new Thickness(6),
            CornerRadius = new CornerRadius(8), Child = controls, HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(8) };
        // Keep the controls on a physical screen when the rectangle includes a desktop gap.
        var visible = PixelRect.Intersect(placement, System.Windows.Forms.Screen.FromRectangle(placement).WorkingArea);
        if (visible.Width < 1 || visible.Height < 1) visible = placement;
        SizeChanged += (_, _) =>
        {
            double sx = ActualWidth / placement.Width, sy = ActualHeight / placement.Height;
            double visibleWidth = visible.Width * sx;
            hint.Visibility = visibleWidth >= 270 ? Visibility.Visible : Visibility.Collapsed;
            double pad = visibleWidth >= 190 ? 8 : 1;
            footer.Margin = new Thickness((visible.Left - placement.Left) * sx + pad, pad,
                (placement.Right - visible.Right) * sx + pad, (placement.Bottom - visible.Bottom) * sy + pad);
            footer.Padding = new Thickness(visibleWidth >= 190 ? 6 : 1);
        };
        var layout = new Grid();
        layout.Children.Add(canvas);
        layout.Children.Add(footer);
        Content = layout;
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape) { e.Handled = true; Close(); }
            if (e.Key == Key.Enter && Selection.HasValue) { e.Handled = true; DialogResult = true; }
        };
        PreviewMouseRightButtonDown += (_, e) => { rightClickCancel = true; e.Handled = true; };
        PreviewMouseRightButtonUp += (_, e) =>
        {
            if (!rightClickCancel) return;
            rightClickCancel = false;
            e.Handled = true;
            if (canvas.IsMouseCaptured) { anchor = null; canvas.ReleaseMouseCapture(); }
            Close();
        };
        SelectionChanged += area => outline.Update(SelectionBorder.Outline(area,
            new Rect(0, 0, canvas.ActualWidth, canvas.ActualHeight)), false);
    }

    private event Action<Rect>? SelectionChanged;

    private void UpdateSelection(PixelPoint cursor)
    {
        if (anchor is not { } start)
            return;
        var pixels = LongShotDisplayLayout.Viewport(placement, start, cursor);
        double sx = canvas.ActualWidth / placement.Width, sy = canvas.ActualHeight / placement.Height;
        var area = new Rect(pixels.X * sx, pixels.Y * sy, pixels.Width * sx, pixels.Height * sy);
        Canvas.SetLeft(selectionBox, area.Left);
        Canvas.SetTop(selectionBox, area.Top);
        selectionBox.Width = area.Width;
        selectionBox.Height = area.Height;
        selectionBox.Visibility = Visibility.Visible;

        Selection = ScrollStitcher.FitsViewport(pixels.Width, pixels.Height, horizontal) ? pixels : null;
        apply.IsEnabled = Selection.HasValue;
        SelectionChanged?.Invoke(area);
    }
}
