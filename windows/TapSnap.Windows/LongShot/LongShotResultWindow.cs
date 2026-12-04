using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace TapSnap.Windows;

/// Dedicated LongShot result preview window aligned with macOS LongShotPreviewPanel:
/// scroll-axis preview, edge trimming, and one-click Copy/Save/Pin/Edit.
internal sealed class LongShotResultWindow : Window
{
    private const int MaxTileEdge = 2048;

    private readonly BitmapSource original;
    private readonly bool horizontal;
    private int Length(BitmapSource source) => horizontal ? source.PixelWidth : source.PixelHeight;
    private string EndEdge => horizontal ? "右侧" : "底部";
    private readonly Action<BitmapSource> onCopy;
    private readonly Func<BitmapSource, bool> onSave;
    private readonly Action<BitmapSource> onPin;
    private readonly Action<BitmapSource> onEdit;

    private readonly ScrollViewer scroll = new()
    {
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled
    };
    private readonly Grid canvasGrid = new() { HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top };
    private readonly Grid imageTiles = new() { VerticalAlignment = VerticalAlignment.Top };
    private readonly Rectangle topMask = new() { Fill = SnapTheme.Brush(0x0b0d14u, 150), VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
    private readonly Border topCutLine = new() { Height = 2, VerticalAlignment = VerticalAlignment.Top, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
    private readonly Rectangle bottomMask = new() { Fill = SnapTheme.Brush(0x0b0d14u, 150), VerticalAlignment = VerticalAlignment.Bottom, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
    private readonly Border bottomCutLine = new() { Height = 2, VerticalAlignment = VerticalAlignment.Bottom, Visibility = Visibility.Collapsed, IsHitTestVisible = false };

    private readonly TextBlock dimensionLabel = new() { FontSize = 12, VerticalAlignment = VerticalAlignment.Center };
    private readonly Border trimPanel;
    private readonly Slider topSlider;
    private readonly Slider bottomSlider;
    private readonly TextBlock topReadout = new() { FontSize = 11.5, MinWidth = 42, TextAlignment = TextAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock bottomReadout = new() { FontSize = 11.5, MinWidth = 42, TextAlignment = TextAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock trimFeedback = new() { FontSize = 11.5, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 0, 0), Visibility = Visibility.Collapsed };
    private readonly Button trimToggle;
    private readonly Button trimBlankButton;
    private readonly Button resetTrim;
    private readonly Button copyButton;
    private DispatcherTimer? trimFeedbackTimer;
    private double topFraction;
    private double bottomFraction;
    private double? bottomFractionBeforeTrim;
    private bool updatingBottomTrim;
    private bool trimVisible;

    public LongShotResultWindow(
        BitmapSource image,
        Action<BitmapSource> onCopy,
        Func<BitmapSource, bool> onSave,
        Action<BitmapSource> onPin,
        Action<BitmapSource> onEdit,
        bool horizontal = false, System.Drawing.Rectangle? sourceRegion = null)
    {
        this.horizontal = horizontal;
        if (horizontal)
        {
            scroll.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
            scroll.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto;
            topMask.HorizontalAlignment = topCutLine.HorizontalAlignment = HorizontalAlignment.Left;
            bottomMask.HorizontalAlignment = bottomCutLine.HorizontalAlignment = HorizontalAlignment.Right;
            topCutLine.Width = bottomCutLine.Width = 2;
        }
        original = image;
        this.onCopy = onCopy;
        this.onSave = onSave;
        this.onPin = onPin;
        this.onEdit = onEdit;

        Title = "TapSnap · 长截图预览";
        Width = 740;
        Height = 700;
        MinWidth = 520;
        MinHeight = 420;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        if (sourceRegion is { } region && !System.Windows.Forms.Screen.FromRectangle(region).Bounds.Contains(region))
        {
            var screen = System.Windows.Forms.Screen.FromRectangle(region);
            var work = screen.WorkingArea;
            double dpi = Desktop.ScaleForMonitor(screen.Bounds);
            Width = Math.Min(Width, work.Width / dpi);
            Height = Math.Min(Height, work.Height / dpi);
            MinWidth = Math.Min(MinWidth, Width);
            MinHeight = Math.Min(MinHeight, Height);
            var size = new System.Drawing.Size((int)Math.Round(Width * dpi), (int)Math.Round(Height * dpi));
            var frame = new System.Drawing.Rectangle(work.Left + (work.Width - size.Width) / 2,
                work.Top + (work.Height - size.Height) / 2, size.Width, size.Height);
            WindowStartupLocation = WindowStartupLocation.Manual;
            SourceInitialized += (_, _) => Desktop.Place(this, frame);
            Loaded += (_, _) => Desktop.Place(this, frame);
        }
        UseLayoutRounding = true;
        SetResourceReference(BackgroundProperty, "Snap.SettingsCanvas");
        SnapTheme.StyleWindow(this);

        topCutLine.SetResourceReference(Border.BackgroundProperty, "Snap.Accent");
        bottomCutLine.SetResourceReference(Border.BackgroundProperty, "Snap.Accent");
        dimensionLabel.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        topReadout.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        bottomReadout.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        trimFeedback.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");

        var root = new DockPanel { Margin = new Thickness(16, 14, 16, 14) };

        // Top bar
        var topBar = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
        var titleBlock = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        titleBlock.Children.Add(new TextBlock
        {
            Text = "长截图预览",
            FontSize = 15,
            FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 10, 0)
        });
        titleBlock.Children.Add(dimensionLabel);

        var topActions = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        resetTrim = MakeButton("重置裁切", ResetTrim);
        resetTrim.Visibility = Visibility.Collapsed;
        resetTrim.Margin = new Thickness(0, 0, 8, 0);
        trimToggle = MakeButton("首尾裁切", ToggleTrim);
        topActions.Children.Add(resetTrim);
        topActions.Children.Add(trimToggle);
        DockPanel.SetDock(topActions, Dock.Right);
        topBar.Children.Add(topActions);
        topBar.Children.Add(titleBlock);
        DockPanel.SetDock(topBar, Dock.Top);
        root.Children.Add(topBar);

        // Collapsible edge trim controls
        trimBlankButton = MakeButton($"去除{EndEdge}留白", TrimBottomMargin);
        topSlider = new Slider { Minimum = 0, Maximum = 45, Value = 0, TickFrequency = 0.1, SmallChange = 0.5, LargeChange = 5, IsSnapToTickEnabled = false, IsMoveToPointEnabled = true, Width = 140, VerticalAlignment = VerticalAlignment.Center };
        bottomSlider = new Slider { Minimum = 0, Maximum = 45, Value = 0, TickFrequency = 0.1, SmallChange = 0.5, LargeChange = 5, IsSnapToTickEnabled = false, IsMoveToPointEnabled = true, Width = 140, VerticalAlignment = VerticalAlignment.Center };
        topSlider.ValueChanged += (_, _) =>
        {
            topFraction = topSlider.Value / 100.0;
            bottomSlider.Maximum = MaxBottomPercent();
            bottomFractionBeforeTrim = null;
            trimBlankButton.Content = $"去除{EndEdge}留白";
            HideTrimFeedback();
            UpdateTrimVisuals();
        };
        bottomSlider.Maximum = MaxBottomPercent();
        bottomSlider.ValueChanged += (_, _) =>
        {
            bottomFraction = bottomSlider.Value / 100.0;
            if (!updatingBottomTrim)
            {
                bottomFractionBeforeTrim = null;
                trimBlankButton.Content = $"去除{EndEdge}留白";
                HideTrimFeedback();
            }
            UpdateTrimVisuals();
        };
        var trimRow = new WrapPanel { VerticalAlignment = VerticalAlignment.Center };
        trimRow.Children.Add(MakeTrimGroup(horizontal ? "去左侧" : "去顶部", topSlider, topReadout));
        trimRow.Children.Add(MakeTrimGroup(horizontal ? "去右侧" : "去底部", bottomSlider, bottomReadout));
        trimRow.Children.Add(trimBlankButton);
        trimRow.Children.Add(trimFeedback);
        trimPanel = new Border
        {
            Child = trimRow,
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(12, 8, 12, 8),
            Margin = new Thickness(0, 0, 0, 10),
            Visibility = Visibility.Collapsed
        };
        trimPanel.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
        trimPanel.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
        DockPanel.SetDock(trimPanel, Dock.Top);
        root.Children.Add(trimPanel);

        // Bottom action bar
        var actionBar = new DockPanel { Margin = new Thickness(0, 12, 0, 0) };
        var leftButtons = new StackPanel { Orientation = Orientation.Horizontal };
        leftButtons.Children.Add(MakeButton("关闭", Close, marginRight: 8));
        leftButtons.Children.Add(MakeButton("标注编辑", () =>
        {
            var cropped = CroppedImage();
            Close();
            onEdit(cropped);
        }, marginRight: 8));
        leftButtons.Children.Add(MakeButton("贴图", () =>
        {
            var cropped = CroppedImage();
            onPin(cropped);
            Close();
        }));

        var rightButtons = new StackPanel { Orientation = Orientation.Horizontal };
        var saveButton = MakeButton("保存…", () =>
        {
            if (onSave(CroppedImage())) Close();
        }, marginRight: 8);
        copyButton = MakeButton("复制", TriggerCopy);
        copyButton.SetResourceReference(StyleProperty, "SnapPrimary");
        copyButton.MinWidth = 88;
        rightButtons.Children.Add(saveButton);
        rightButtons.Children.Add(copyButton);

        DockPanel.SetDock(rightButtons, Dock.Right);
        actionBar.Children.Add(rightButtons);
        actionBar.Children.Add(leftButtons);
        DockPanel.SetDock(actionBar, Dock.Bottom);
        root.Children.Add(actionBar);

        // Center scrollable image card.
        // Limit both texture dimensions; the shadow belongs to a sibling so tiles render directly.
        BuildImageTiles();
        canvasGrid.Children.Add(imageTiles);
        canvasGrid.Children.Add(topMask);
        canvasGrid.Children.Add(topCutLine);
        canvasGrid.Children.Add(bottomMask);
        canvasGrid.Children.Add(bottomCutLine);
        scroll.SetResourceReference(Control.BackgroundProperty, "Snap.SettingsCard");
        scroll.Content = canvasGrid;
        scroll.SizeChanged += (_, _) => LayoutPreview();
        scroll.ScrollChanged += (_, e) =>
        {
            if ((horizontal ? e.ViewportHeightChange : e.ViewportWidthChange) != 0)
                LayoutPreview();
        };

        var shadowPlate = new Border
        {
            CornerRadius = new CornerRadius(11),
            IsHitTestVisible = false,
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = 10,
                ShadowDepth = 2,
                Direction = 270,
                Opacity = 0.08
            }
        };
        shadowPlate.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");

        var previewCard = new Border
        {
            Child = scroll,
            CornerRadius = new CornerRadius(11),
            BorderThickness = new Thickness(1),
            ClipToBounds = true
        };
        previewCard.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
        previewCard.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");

        var previewHost = new Grid();
        previewHost.Children.Add(shadowPlate);
        previewHost.Children.Add(previewCard);
        root.Children.Add(previewHost);

        Content = root;
        UpdateTrimVisuals();

        Loaded += (_, _) =>
        {
            LayoutPreview();
            if (horizontal) scroll.ScrollToLeftEnd();
            else scroll.ScrollToTop();
        };
        ContentRendered += (_, _) =>
        {
            LayoutPreview();
            imageTiles.InvalidateVisual();
        };
        Closed += (_, _) => trimFeedbackTimer?.Stop();
        DpiChanged += (_, _) => LayoutPreview();

        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape)
            {
                e.Handled = true;
                Close();
            }
            else if (e.Key == Key.C && Keyboard.Modifiers == ModifierKeys.Control)
            {
                e.Handled = true;
                TriggerCopy();
            }
            else if (e.Key == Key.S && Keyboard.Modifiers == ModifierKeys.Control)
            {
                e.Handled = true;
                if (onSave(CroppedImage())) Close();
            }
        };
    }

    private void TriggerCopy()
    {
        onCopy(CroppedImage());
        copyButton.Content = "已复制 ✓";
        var resetTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1200) };
        resetTimer.Tick += (_, _) =>
        {
            resetTimer.Stop();
            copyButton.Content = "复制";
        };
        resetTimer.Start();
    }

    private void ToggleTrim()
    {
        trimVisible = !trimVisible;
        trimPanel.Visibility = trimVisible ? Visibility.Visible : Visibility.Collapsed;
        trimToggle.Content = trimVisible ? "收起裁切" : "首尾裁切";
        UpdateTrimVisuals();
    }

    private void ResetTrim()
    {
        bottomFractionBeforeTrim = null;
        trimBlankButton.Content = $"去除{EndEdge}留白";
        HideTrimFeedback();
        topSlider.Value = 0;
        bottomSlider.Value = 0;
        topFraction = 0;
        bottomFraction = 0;
        UpdateTrimVisuals();
    }

    private double MaxBottomPercent() =>
        100.0 * (Length(original) - TopPixels(Length(original), topFraction) - 1) / Length(original);

    private void TrimBottomMargin()
    {
        if (bottomFractionBeforeTrim is double prior)
        {
            updatingBottomTrim = true;
            try { bottomSlider.Value = Math.Clamp(prior * 100.0, 0, bottomSlider.Maximum); }
            finally { updatingBottomTrim = false; }
            bottomFractionBeforeTrim = null;
            trimBlankButton.Content = $"去除{EndEdge}留白";
            HideTrimFeedback();
            return;
        }
        var visible = CroppedImage();
        // A clockwise quarter-turn maps the right border to the bottom without resampling.
        int blank = BottomMargin.BlankRows(horizontal ? new TransformedBitmap(visible, new RotateTransform(90)) : visible);
        if (blank == 0)
        {
            ShowTrimFeedback($"未检测到纯白或透明{EndEdge}留白");
            return;
        }
        double previous = bottomFraction;
        int removed = Length(original) - TopPixels(Length(original), topFraction) - Length(visible);
        updatingBottomTrim = true;
        try { bottomSlider.Value = Math.Clamp(100.0 * (removed + blank) / Length(original), 0, bottomSlider.Maximum); }
        finally { updatingBottomTrim = false; }
        bottomFractionBeforeTrim = previous;
        trimBlankButton.Content = $"还原{EndEdge}留白";
        HideTrimFeedback();
    }

    private void ShowTrimFeedback(string message)
    {
        trimFeedback.Text = message;
        trimFeedback.Visibility = Visibility.Visible;
        trimFeedbackTimer?.Stop();
        trimFeedbackTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(2200) };
        trimFeedbackTimer.Tick += (_, _) => HideTrimFeedback();
        trimFeedbackTimer.Start();
    }

    private void HideTrimFeedback()
    {
        trimFeedbackTimer?.Stop();
        trimFeedback.Visibility = Visibility.Collapsed;
    }

    private void BuildImageTiles()
    {
        for (int x = 0; x < original.PixelWidth; x += MaxTileEdge)
            imageTiles.ColumnDefinitions.Add(new ColumnDefinition
            {
                Width = new GridLength(Math.Min(MaxTileEdge, original.PixelWidth - x), GridUnitType.Star)
            });
        for (int y = 0; y < original.PixelHeight; y += MaxTileEdge)
        {
            int height = Math.Min(MaxTileEdge, original.PixelHeight - y);
            imageTiles.RowDefinitions.Add(new RowDefinition { Height = new GridLength(height, GridUnitType.Star) });
            for (int x = 0; x < original.PixelWidth; x += MaxTileEdge)
            {
                int width = Math.Min(MaxTileEdge, original.PixelWidth - x);
                BitmapSource source = original;
                if (width != original.PixelWidth || height != original.PixelHeight)
                {
                    source = new CroppedBitmap(original, new Int32Rect(x, y, width, height));
                    source.Freeze();
                }
                var tile = new Image { Source = source, Stretch = Stretch.Fill, SnapsToDevicePixels = true };
                RenderOptions.SetBitmapScalingMode(tile, BitmapScalingMode.HighQuality);
                Grid.SetColumn(tile, x / MaxTileEdge);
                Grid.SetRow(tile, y / MaxTileEdge);
                imageTiles.Children.Add(tile);
            }
        }
    }

    private void LayoutPreview()
    {
        double available = horizontal ? scroll.ViewportHeight : scroll.ViewportWidth;
        if (available <= 1) return;
        double dpiScale = Math.Max(1.0, VisualTreeHelper.GetDpi(this).DpiScaleX);
        double crossPixels = horizontal ? original.PixelHeight : original.PixelWidth;
        double scale = Math.Min(available, Math.Max(240, crossPixels / dpiScale)) / crossPixels;
        double displayWidth = original.PixelWidth * scale;
        double displayHeight = original.PixelHeight * scale;

        imageTiles.Width = displayWidth;
        imageTiles.Height = displayHeight;
        canvasGrid.Width = displayWidth;
        canvasGrid.Height = displayHeight;
        canvasGrid.HorizontalAlignment = !horizontal && displayWidth < available ? HorizontalAlignment.Center : HorizontalAlignment.Left;
        UpdateTrimCurtains();
    }

    private void UpdateTrimVisuals()
    {
        int length = CroppedLength(Length(original), topFraction, bottomFraction);
        bool trimmed = length != Length(original);
        dimensionLabel.Text = trimmed
            ? $"{(horizontal ? length : original.PixelWidth):N0} × {(horizontal ? original.PixelHeight : length):N0} 像素（已裁切）"
            : $"{original.PixelWidth:N0} × {original.PixelHeight:N0} 像素";
        topReadout.Text = $"{topFraction * 100:0.#}%";
        bottomReadout.Text = $"{bottomFraction * 100:0.#}%";
        resetTrim.Visibility = trimmed ? Visibility.Visible : Visibility.Collapsed;
        UpdateTrimCurtains();
    }

    private void UpdateTrimCurtains()
    {
        double h = canvasGrid.Height;
        double w = canvasGrid.Width;
        if (double.IsNaN(h) || h <= 0 || double.IsNaN(w) || w <= 0) return;

        bool showTop = topFraction > 0;
        bool showBottom = bottomFraction > 0;
        double start = Math.Round((horizontal ? w : h) * topFraction);
        double end = Math.Round((horizontal ? w : h) * bottomFraction);
        topMask.Visibility = topCutLine.Visibility = showTop ? Visibility.Visible : Visibility.Collapsed;
        bottomMask.Visibility = bottomCutLine.Visibility = showBottom ? Visibility.Visible : Visibility.Collapsed;
        if (horizontal)
        {
            topMask.Height = bottomMask.Height = topCutLine.Height = bottomCutLine.Height = h;
            topMask.Width = start;
            bottomMask.Width = end;
            topCutLine.Margin = new Thickness(Math.Max(0, start - 1), 0, 0, 0);
            bottomCutLine.Margin = new Thickness(0, 0, Math.Max(0, end - 1), 0);
        }
        else
        {
            topMask.Width = bottomMask.Width = topCutLine.Width = bottomCutLine.Width = w;
            topMask.Height = start;
            bottomMask.Height = end;
            topCutLine.Margin = new Thickness(0, Math.Max(0, start - 1), 0, 0);
            bottomCutLine.Margin = new Thickness(0, 0, 0, Math.Max(0, end - 1));
        }
    }

    private BitmapSource CroppedImage()
    {
        int total = Length(original);
        int offset = TopPixels(total, topFraction);
        int length = CroppedLength(total, topFraction, bottomFraction);
        if (length == total) return original;
        var crop = horizontal ? new Int32Rect(offset, 0, length, original.PixelHeight)
            : new Int32Rect(0, offset, original.PixelWidth, length);
        return Images.CropDetached(original, crop);
    }

    private static int TopPixels(int length, double fraction) =>
        Math.Min(length - 1, (int)Math.Round(length * Math.Clamp(fraction, 0, 0.45)));

    private static int CroppedLength(int length, double top, double bottom) =>
        Math.Max(1, length - TopPixels(length, top) - (int)Math.Round(length * Math.Clamp(bottom, 0, 1)));

    private static StackPanel MakeTrimGroup(string label, Slider slider, TextBlock readout)
    {
        var group = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 18, 0), VerticalAlignment = VerticalAlignment.Center };
        group.Children.Add(new TextBlock { Text = label, FontSize = 12, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) });
        group.Children.Add(slider);
        group.Children.Add(readout);
        return group;
    }

    private static Button MakeButton(string label, Action action, double marginRight = 0)
    {
        var button = new Button
        {
            Content = label,
            Padding = new Thickness(12, 5, 12, 5),
            Margin = new Thickness(0, 0, marginRight, 0),
            Cursor = Cursors.Hand
        };
        button.Click += (_, _) => action();
        return button;
    }
}
