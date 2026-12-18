using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using ScreenRect = System.Drawing.Rectangle;

namespace TapSnap.Windows;

public sealed partial class EditorWindow : Window
{
    private const double ZoomStep = 1.25;
    private readonly BitmapSource source;
    private readonly AnnotationSurface canvas;
    private readonly Canvas textLayer = new() { ClipToBounds = true, IsHitTestVisible = false };
    private readonly StackPanel toolbar = new() { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
    private readonly StackPanel zoomControls = new() { Orientation = Orientation.Horizontal, Width = 94, Margin = new Thickness(4, 0, 0, 0) };
    private readonly Button zoomFit;
    private IReadOnlyDictionary<string, Hotkey>? operationHotkeys;
    private readonly DockPanel root = new();
    private readonly Border toolbarDock;
    private readonly Grid body = new();
    private bool inPlaceMode;
    private const double ToolbarGripWidth = 22;
    private const double ToolbarShadowPadding = 16;
    private double inPlaceToolbarMaxWidth = 680;
    private Window? inPlaceToolbarWindow;
    private System.Drawing.Point? toolbarOffset;
    private ScreenRect inPlaceAnchor;
    private (System.Drawing.Point Cursor, ScreenRect Bounds)? inPlaceDrag;
    private readonly ScrollViewer canvasViewport;
    private readonly Border status = new() { Height = 30, Visibility = Visibility.Collapsed };
    private readonly DockPanel statusContent = new() { Margin = new Thickness(9, 0, 8, 0) };
    private readonly TextBlock statusLabel = new() { VerticalAlignment = VerticalAlignment.Center, FontSize = 11 };
    private readonly Button review = new() { Visibility = Visibility.Collapsed, Margin = new Thickness(4, 4, 0, 4) };
    private readonly Button stop = new() { Content = "停止识别", Visibility = Visibility.Collapsed, Margin = new Thickness(4, 4, 0, 4) };
    private readonly Action<BitmapSource> copy, save, pin, scanPrivacy;
    private readonly Action startLongShot, startRecording;
    private readonly List<(string Title, Action<BitmapSource> Run)> outputs = new();
    private Action? openRules;
    private Action? stopScan;
    private Func<bool>? isAiConfigured;
    private Action<BitmapSource>? scanText, scanImage;
    private Action<BitmapSource, Int32Rect>? scanCroppedText, scanCroppedImage;
    private Func<BitmapSource, bool, bool, Task<IReadOnlyList<Rect>>>? detectMosaic;
    private Func<BitmapSource, bool>? finish;
    private string completionTitle = "完成";
    private string? scanProgress;
    private readonly SnapPalette palette;
    private readonly bool isDarkTheme;
    private ActionsBarStyle toolbarStyle = ActionsBarStyle.LiquidGlass;
    private bool minimalToolbarExpanded;
    private readonly AnnotationStyle defaults;
    private AnnotationStyle privacyAppearance = new() { Mask = MaskStyle.Frosted, BlockSize = 8, Color = Color.FromRgb(70, 86, 108) };
    private Action<string, int, int, bool>? savePrivacyAppearance;
    private readonly Grid scanBeamOverlay = new() { IsHitTestVisible = false, ClipToBounds = true, Visibility = Visibility.Collapsed };
    private readonly Border scanBeam;
    private readonly TranslateTransform scanBeamTransform = new();
    private DispatcherTimer? badgeRevealTimer;
    private DateTime? badgeRevealUntil;
    private int hoveredMaskIndex = -1;
    private int peekingMaskIndex = -1;
    private DateTime? peekPressStart;
    private bool peekWasActiveOnDown;
    private bool isPeekHolding;
    private Action<Dictionary<string, SavedToolStyle>>? saveToolStyles;
    private bool toolStylesDirty;
    private readonly Dictionary<AnnotationTool, AnnotationStyle> styles = new();
    private readonly List<Annotation> items = new();
    private readonly List<PendingRedaction> candidates = new();
    private readonly Stack<DocumentState> undo = new(), redo = new();
    private AnnotationTool? tool;
    private int selected = -1;
    private int? customNextNumber;
    private Rect? crop;
    private double cropRatio;
    private bool scanning;
    private Popup? stylePopup;
    private TextBox? inline;
    private Annotation? inlineTag;
    private bool inlineAutoSized;
    private int textIndex = -1;
    private Annotation? dragOriginal;
    private DocumentState? dragBefore;
    private AnnotationHandle? resizeHandle;
    private Point? start;
    private readonly List<Point> path = new();
    private readonly List<Point> polygon = new();
    private Annotation? draft;
    private Rect? cropDraft;
    private Rect? originalCrop;
    private Guid? focusedCandidate;
    private readonly List<Rect> knownPrivacyBounds = new();
    private readonly List<Rect> ignoredPrivacyBounds = new();
    private bool showStatus;
    private string? transientNotice;
    private System.Windows.Threading.DispatcherTimer? noticeTimer;
    private int laidOutSlots;
    private bool longShotLayout;
    private bool horizontalLongShot;
    private bool originalLongShotPixels;
    private readonly List<Button> longShotOutputs = new();
    public Int32Rect PixelCrop
    {
        get
        {
            Rect bounds = crop ?? canvas.ImageRect;
            int left = (int)Math.Floor(bounds.Left), top = (int)Math.Floor(bounds.Top);
            return new Int32Rect(left, top, (int)Math.Ceiling(bounds.Right) - left, (int)Math.Ceiling(bounds.Bottom) - top);
        }
    }

    private sealed record DocumentState(Annotation[] Items, Rect? Crop, PendingRedaction[] Candidates, Rect[] Ignored, int? CustomNextNumber = null);
    internal sealed record Draft(BitmapSource Image, DateTime CapturedAt, Annotation[] Items, Rect? Crop);
    internal DateTime CapturedAt { get; set; } = DateTime.Now;
    internal event Action? ProtectOriginal;
    internal event Action<BitmapSource>? ReviewedOutput;
    private bool privacyReviewRequired;
    internal bool LocalScanCompleted { get; set; }

    internal Draft SaveDraft()
    {
        FinishText(save: true);
        return new Draft(source, CapturedAt, items.ToArray(), crop);
    }

    internal void RestoreDraft(Draft document)
    {
        Restore(new DocumentState(document.Items, document.Crop, [], []));
        RefreshSurface();
    }

    internal void BeginPrivacyReview(bool startsLocalScan = true)
    {
        privacyReviewRequired = true;
        if (startsLocalScan) LocalScanCompleted = false;
        ProtectOriginal?.Invoke();
    }

    public EditorWindow(BitmapSource image, Action<BitmapSource> copy, Action<BitmapSource> save,
                        Action<BitmapSource> pin, Action startLongShot, Action startRecording,
                        Action<BitmapSource> scanPrivacy, bool dark = false, double defaultLineWidth = 3,
                        double defaultFontSize = 14, int defaultMosaicBlockSize = 12, bool autoMosaicFaces = false)
    {
        source = image;
        this.copy = copy;
        this.save = save;
        this.pin = pin;
        this.startLongShot = startLongShot;
        this.startRecording = startRecording;
        this.scanPrivacy = scanPrivacy;
        palette = SnapPalette.For(dark);
        isDarkTheme = dark;
        defaults = new AnnotationStyle
        {
            LineWidth = defaultLineWidth, FontSize = defaultFontSize, BlockSize = defaultMosaicBlockSize,
            DetectFaces = autoMosaicFaces
        };

        Title = $"TapSnap 编辑 – {image.PixelWidth} × {image.PixelHeight}";
        MinWidth = 288;
        MinHeight = 139;
        var initialWork = System.Windows.Forms.Screen.FromPoint(Desktop.Cursor).WorkingArea;
        double initialDpi = Desktop.ScaleForMonitor(initialWork);
        double initialImageW = image.DpiX > 0 ? image.PixelWidth * 96d / image.DpiX : image.PixelWidth / initialDpi;
        double initialImageH = image.DpiY > 0 ? image.PixelHeight * 96d / image.DpiY : image.PixelHeight / initialDpi;
        double maxInitW = Math.Max(MinWidth, initialWork.Width / initialDpi * 0.92);
        double maxInitH = Math.Max(MinHeight, initialWork.Height / initialDpi * 0.92);
        Width = Math.Clamp(initialImageW + 2 * AnnotationSurface.Padding + 18, MinWidth, maxInitW);
        Height = Math.Clamp(initialImageH + 2 * AnnotationSurface.Padding + 92, MinHeight, maxInitH);
        Background = palette.EditorChrome;
        Foreground = palette.Foreground;
        FontSize = 12;
        UseLayoutRounding = true;
        SnapTheme.StyleWindow(this);

        DockPanel.SetDock(status, Dock.Top);
        status.Background = palette.Panel;
        DockPanel.SetDock(stop, Dock.Right);
        stop.Click += (_, _) => stopScan?.Invoke();
        statusContent.Children.Add(stop);
        DockPanel.SetDock(review, Dock.Right);
        review.Click += (_, _) => ShowReview();
        statusContent.Children.Add(review);
        statusContent.Children.Add(statusLabel);
        status.Child = statusContent;
        root.Children.Add(status);

        var zoomOut = ZoomButton(OperationShortcut.ZoomOut, "−", 24, () => ZoomCanvas(1 / ZoomStep));
        zoomFit = ZoomButton(OperationShortcut.FitImage, "100%", 42, () => ZoomCanvas(null));
        var zoomIn = ZoomButton(OperationShortcut.ZoomIn, "+", 24, () => ZoomCanvas(ZoomStep));
        zoomControls.Children.Add(zoomOut);
        zoomControls.Children.Add(zoomFit);
        zoomControls.Children.Add(zoomIn);
        var dock = new DockPanel();
        DockPanel.SetDock(zoomControls, Dock.Right);
        dock.Children.Add(zoomControls);
        dock.Children.Add(toolbar);

        toolbarDock = new Border
        {
            Background = palette.EditorChrome,
            BorderBrush = SnapTheme.Brush(dark ? 0xfafafau : 0x0a0a0a, 31),
            BorderThickness = new Thickness(0, 1, 0, 0),
            Height = ActionsBarStyleCatalog.BarHeight(toolbarStyle),
            Padding = new Thickness(8, 0, 8, 0),
            ClipToBounds = true,
            Child = dock
        };
        DockPanel.SetDock(toolbarDock, Dock.Bottom);
        root.Children.Add(toolbarDock);
        AutomationProperties.SetName(toolbar, "标注工具栏");
        toolbarDock.SizeChanged += (_, _) => LayoutToolbar();

        canvas = new AnnotationSurface(image, palette.Canvas);
        scanBeam = new Border
        {
            Height = 104,
            VerticalAlignment = VerticalAlignment.Top,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            BorderBrush = new SolidColorBrush(Color.FromArgb(235, 56, 189, 248)),
            BorderThickness = new Thickness(0, 0, 0, 2),
            Background = new LinearGradientBrush(
                new GradientStopCollection
                {
                    new(Color.FromArgb(0, 56, 189, 248), 0),
                    new(Color.FromArgb(24, 56, 189, 248), 0.46),
                    new(Color.FromArgb(46, 99, 102, 241), 0.84),
                    new(Color.FromArgb(105, 14, 165, 233), 0.97),
                    new(Color.FromArgb(235, 255, 255, 255), 1.0)
                },
                new Point(0.5, 0),
                new Point(0.5, 1)),
            RenderTransform = scanBeamTransform
        };
        scanBeamOverlay.Children.Add(scanBeam);
        body.Children.Add(canvas);
        body.Children.Add(scanBeamOverlay);
        body.Children.Add(textLayer);
        canvasViewport = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Disabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Background = palette.Canvas,
            Focusable = false,
            Content = body
        };
        root.Children.Add(canvasViewport);
        Content = root;

        canvas.PreviewMouseDown += (_, _) => CloseStylePopup();
        canvas.MouseLeftButtonDown += CanvasDown;
        canvas.MouseLeftButtonUp += CanvasUp;
        canvas.MouseMove += CanvasMove;
        canvas.MouseLeave += (_, _) =>
        {
            bool changed = hoveredMaskIndex != -1;
            hoveredMaskIndex = -1;
            if (start is null && polygon.Count == 0) { draft = null; changed = true; }
            if (changed) RefreshSurface();
        };
        canvas.LostMouseCapture += (_, _) =>
        {
            if (inPlaceDrag is not null)
            {
                inPlaceDrag = null;
                RefreshSurface();
            }
            if (isPeekHolding)
            {
                isPeekHolding = false;
                if (!peekWasActiveOnDown && peekPressStart is DateTime started && (DateTime.UtcNow - started).TotalSeconds >= 0.28)
                    peekingMaskIndex = -1;
                peekPressStart = null;
                peekWasActiveOnDown = false;
                RefreshSurface();
            }
            if (start is not null)
            {
                CancelDrag();
                RefreshSurface();
            }
        };
        canvas.SizeChanged += (_, _) => { PositionTextBox(); UpdateZoomLabel(); if (scanning) StartScanBeamAnimation(); };
        canvasViewport.PreviewMouseWheel += (_, e) =>
        {
            if (longShotLayout || Keyboard.Modifiers != ModifierKeys.Control) return;
            ZoomCanvas(Math.Pow(ZoomStep, e.Delta / 120d), e.GetPosition(canvasViewport));
            e.Handled = true;
        };
        PreviewKeyDown += HandleKey;
        Deactivated += (_, _) => CloseStylePopup();
        LocationChanged += (_, _) => CloseStylePopup();
        Closed += (_, _) =>
        {
            noticeTimer?.Stop();
            badgeRevealTimer?.Stop();
            StopScanBeamAnimation();
            CloseStylePopup();
            FlushToolStyles();
            if (inPlaceToolbarWindow is not null)
            {
                var bar = inPlaceToolbarWindow;
                inPlaceToolbarWindow = null;
                bar.Close();
            }
        };
        RefreshSurface();
    }

    /// 原图原位无边框直编模式：画布 1:1 贴合截图/贴图原位，工具栏独立悬浮于选区下方（近底边自动翻到上方）。
    public void AnchorInPlace(ScreenRect captured, bool opensWithPrivacyScan)
    {
        var screen = System.Windows.Forms.Screen.FromRectangle(captured);
        double dpi = Desktop.ScaleForMonitor(screen.Bounds);
        if (dpi <= 0) dpi = 1;
        inPlaceMode = true;
        inPlaceAnchor = captured;
        inPlaceToolbarMaxWidth = ToolbarWidthFor(screen.WorkingArea, dpi);

        if (opensWithPrivacyScan)
        {
            showStatus = true;
            scanProgress = "正在本机识别…";
        }

        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ResizeMode = ResizeMode.NoResize;
        Topmost = true;
        ShowInTaskbar = false;
        MinWidth = MinHeight = 0;
        WindowStartupLocation = WindowStartupLocation.Manual;
        (Width, Height) = EditorPlacement.InPlaceSize(captured.Size, dpi);

        canvas.InPlace = true;
        canvasViewport.Background = Brushes.Transparent;
        zoomControls.Visibility = Visibility.Collapsed;

        // 描边叠在画布上，不能占用选区像素，否则细长截图会被等比缩小。
        root.Children.Remove(status);
        root.Children.Remove(toolbarDock);
        root.Children.Remove(canvasViewport);
        var stage = new Grid();
        stage.Children.Add(canvasViewport);
        stage.Children.Add(new Border
        {
            BorderBrush = SnapTheme.Brush(0x0a84ffu, 224),
            BorderThickness = new Thickness(1.5),
            IsHitTestVisible = false
        });
        Content = stage;

        // 独立无边框悬浮工具栏窗口
        status.CornerRadius = new CornerRadius(10);
        status.BorderBrush = palette.Border;
        status.BorderThickness = new Thickness(1);
        status.Margin = new Thickness(0, 0, 0, 6);

        toolbarDock.CornerRadius = new CornerRadius(12);
        toolbarDock.BorderBrush = palette.Border;
        toolbarDock.BorderThickness = new Thickness(1);
        toolbarDock.Background = palette.Panel;
        toolbarDock.Padding = new Thickness(8, 2, 8, 2);
        toolbarDock.Height = double.NaN;
        toolbarDock.MinHeight = Math.Max(42, ActionsBarStyleCatalog.BarHeight(toolbarStyle));
        toolbarDock.Effect = new DropShadowEffect
        {
            BlurRadius = 18,
            ShadowDepth = 4,
            Opacity = isDarkTheme ? 0.45 : 0.22,
            Color = Colors.Black
        };

        var stack = new StackPanel
        {
            Orientation = Orientation.Vertical,
            Margin = new Thickness(ToolbarShadowPadding),
            HorizontalAlignment = HorizontalAlignment.Center
        };
        stack.Children.Add(status);
        stack.Children.Add(toolbarDock);

        var barWindow = new Window
        {
            WindowStyle = WindowStyle.None,
            AllowsTransparency = true,
            Background = Brushes.Transparent,
            ResizeMode = ResizeMode.NoResize,
            Topmost = true,
            ShowInTaskbar = false,
            ShowActivated = false,
            SizeToContent = SizeToContent.WidthAndHeight,
            WindowStartupLocation = WindowStartupLocation.Manual,
            Content = stack
        };
        ((DockPanel)toolbarDock.Child).Children.Insert(0, CreateToolbarGrip(barWindow));
        barWindow.PreviewKeyDown += HandleKey;
        barWindow.SourceInitialized += (_, _) => Desktop.DisableTransitions(barWindow);
        barWindow.SizeChanged += (_, _) => PositionInPlaceToolbar();
        barWindow.DpiChanged += (_, _) => Dispatcher.InvokeAsync(PositionInPlaceToolbar, DispatcherPriority.Loaded);
        inPlaceToolbarWindow = barWindow;

        LocationChanged += (_, _) => PositionInPlaceToolbar();
        SizeChanged += (_, _) => PositionInPlaceToolbar();
        SourceInitialized += (_, _) =>
        {
            Desktop.DisableTransitions(this);
            Desktop.Place(this, captured);
        };
        // WPF may apply a suggested, rescaled HWND rectangle when crossing a DPI boundary.
        // Keep the selection in desktop pixels and only convert to DIPs for the current HWND.
        void AlignCanvas()
        {
            if (!IsVisible) return;
            (Width, Height) = EditorPlacement.InPlaceSize(inPlaceAnchor.Size, VisualTreeHelper.GetDpi(this).DpiScaleX);
            if (!Desktop.TryWindowBounds(this, out var frame) || frame != inPlaceAnchor) Desktop.Place(this, inPlaceAnchor);
        }
        DpiChanged += (_, _) => Dispatcher.InvokeAsync(AlignCanvas, DispatcherPriority.Loaded);
        RoutedEventHandler? onLoaded = null;
        onLoaded = (_, _) =>
        {
            Loaded -= onLoaded;
            AlignCanvas();
            LayoutToolbar(force: true);
            if (inPlaceToolbarWindow is { } bar)
            {
                bar.Owner = this;
                bar.Show();
                PositionInPlaceToolbar();
            }
            Activate();
            canvas.Focus();
        };
        Loaded += onLoaded;
        RefreshSurface();
    }

    private static double ToolbarWidthFor(ScreenRect work, double dpi) =>
        Math.Clamp(work.Width / dpi - 38 - ToolbarGripWidth, 240, 820);

    private Border CreateToolbarGrip(Window bar)
    {
        var grip = new Border
        {
            Width = ToolbarGripWidth, Background = Brushes.Transparent, Cursor = Cursors.SizeAll,
            Child = ToolbarGlyph.Make("grip", 17, palette.Muted), ToolTip = "拖动以移动标注工具栏"
        };
        AutomationProperties.SetName(grip, "移动标注工具栏");
        System.Drawing.Point anchor = default;
        grip.MouseLeftButtonDown += (_, e) =>
        {
            if (!Desktop.TryWindowBounds(bar, out var frame) || !grip.CaptureMouse()) return;
            CloseStylePopup();
            int pad = (int)Math.Round(ToolbarShadowPadding * VisualTreeHelper.GetDpi(bar).DpiScaleX);
            var cursor = Desktop.Cursor;
            anchor = new(cursor.X - frame.Left - pad, cursor.Y - frame.Bottom + pad);
            e.Handled = true;
        };
        grip.MouseMove += (_, e) =>
        {
            if (!grip.IsMouseCaptured) return;
            var cursor = Desktop.Cursor;
            var offset = new System.Drawing.Point(cursor.X - anchor.X - inPlaceAnchor.Left, cursor.Y - anchor.Y - inPlaceAnchor.Top);
            if (toolbarOffset == offset) return;
            toolbarOffset = offset;
            PositionInPlaceToolbar();
            e.Handled = true;
        };
        grip.MouseLeftButtonUp += (_, e) =>
        {
            grip.ReleaseMouseCapture();
            e.Handled = true;
        };
        return grip;
    }

    private void PositionInPlaceToolbar()
    {
        if (!inPlaceMode || inPlaceToolbarWindow is not { IsVisible: true } bar) return;
        var screen = System.Windows.Forms.Screen.FromRectangle(inPlaceAnchor);
        var work = screen.WorkingArea;
        double dpi = VisualTreeHelper.GetDpi(bar).DpiScaleX;
        if (dpi <= 0) dpi = Desktop.ScaleForMonitor(screen.Bounds);
        if (dpi <= 0) dpi = 1;
        double maxWidth = ToolbarWidthFor(work, dpi);
        if (maxWidth != inPlaceToolbarMaxWidth)
        {
            inPlaceToolbarMaxWidth = maxWidth;
            LayoutToolbar();
        }

        int pad = (int)Math.Round(ToolbarShadowPadding * dpi);
        var size = new System.Drawing.Size((int)Math.Ceiling(bar.ActualWidth * dpi) - 2 * pad,
                                           (int)Math.Ceiling(bar.ActualHeight * dpi) - 2 * pad);
        var origin = EditorPlacement.ToolbarOrigin(inPlaceAnchor, work, size, dpi, toolbarOffset);
        Desktop.Place(bar, ScreenRect.Inflate(new ScreenRect(origin, size), pad, pad), keepSize: true, raiseTopmost: true);
    }

    public void AnchorToCapture(ScreenRect captured, bool opensWithPrivacyScan)
    {
        var screen = System.Windows.Forms.Screen.FromRectangle(captured);
        var placement = new EditorPlacement(captured,
            System.Windows.Forms.Screen.AllScreens.Select(m => (m.Bounds, m.WorkingArea)), screen.WorkingArea);
        double dpi = Desktop.ScaleForMonitor(screen.Bounds);
        if (opensWithPrivacyScan)
        {
            showStatus = true;
            scanProgress = "正在本机识别…";
            RefreshSurface();
        }
        double toolbar = 44 + (opensWithPrivacyScan ? status.Height : 0);
        double padding = 2 * AnnotationSurface.Padding;
        double frameWidth = SystemParameters.ResizeFrameVerticalBorderWidth * 2 + 12;
        double titleHeight = SystemParameters.WindowCaptionHeight + SystemParameters.ResizeFrameHorizontalBorderHeight * 2 + 12;
        var image = new System.Drawing.Size(source.PixelWidth, source.PixelHeight);
        ScreenRect Fit(double scale, double chromeWidth, double chromeHeight) => placement.Fit(captured, image,
            new System.Drawing.Size((int)Math.Round(MinWidth * scale), (int)Math.Round(MinHeight * scale)),
            new System.Drawing.Size((int)Math.Ceiling(padding * scale + chromeWidth),
                                    (int)Math.Ceiling((padding + toolbar) * scale + chromeHeight)));
        var rough = Fit(dpi, frameWidth * dpi, titleHeight * dpi);
        Width = rough.Width / dpi;
        Height = rough.Height / dpi;
        WindowStartupLocation = WindowStartupLocation.Manual;

        SourceInitialized += (_, _) => Desktop.Place(this, rough);
        RoutedEventHandler? loaded = null;
        loaded = (_, _) =>
        {
            Loaded -= loaded;
            if (!Desktop.TryWindowBounds(this, out var bounds)) return;
            var chrome = Desktop.GetWindowChromePixels(this);
            double actualDpi = VisualTreeHelper.GetDpi(this).DpiScaleX;
            if (actualDpi <= 0) actualDpi = dpi;
            var target = Fit(actualDpi, chrome.Width, chrome.Height);
            if (Math.Abs(target.Width - bounds.Width) > 2 || Math.Abs(target.Height - bounds.Height) > 2)
            {
                Desktop.Place(this, target);
                UpdateLayout();
                if (!Desktop.TryWindowBounds(this, out bounds)) return;
            }
            var current = canvas.PointToScreen(new Point(canvas.ActualWidth / 2, canvas.ActualHeight / 2));
            int x = (int)Math.Round(bounds.Left + captured.Left + captured.Width / 2d - current.X);
            int y = (int)Math.Round(bounds.Top + captured.Top + captured.Height / 2d - current.Y);
            int titleY = (int)Math.Round(SystemParameters.WindowCaptionHeight * actualDpi / 2);
            int toolbarY = (int)Math.Round(toolbarDock.PointToScreen(new Point(0, toolbarDock.ActualHeight / 2)).Y) - bounds.Top;
            Desktop.Place(this, placement.Align(new ScreenRect(x, y, bounds.Width, bounds.Height), titleY, toolbarY),
                          keepSize: true);
        };
        Loaded += loaded;
    }

    public void RegisterOutput(string title, Action<BitmapSource> action)
    {
        outputs.Add((title, action));
        if (IsLoaded) LayoutToolbar(force: true);
    }

    public void UseLongShotLayout(bool horizontal = false)
    {
        if (longShotLayout) return;
        longShotLayout = true;
        horizontalLongShot = horizontal;
        Title = $"TapSnap 长截图预览 – {source.PixelWidth} × {source.PixelHeight}";
        Width = 620;
        Height = 720;
        MinWidth = 382;
        MinHeight = 320;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        zoomControls.Visibility = Visibility.Collapsed;
        canvasViewport.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
        canvasViewport.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto;
        canvasViewport.HorizontalContentAlignment = HorizontalAlignment.Left;
        canvasViewport.SizeChanged += (_, _) => SizeLongShotSurface();
        canvasViewport.ScrollChanged += (_, e) =>
        {
            if ((horizontal ? e.ViewportHeightChange : e.ViewportWidthChange) != 0) SizeLongShotSurface();
        };
        SourceInitialized += (_, _) => Desktop.Exclude(this);
        DpiChanged += (_, _) => SizeLongShotSurface();
        LayoutToolbar(force: true);
    }

    private void SizeLongShotSurface()
    {
        double width = originalLongShotPixels ? source.PixelWidth / VisualTreeHelper.GetDpi(this).DpiScaleX :
            horizontalLongShot ? (canvasViewport.ViewportHeight - AnnotationSurface.Padding * 2) * source.PixelWidth / source.PixelHeight
            : canvasViewport.ViewportWidth - AnnotationSurface.Padding * 2;
        width = Math.Max(1, width);
        body.Width = width + AnnotationSurface.Padding * 2;
        body.Height = width * source.PixelHeight / source.PixelWidth + AnnotationSurface.Padding * 2;
        if (focusedCandidate is Guid id && candidates.FirstOrDefault(c => c.Id == id) is { } candidate)
        {
            if (horizontalLongShot) canvasViewport.ScrollToHorizontalOffset(candidate.Bounds.Left * canvas.Scale);
            else canvasViewport.ScrollToVerticalOffset(candidate.Bounds.Top * canvas.Scale);
        }
    }

    private void BuildLongShotToolbar()
    {
        toolbar.Children.Clear();
        longShotOutputs.Clear();
        var fit = OptionAction(horizontalLongShot ? "适合高度" : "适合宽度");
        var pixels = OptionAction("原始像素");
        fit.Click += (_, _) => ChangeScale(false);
        pixels.Click += (_, _) => ChangeScale(true);
        var privacyTool = Tool("隐私打码", "shield", AnnotationTool.Privacy);
        var privacy = NewIcon("隐私打码", "shield");
        privacy.Click += (_, _) => Activate(privacyTool, privacy);
        AttachStyleHover(privacy, privacyTool);
        var pinOutput = OptionAction("贴图", () => Export(pin, close: true), closePopup: false);
        var copyOutput = OptionAction("复制", () => Export(copy), closePopup: false);
        var saveOutput = OptionAction("保存", SaveLongShot, closePopup: false);
        foreach (var button in new[] { fit, pixels, privacy, pinOutput, copyOutput, saveOutput }) toolbar.Children.Add(button);
        longShotOutputs.AddRange(new[] { pinOutput, copyOutput, saveOutput });
        ChangeScale(originalLongShotPixels);
        UpdateButtons();

        void ChangeScale(bool pixelMode)
        {
            double extent = horizontalLongShot ? canvasViewport.ScrollableWidth : canvasViewport.ScrollableHeight;
            double offset = horizontalLongShot ? canvasViewport.HorizontalOffset : canvasViewport.VerticalOffset;
            double fraction = extent > 0 ? offset / extent : 0;
            originalLongShotPixels = pixelMode;
            fit.Background = pixelMode ? palette.Hover : palette.Primary;
            fit.Foreground = pixelMode ? palette.Foreground : palette.PrimaryForeground;
            pixels.Background = pixelMode ? palette.Primary : palette.Hover;
            pixels.Foreground = pixelMode ? palette.PrimaryForeground : palette.Foreground;
            SizeLongShotSurface();
            _ = Dispatcher.BeginInvoke(() =>
            {
                if (horizontalLongShot) canvasViewport.ScrollToHorizontalOffset(fraction * canvasViewport.ScrollableWidth);
                else canvasViewport.ScrollToVerticalOffset(fraction * canvasViewport.ScrollableHeight);
            }, System.Windows.Threading.DispatcherPriority.Loaded);
        }
    }

    internal void ApplyOperationHotkeys(IReadOnlyDictionary<string, Hotkey>? bindings)
    {
        operationHotkeys = bindings;
        foreach (Button button in zoomControls.Children)
        {
            if (button.Tag is OperationShortcut action && button.ToolTip is ToolTip tip)
                tip.Content = Shortcuts.WithHint(action.Title, ShortcutLabel(action));
        }
        if (IsLoaded) LayoutToolbar(force: true);
    }

    private string? ShortcutLabel(OperationShortcut? operation) =>
        operation?.Binding(operationHotkeys) is { } binding ? Shortcuts.Display(binding) : null;

    private Button ZoomButton(OperationShortcut operation, string symbol, double width, Action run)
    {
        var button = NewIcon(operation.Title, symbol, ShortcutLabel(operation));
        button.Tag = operation;
        button.Width = width;
        button.Click += (_, _) => run();
        return button;
    }

    private void UpdateZoomLabel()
    {
        double percent = Math.Round(canvas.Scale * 100);
        zoomFit.Content = percent == 0 ? "<1%" : $"{percent:0}%";
    }

    private void ZoomCanvas(double? factor, Point? anchor = null)
    {
        if (start is not null || canvasViewport.ViewportWidth <= 0 || canvasViewport.ViewportHeight <= 0) return;
        var size = new Size(canvasViewport.ActualWidth, canvasViewport.ActualHeight);
        double fit = canvas.FitScale(size);
        double? scale = factor is double step ? Math.Clamp(canvas.Scale * step, Math.Min(.1, fit), Math.Max(8, fit)) : null;
        if (scale == canvas.ZoomScale || scale == canvas.Scale) return;
        var point = anchor ?? new Point(canvasViewport.ViewportWidth / 2, canvasViewport.ViewportHeight / 2);
        Point imagePoint = canvas.ToImage(canvasViewport.TranslatePoint(point, canvas));

        canvas.SetZoom(scale);
        double padding = 2 * AnnotationSurface.Padding;
        body.MinWidth = scale.HasValue ? Math.Ceiling(source.PixelWidth * scale.Value + padding) : 0;
        body.MinHeight = scale.HasValue ? Math.Ceiling(source.PixelHeight * scale.Value + padding) : 0;
        var visibility = scale.HasValue ? ScrollBarVisibility.Auto : ScrollBarVisibility.Disabled;
        canvasViewport.HorizontalScrollBarVisibility = visibility;
        canvasViewport.VerticalScrollBarVisibility = visibility;
        canvasViewport.UpdateLayout();
        if (scale.HasValue)
        {
            Vector drift = canvas.TranslatePoint(canvas.ToWindow(imagePoint), canvasViewport) - point;
            canvasViewport.ScrollToHorizontalOffset(Math.Max(0, canvasViewport.HorizontalOffset + drift.X));
            canvasViewport.ScrollToVerticalOffset(Math.Max(0, canvasViewport.VerticalOffset + drift.Y));
            canvasViewport.UpdateLayout();
        }
        PositionTextBox();
        UpdateZoomLabel();
    }

    private void SaveLongShot()
    {
        Export(output =>
        {
            var dialog = new Microsoft.Win32.SaveFileDialog
            {
                Filter = "PNG 图片|*.png", AddExtension = true,
                FileName = $"TapSnap-{DateTime.Now:yyyy-MM-dd-HHmmss}.png"
            };
            if (dialog.ShowDialog(this) != true) return;
            using var stream = File.Create(dialog.FileName);
            Images.Encode(output, stream, ".png");
        });
    }

    public void RegisterPrivacyActions(Action openRules, Action<BitmapSource> scanText, Action<BitmapSource> scanImage)
    {
        this.openRules = openRules;
        this.scanText = scanText;
        this.scanImage = scanImage;
    }

    public void RegisterPrivacyActions(Action openRules, Action<BitmapSource, Int32Rect> scanText,
                                       Action<BitmapSource, Int32Rect> scanImage)
    {
        this.openRules = openRules;
        scanCroppedText = scanText;
        scanCroppedImage = scanImage;
    }

    public void SetCompletionAction(Func<BitmapSource, bool> action, string? title = null)
    {
        finish = action;
        completionTitle = string.IsNullOrWhiteSpace(title) ? "完成" : title;
        if (IsLoaded) LayoutToolbar(force: true);
    }

    public void RegisterPrivacyControls(Action stopScan, Func<bool> isAiConfigured)
    {
        this.stopScan = stopScan;
        this.isAiConfigured = isAiConfigured;
    }

    public void ConfigurePrivacyAppearance(string style, int patternSize, int rgb, Action<string, int, int> saveAppearance) =>
        ConfigurePrivacyAppearance(style, patternSize, rgb, showsLabel: false,
            (s, size, color, _) => saveAppearance(s, size, color));

    public void ConfigurePrivacyAppearance(string style, int patternSize, int rgb, bool showsLabel,
        Action<string, int, int, bool> saveAppearance)
    {
        privacyAppearance = defaults with
        {
            Mask = Enum.TryParse(style, ignoreCase: true, out MaskStyle mask) && Enum.IsDefined(mask) ? mask : MaskStyle.Frosted,
            BlockSize = Math.Clamp(patternSize, 3, 24),
            Color = Color.FromRgb((byte)(rgb >> 16), (byte)(rgb >> 8), (byte)rgb),
            ShowMaskLabel = showsLabel
        };
        savePrivacyAppearance = saveAppearance;
    }

    private void RememberPrivacyAppearance(AnnotationStyle style)
    {
        privacyAppearance = style;
        savePrivacyAppearance?.Invoke((style.Mask ?? MaskStyle.Frosted).ToString(),
            Math.Clamp(style.BlockSize, 3, 24), style.Color.R << 16 | style.Color.G << 8 | style.Color.B,
            style.ShowMaskLabel);
    }

    internal void ConfigureToolStyles(IReadOnlyDictionary<string, SavedToolStyle>? saved,
        Action<Dictionary<string, SavedToolStyle>> saveStyles)
    {
        saveToolStyles = saveStyles;
        if (saved is null) return;
        foreach (var (key, value) in saved)
        {
            if (value is null) continue;
            if (!Enum.TryParse<AnnotationTool>(key, ignoreCase: true, out var kind) || !Enum.IsDefined(kind)) continue;
            if (kind == AnnotationTool.Privacy) continue;
            styles[kind] = FromSavedStyle(value);
        }
    }

    private void MarkToolStylesDirty(bool persistNow)
    {
        toolStylesDirty = true;
        if (persistNow) FlushToolStyles();
    }

    private void FlushToolStyles()
    {
        if (!toolStylesDirty || saveToolStyles is null) return;
        toolStylesDirty = false;
        var snapshot = new Dictionary<string, SavedToolStyle>(styles.Count);
        foreach (var (kind, style) in styles)
        {
            if (kind == AnnotationTool.Privacy) continue;
            snapshot[kind.ToString()] = ToSavedStyle(style);
        }
        saveToolStyles(snapshot);
    }

    private static uint PackArgb(Color c) =>
        ((uint)c.A << 24) | ((uint)c.R << 16) | ((uint)c.G << 8) | c.B;

    private static Color UnpackArgb(uint argb) =>
        Color.FromArgb((byte)(argb >> 24), (byte)(argb >> 16), (byte)(argb >> 8), (byte)argb);

    private static SavedToolStyle ToSavedStyle(AnnotationStyle s) => new(
        ColorArgb: PackArgb(s.Color),
        LineWidth: s.LineWidth,
        FontSize: s.FontSize,
        Opacity: s.Opacity,
        CornerRadius: s.CornerRadius,
        Pattern: s.Pattern.ToString(),
        Fill: s.Fill.ToString(),
        FillColorArgb: s.FillColor is { } fc ? PackArgb(fc) : null,
        Arrow: s.Arrow.ToString(),
        FontFamily: string.IsNullOrWhiteSpace(s.FontFamily) ? "Microsoft YaHei UI" : s.FontFamily,
        Bold: s.Bold,
        Italic: s.Italic,
        Underline: s.Underline,
        Strikethrough: s.Strikethrough,
        Alignment: s.Alignment.ToString(),
        TextBackgroundArgb: s.TextBackground is { } tb ? PackArgb(tb) : null,
        RoundedBackground: s.RoundedBackground,
        Zoom: s.Zoom,
        BlockSize: s.BlockSize,
        Mask: s.Mask?.ToString(),
        MosaicBlur: s.MosaicBlur,
        DetectFaces: s.DetectFaces,
        DetectText: s.DetectText,
        Number: s.Number.ToString(),
        NumberOutlined: s.NumberOutlined,
        Angle: s.Angle,
        Tiled: s.Tiled,
        Watermark: s.Watermark.ToString());

    private static AnnotationStyle FromSavedStyle(SavedToolStyle s)
    {
        static TEnum ParseEnum<TEnum>(string? raw, TEnum fallback) where TEnum : struct, Enum =>
            Enum.TryParse(raw, ignoreCase: true, out TEnum parsed) && Enum.IsDefined(parsed) ? parsed : fallback;

        MaskStyle? mask = s.Mask is not null && Enum.TryParse<MaskStyle>(s.Mask, ignoreCase: true, out var parsedMask) && Enum.IsDefined(parsedMask)
            ? parsedMask : null;

        return new AnnotationStyle
        {
            Color = UnpackArgb(s.ColorArgb),
            LineWidth = Math.Clamp(s.LineWidth, 1, 20),
            FontSize = Math.Clamp(s.FontSize, 8, 96),
            Opacity = Math.Clamp(s.Opacity, 0.1, 1.0),
            CornerRadius = Math.Clamp(s.CornerRadius, 0, 40),
            Pattern = ParseEnum(s.Pattern, StrokePattern.Solid),
            Fill = ParseEnum(s.Fill, ShapeFill.Outline),
            FillColor = s.FillColorArgb is { } fc ? UnpackArgb(fc) : null,
            Arrow = ParseEnum(s.Arrow, ArrowHead.Solid),
            FontFamily = string.IsNullOrWhiteSpace(s.FontFamily) ? "Microsoft YaHei UI" : s.FontFamily,
            Bold = s.Bold,
            Italic = s.Italic,
            Underline = s.Underline,
            Strikethrough = s.Strikethrough,
            Alignment = ParseEnum(s.Alignment, TextAlignment.Left),
            TextBackground = s.TextBackgroundArgb is { } tb ? UnpackArgb(tb) : null,
            RoundedBackground = s.RoundedBackground,
            Zoom = Math.Clamp(s.Zoom, 1.5, 6),
            BlockSize = Math.Clamp(s.BlockSize, 3, 40),
            Mask = mask,
            MosaicBlur = s.MosaicBlur,
            DetectFaces = s.DetectFaces,
            DetectText = s.DetectText,
            Number = ParseEnum(s.Number, NumberStyle.Arabic),
            NumberOutlined = s.NumberOutlined,
            Angle = Math.Clamp(s.Angle, -90, 90),
            Tiled = s.Tiled,
            Watermark = ParseEnum(s.Watermark, WatermarkContent.Text)
        };
    }

    public void RegisterMosaicDetection(Func<BitmapSource, bool, bool, Task<IReadOnlyList<Rect>>> detect) =>
        detectMosaic = detect;

    public void SetPrivacyScanning(bool active, string? progress = null)
    {
        bool wasScanning = scanning;
        scanning = active;
        scanProgress = progress;
        showStatus = true;
        if (active && !wasScanning) StartScanBeamAnimation();
        else if (!active && wasScanning) StopScanBeamAnimation();
        RefreshSurface();
    }

    private void StartScanBeamAnimation()
    {
        scanBeamOverlay.Visibility = Visibility.Visible;
        scanBeamOverlay.Opacity = 1;
        double height = Math.Max(160, canvas.ActualHeight > 0 ? canvas.ActualHeight : body.ActualHeight);
        double beamH = Math.Clamp(height * 0.22, 56, 120);
        scanBeam.Height = beamH;
        var sweep = new DoubleAnimation(-beamH, height + 16, new Duration(TimeSpan.FromSeconds(1.18)))
        {
            RepeatBehavior = RepeatBehavior.Forever,
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseInOut }
        };
        scanBeamTransform.BeginAnimation(TranslateTransform.YProperty, sweep);
    }

    private void StopScanBeamAnimation()
    {
        scanBeamTransform.BeginAnimation(TranslateTransform.YProperty, null);
        scanBeamOverlay.Visibility = Visibility.Collapsed;
    }

    private void RevealPrivacyBadgesBriefly()
    {
        badgeRevealTimer?.Stop();
        badgeRevealUntil = DateTime.UtcNow.AddSeconds(2.8);
        badgeRevealTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2.85) };
        badgeRevealTimer.Tick += (_, _) =>
        {
            badgeRevealTimer?.Stop();
            badgeRevealUntil = null;
            RefreshSurface();
        };
        badgeRevealTimer.Start();
    }

    public void AddPrivacyMasks(IEnumerable<Rect> pixelRects) =>
        AddPrivacyMasks(pixelRects.Select(rect => ("", rect)));

    public void AddPrivacyMasks(IEnumerable<(string Label, Rect Bounds)> pixelItems)
    {
        var added = new List<(string Label, Rect Bounds)>();
        foreach (var (label, raw) in pixelItems)
        {
            Rect rectangle = Rect.Intersect(raw, canvas.ImageRect);
            if (!IsArea(rectangle)) continue;
            if (knownPrivacyBounds.Any(old => SamePrivacyRegion(old, rectangle))) continue;
            knownPrivacyBounds.Add(rectangle);
            if (!items.Any(item => item.IsPrivacyMask && SamePrivacyRegion(item.Bounds, rectangle))) added.Add((label, rectangle));
        }
        if (added.Count > 0)
        {
            Remember();
            foreach (var (label, rectangle) in added)
            {
                items.Add(FromRect(AnnotationTool.Privacy, rectangle, CurrentStyle(AnnotationTool.Privacy)) with { Text = label });
                candidates.RemoveAll(old => SamePrivacyRegion(old.Bounds, rectangle));
            }
            RevealPrivacyBadgesBriefly();
        }
        showStatus = true;
        RefreshSurface();
    }

    public void AddPrivacyCandidates(IEnumerable<(string Label, Rect Bounds)> found)
    {
        showStatus = true;
        foreach (var (label, bounds) in found)
        {
            Rect clipped = Rect.Intersect(bounds, canvas.ImageRect);
            if (!IsArea(clipped) || candidates.Any(item => SamePrivacyRegion(item.Bounds, clipped)) ||
                knownPrivacyBounds.Any(old => SamePrivacyRegion(old, clipped))) continue;
            knownPrivacyBounds.Add(clipped);
            candidates.Add(new PendingRedaction(Guid.NewGuid(), label, clipped));
        }
        RefreshSurface();
    }

    private static bool IsArea(Rect r) => !r.IsEmpty && r.Width > 0 && r.Height > 0;

    internal static bool AllowsDoubleClickCopy(AnnotationTool? activeTool) => activeTool is not (
        AnnotationTool.Polygon or AnnotationTool.Number or AnnotationTool.Eraser or
        AnnotationTool.Crop or AnnotationTool.Text or AnnotationTool.Watermark or AnnotationTool.Magnifier);

    internal void TrimBottomMargin()
    {
        FinishText(save: true);
        var area = PixelCrop;
        var original = crop.HasValue ? new CroppedBitmap(source, area) : source;
        var image = items.Count > 0 ? canvas.Render(crop: true) : original;
        int blank = BottomMargin.BlankRows(image);
        if (blank != 0 && items.Count > 0 && BottomMargin.NeedsNativePrecision(source.Format))
            blank = Math.Min(blank, BottomMargin.BlankRows(original));
        if (blank == 0)
        {
            ShowTransientNotice("未检测到纯白或透明底部留白");
            return;
        }
        transientNotice = null;
        noticeTimer?.Stop();
        Remember();
        crop = new Rect(area.X, area.Y, area.Width, area.Height - blank);
        cropRatio = 0;
        RefreshSurface();
    }

    private void ShowTransientNotice(string message)
    {
        transientNotice = message;
        noticeTimer?.Stop();
        noticeTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(2200) };
        noticeTimer.Tick += (_, _) =>
        {
            noticeTimer?.Stop();
            transientNotice = null;
            RefreshSurface();
        };
        noticeTimer.Start();
        RefreshSurface();
    }

    private static bool SamePrivacyRegion(Rect a, Rect b)
    {
        Rect overlap = Rect.Intersect(a, b);
        return IsArea(overlap) && overlap.Width * overlap.Height >= 0.8 * Math.Max(a.Width * a.Height, b.Width * b.Height);
    }

    private void Export(Action<BitmapSource> output, bool close = false, bool includeCrop = true, bool forReview = false)
    {
        if (scanning) return;
        if (!forReview && privacyReviewRequired)
        {
            var visible = includeCrop ? crop ?? canvas.ImageRect : canvas.ImageRect;
            foreach (var known in knownPrivacyBounds)
            {
                var area = Rect.Intersect(known, visible);
                if (!IsArea(area) || ignoredPrivacyBounds.Contains(known) ||
                    items.Any(i => i.IsPrivacyMask && i.Bounds.Contains(area)) ||
                    candidates.Any(c => SamePrivacyRegion(c.Bounds, known))) continue;
                candidates.Add(new PendingRedaction(Guid.NewGuid(), "重新检查遮盖", known));
            }
            if (candidates.Any(c => IsArea(Rect.Intersect(c.Bounds, visible))))
            {
                RefreshSurface();
                ShowReview();
                return;
            }
            if (!LocalScanCompleted && MessageBox.Show(this, "本机扫描未完成。已手动检查并继续输出？", "隐私复查",
                    MessageBoxButton.OKCancel, MessageBoxImage.Question, MessageBoxResult.Cancel) != MessageBoxResult.OK) return;
        }
        FinishText(save: true);
        try
        {
            var image = canvas.Render(includeCrop);
            if (!forReview && includeCrop && (privacyReviewRequired || items.Any(i => i.IsPrivacyMask)))
                ReviewedOutput?.Invoke(image);
            output(image);
            if (close) Close();
        }
        catch (Exception exception)
        {
            MessageBox.Show(this, exception.Message, "TapSnap", MessageBoxButton.OK, MessageBoxImage.Error);
        }
    }

    private void Print() => Export(image => PrintImage(image, Title));

    internal static void PrintImage(BitmapSource image, string title)
    {
        var dialog = new PrintDialog();
        if (dialog.ShowDialog() != true) return;
        double scale = Math.Min(dialog.PrintableAreaWidth / image.PixelWidth, dialog.PrintableAreaHeight / image.PixelHeight);
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen()) dc.DrawImage(image, new Rect(0, 0, image.PixelWidth * scale, image.PixelHeight * scale));
        dialog.PrintVisual(visual, title);
    }

    private void Confirm()
    {
        if (finish is null)
        {
            Export(copy, close: true);
            return;
        }
        Export(image => { if (finish(image)) Close(); });
    }

    private AnnotationStyle CurrentStyle(AnnotationTool kind)
    {
        if (styles.TryGetValue(kind, out AnnotationStyle? style)) return style;
        return kind switch
        {
            AnnotationTool.Privacy => privacyAppearance,
            AnnotationTool.Highlight => defaults with { Color = Color.FromRgb(255, 204, 0), LineWidth = 6 },
            AnnotationTool.Text => defaults with { FontSize = Math.Max(22, defaults.FontSize), Bold = true, Alignment = TextAlignment.Center },
            AnnotationTool.Watermark => defaults with { Color = Colors.White, FontSize = 24, Opacity = 0.6 },
            AnnotationTool.Number => defaults with { Bold = true },
            _ => defaults
        };
    }

    private int NextNumber() => customNextNumber is { } custom
        ? Math.Clamp(custom, 1, 999)
        : Math.Clamp(items.Where(item => item.Tool == AnnotationTool.Number)
            .Select(item => item.Number).DefaultIfEmpty(0).Max() + 1, 1, 999);

    private void SetNextNumber(int value)
    {
        customNextNumber = Math.Clamp(value, 1, 999);
        if (tool == AnnotationTool.Number && draft is { Tool: AnnotationTool.Number } current)
        {
            draft = current with { Number = NextNumber() };
            RefreshSurface();
        }
    }

    private void ResetNextNumber()
    {
        customNextNumber = 1;
        if (tool == AnnotationTool.Number && draft is { Tool: AnnotationTool.Number } current)
        {
            draft = current with { Number = NextNumber() };
            RefreshSurface();
        }
    }

    private void CanvasDown(object sender, MouseButtonEventArgs args)
    {
        Point point = canvas.ToImage(args.GetPosition(canvas));
        AnnotationHandle? cropGrip = tool == AnnotationTool.Crop && crop is Rect currentCrop ? canvas.HitHandle(currentCrop, point) : null;
        if (!canvas.ImageRect.Contains(point) && cropGrip is null) return;
        if (stylePopup is not null) stylePopup.IsOpen = false;
        bool wasEditingText = inline is not null;
        FinishText(save: true);
        canvas.Focus();

        if (canvas.HitBadgeAction(point) is PrivacyBadgeAction badgeAction)
        {
            switch (badgeAction.Kind)
            {
                case PrivacyBadgeActionKind.PeekMask when badgeAction.MaskIndex >= 0 && badgeAction.MaskIndex < items.Count:
                    peekWasActiveOnDown = peekingMaskIndex == badgeAction.MaskIndex;
                    peekPressStart = DateTime.UtcNow;
                    peekingMaskIndex = peekWasActiveOnDown ? -1 : badgeAction.MaskIndex;
                    isPeekHolding = true;
                    canvas.CaptureMouse();
                    RefreshSurface();
                    args.Handled = true;
                    return;
                case PrivacyBadgeActionKind.ReleaseMask when badgeAction.MaskIndex >= 0 && badgeAction.MaskIndex < items.Count:
                    if (peekingMaskIndex == badgeAction.MaskIndex) peekingMaskIndex = -1;
                    else if (peekingMaskIndex > badgeAction.MaskIndex) peekingMaskIndex--;
                    Remember();
                    items.RemoveAt(badgeAction.MaskIndex);
                    if (selected == badgeAction.MaskIndex) selected = -1;
                    else if (selected > badgeAction.MaskIndex) selected--;
                    hoveredMaskIndex = -1;
                    RefreshSurface();
                    args.Handled = true;
                    return;
                case PrivacyBadgeActionKind.ApproveCandidate when badgeAction.CandidateId is Guid cid &&
                    candidates.FirstOrDefault(c => c.Id == cid) is PendingRedaction approveTarget:
                    peekingMaskIndex = -1;
                    ApplyCandidate(approveTarget);
                    args.Handled = true;
                    return;
                case PrivacyBadgeActionKind.IgnoreCandidate when badgeAction.CandidateId is Guid iid &&
                    candidates.FirstOrDefault(c => c.Id == iid) is PendingRedaction ignoreTarget:
                    peekingMaskIndex = -1;
                    Remember();
                    candidates.Remove(ignoreTarget);
                    knownPrivacyBounds.Add(ignoreTarget.Bounds);
                    ignoredPrivacyBounds.Add(ignoreTarget.Bounds);
                    if (focusedCandidate == ignoreTarget.Id) focusedCandidate = null;
                    RefreshSurface();
                    args.Handled = true;
                    return;
            }
        }
        if (peekingMaskIndex >= 0)
        {
            peekingMaskIndex = -1;
            RefreshSurface();
        }

        int hit = HitIndex(point);
        AnnotationHandle? selectedGrip = selected >= 0 && items[selected].Tool != AnnotationTool.Number
            ? canvas.HitHandle(items[selected], point) : null;
        bool spaceHeld = Keyboard.IsKeyDown(Key.Space) && Keyboard.Modifiers == ModifierKeys.None;
        if ((spaceHeld || args.ClickCount < 2) &&
            EditorPlacement.AllowsInPlaceMove(inPlaceMode, tool, spaceHeld, hit >= 0 || selectedGrip.HasValue, wasEditingText) &&
            canvas.CaptureMouse())
        {
            if (!spaceHeld && selected >= 0) { Select(-1); RefreshSurface(); }
            inPlaceDrag = (Desktop.Cursor, inPlaceAnchor);
            canvas.Cursor = Cursors.SizeAll;
            args.Handled = true;
            return;
        }

        if (tool == AnnotationTool.Privacy)
        {
            PendingRedaction? candidate = candidates.LastOrDefault(item => item.Bounds.Contains(point));
            if (candidate is not null)
            {
                ApplyCandidate(candidate);
                args.Handled = true;
                return;
            }
        }

        if (tool == AnnotationTool.Polygon)
        {
            if (args.ClickCount == 2 || polygon.Count >= 3 && (point - polygon[0]).Length < 10 / canvas.Scale)
                FinishPolygon();
            else
                polygon.Add(point);
        }
        else if (tool == AnnotationTool.Number)
        {
            start = point;
            draft = new Annotation(AnnotationTool.Number, new[] { point }, CurrentStyle(AnnotationTool.Number), Number: NextNumber());
            canvas.CaptureMouse();
        }
        else if (tool == AnnotationTool.Eraser)
        {
            dragBefore = Snapshot();
            start = point;
            EraseAt(point);
            canvas.CaptureMouse();
        }
        else if (tool == AnnotationTool.Crop)
        {
            start = point;
            resizeHandle = cropGrip;
            originalCrop = crop is Rect prior && (cropGrip.HasValue || prior.Contains(point)) ? prior : null;
            cropDraft = null;
            if (!canvas.CaptureMouse()) EndDrag();
        }
        else if (args.ClickCount == 2 && hit >= 0 && (items[hit].Tool == AnnotationTool.Text ||
                 items[hit].Tool == AnnotationTool.Watermark && items[hit].Style.Watermark == WatermarkContent.Text))
        {
            CancelDrag();
            Select(hit);
            BeginText(items[hit], hit);
        }
        else if (selectedGrip is AnnotationHandle handle)
        {
            BeginTransform(point, selected, handle);
        }
        else if (args.ClickCount == 2 && !wasEditingText && AllowsDoubleClickCopy(tool))
        {
            CancelDrag();
            Export(copy, close: true);
        }
        else if (hit >= 0 && (tool != AnnotationTool.Privacy || items[hit].IsPrivacyMask))
        {
            BeginTransform(point, hit);
        }
        else if (tool is not null)
        {
            selected = -1;
            start = point;
            path.Clear();
            path.Add(point);
            canvas.CaptureMouse();
        }
        else Select(-1);
        RefreshSurface();
        args.Handled = true;
    }

    private void MoveInPlace()
    {
        if (inPlaceDrag is not { } drag) return;
        var cursor = Desktop.Cursor;
        int dx = cursor.X - drag.Cursor.X, dy = cursor.Y - drag.Cursor.Y;
        if (drag.Bounds.Location == inPlaceAnchor.Location)
        {
            var dpi = VisualTreeHelper.GetDpi(this);
            if (Math.Abs(dx) < SystemParameters.MinimumHorizontalDragDistance * dpi.DpiScaleX &&
                Math.Abs(dy) < SystemParameters.MinimumVerticalDragDistance * dpi.DpiScaleY) return;
        }
        var target = drag.Bounds;
        target.Offset(dx, dy);
        if (target.Location == inPlaceAnchor.Location) return;
        inPlaceAnchor = target;
        Desktop.Place(this, target);
    }

    private void CanvasMove(object sender, MouseEventArgs args)
    {
        if (inPlaceDrag is not null)
        {
            MoveInPlace();
            args.Handled = true;
            return;
        }
        Point point = Clamp(canvas.ToImage(args.GetPosition(canvas)));
        if (start is Point down && args.LeftButton == MouseButtonState.Pressed)
        {
            if (dragOriginal is Annotation original && selected >= 0)
            {
                items[selected] = resizeHandle is AnnotationHandle handle
                    ? original.Resize(handle.Resize(original.Bounds, point - down))
                    : original.Move(point - down);
            }
            else if (tool == AnnotationTool.Crop) cropDraft = CropAt(down, canvas.ToImage(args.GetPosition(canvas)));
            else if (tool == AnnotationTool.Eraser) EraseAt(point);
            else if (tool is AnnotationTool kind) draft = CreateDraft(kind, point);
        }
        else if (tool == AnnotationTool.Number && canvas.ImageRect.Contains(canvas.ToImage(args.GetPosition(canvas))))
        {
            draft = new Annotation(AnnotationTool.Number, new[] { point }, CurrentStyle(AnnotationTool.Number), Number: NextNumber());
        }
        else if (tool == AnnotationTool.Polygon && polygon.Count > 0)
        {
            draft = new Annotation(AnnotationTool.Polygon, polygon.Append(point).ToArray(), CurrentStyle(AnnotationTool.Polygon));
        }

        if (start is null && peekingMaskIndex < 0)
        {
            int nextHovered = canvas.HitBadgeMaskIndex(point);
            if (nextHovered < 0)
            {
                int hit = HitIndex(point);
                if (hit >= 0 && items[hit].IsPrivacyMask) nextHovered = hit;
            }
            hoveredMaskIndex = nextHovered;
        }
        RefreshSurface();
        if (canvas.HitBadgeAction(point) is not null) canvas.Cursor = Cursors.Hand;
        else if (resizeHandle is AnnotationHandle dragging) canvas.Cursor = dragging.RotationFreeCursor;
        else if (dragOriginal is not null) canvas.Cursor = Cursors.SizeAll;
        else if (tool == AnnotationTool.Crop)
        {
            if (originalCrop.HasValue) canvas.Cursor = Cursors.SizeAll;
            else if (start is null && crop is Rect area)
            {
                Point mouse = canvas.ToImage(args.GetPosition(canvas));
                canvas.Cursor = canvas.HitHandle(area, mouse)?.RotationFreeCursor ??
                    (area.Contains(mouse) ? Cursors.SizeAll : Cursors.Cross);
            }
        }
        else if (selected >= 0 && items[selected].Tool != AnnotationTool.Number &&
            canvas.HitHandle(items[selected], point) is AnnotationHandle hovered)
            canvas.Cursor = hovered.RotationFreeCursor;
        else if (start is null && tool != AnnotationTool.Eraser &&
            HitIndex(point) is int over && over >= 0 && (tool != AnnotationTool.Privacy || items[over].IsPrivacyMask))
            canvas.Cursor = Cursors.SizeAll;
    }

    private void CanvasUp(object sender, MouseButtonEventArgs args)
    {
        if (inPlaceDrag is not null)
        {
            MoveInPlace();
            canvas.ReleaseMouseCapture();
            args.Handled = true;
            return;
        }
        if (isPeekHolding)
        {
            isPeekHolding = false;
            double held = peekPressStart is DateTime started ? (DateTime.UtcNow - started).TotalSeconds : 0;
            // 点按切换透视开关；长按 (>= 0.28s) 则松手立即恢复遮罩。
            if (!peekWasActiveOnDown && held >= 0.28)
                peekingMaskIndex = -1;
            peekPressStart = null;
            peekWasActiveOnDown = false;
            canvas.ReleaseMouseCapture();
            RefreshSurface();
            return;
        }
        if (start is not Point down) return;
        Point mouse = canvas.ToImage(args.GetPosition(canvas));
        Point point = Clamp(mouse);
        bool dragged = ((tool == AnnotationTool.Crop ? mouse : point) - down).Length * canvas.Scale >= 2;
        if (tool == AnnotationTool.Number)
        {
            Add(new Annotation(AnnotationTool.Number, new[] { point }, CurrentStyle(AnnotationTool.Number), Number: NextNumber()));
        }
        else if (dragBefore is DocumentState before)
        {
            if (dragOriginal is not null && selected >= 0)
            {
                items[selected] = dragged
                    ? resizeHandle is AnnotationHandle handle ? dragOriginal.Resize(handle.Resize(dragOriginal.Bounds, point - down)) : dragOriginal.Move(point - down)
                    : dragOriginal;
                if (dragged) Remember(before);
            }
            else if (!before.Items.SequenceEqual(items)) Remember(before);
        }
        else if (tool == AnnotationTool.Crop)
        {
            Rect next = CropAt(down, mouse);
            if (dragged && IsArea(next) && crop != next)
            {
                Remember();
                crop = next;
            }
        }
        else if (tool is AnnotationTool.Text or AnnotationTool.Watermark)
        {
            AnnotationTool kind = tool.Value;
            AnnotationStyle style = CurrentStyle(kind);
            var (padX, padY) = AnnotationDrawing.TextPadding(style.FontSize);
            double initWidth = Math.Max(108, style.FontSize * 5.2 + padX * 2);
            double initHeight = Math.Max(34, style.FontSize * 1.45 + padY * 2);
            Rect bounds = dragged
                ? new Rect(down, point)
                : new Rect(new Point(Math.Max(canvas.ImageRect.Left, down.X - initWidth * 0.15),
                                     Math.Max(canvas.ImageRect.Top, down.Y - initHeight / 2)),
                           new Size(initWidth, initHeight));
            bounds = Rect.Intersect(bounds, canvas.ImageRect);
            if (IsArea(bounds))
            {
                var mark = FromRect(kind, bounds, style) with { CapturedAt = CapturedAt };
                if (kind == AnnotationTool.Text || style.Watermark == WatermarkContent.Text) BeginText(mark, -1, autoSized: !dragged);
                else if (style.Watermark != WatermarkContent.Image || style.Logo != null) Add(mark);
                else if (Images.OpenImage(pngOnly: true) is { } logo)
                {
                    styles[kind] = style with { Logo = logo };
                    Add(mark with { Style = styles[kind] });
                }
            }
        }
        else if (dragged && tool is AnnotationTool current && CreateDraft(current, point) is Annotation item)
        {
            if (item.Tool == AnnotationTool.Mosaic && detectMosaic is not null && !scanning &&
                (item.Style.DetectFaces || item.Style.DetectText) && IsArea(item.Bounds))
                _ = DetectMosaic(item);
            else if (!item.IsPrivacyMask || IsArea(item.Bounds)) Add(item);
        }
        else if (tool == AnnotationTool.Magnifier)
            Add(FromRect(AnnotationTool.Magnifier, new Rect(point.X - 50, point.Y - 50, 100, 100), CurrentStyle(AnnotationTool.Magnifier)));

        EndDrag();
        if (tool == AnnotationTool.Number)
            draft = new Annotation(AnnotationTool.Number, new[] { point }, CurrentStyle(AnnotationTool.Number), Number: NextNumber());
        RefreshSurface();
        args.Handled = true;
    }

    private Rect CropAt(Point anchor, Point pointer)
    {
        if (originalCrop is not Rect initial)
            return FitCrop(new Rect(Clamp(anchor), Clamp(pointer)), Math.Sign(pointer.X - anchor.X), Math.Sign(pointer.Y - anchor.Y));
        Vector delta = pointer - anchor;
        Rect image = canvas.ImageRect;
        if (resizeHandle is AnnotationHandle handle)
            return FitCrop(Rect.Intersect(image, handle.Resize(initial, delta)), handle.X, handle.Y);
        return new Rect(Math.Clamp(initial.X + delta.X, image.Left, image.Right - initial.Width),
            Math.Clamp(initial.Y + delta.Y, image.Top, image.Bottom - initial.Height), initial.Width, initial.Height);
    }

    private Rect FitCrop(Rect bounds, int x, int y)
    {
        if (cropRatio == 0 || bounds.IsEmpty) return bounds;
        double width = Math.Min(bounds.Width, bounds.Height * cropRatio), height = width / cropRatio;
        return new Rect(bounds.Left + (bounds.Width - width) * (1 - x) / 2,
            bounds.Top + (bounds.Height - height) * (1 - y) / 2, width, height);
    }

    private void BeginTransform(Point point, int hit, AnnotationHandle? handle = null)
    {
        Select(hit, keepTool: true);
        start = point;
        dragOriginal = items[hit];
        dragBefore = Snapshot();
        resizeHandle = handle;
        draft = null;
        canvas.Cursor = handle?.RotationFreeCursor ?? Cursors.SizeAll;
        canvas.CaptureMouse();
    }

    private Annotation? CreateDraft(AnnotationTool kind, Point point)
    {
        if (start is not Point down || kind is AnnotationTool.Crop or AnnotationTool.Eraser) return null;
        AnnotationStyle style = CurrentStyle(kind);
        if (kind == AnnotationTool.Number) return new Annotation(kind, new[] { point }, style, Number: NextNumber());
        if (kind is AnnotationTool.Pen or AnnotationTool.Highlight or AnnotationTool.PathTag)
        {
            if ((path[^1] - point).Length * canvas.Scale > 0.8 || path.Count == 1) path.Add(point);
            return new Annotation(kind, path.ToArray(), style);
        }
        if (kind is AnnotationTool.Text or AnnotationTool.Watermark)
            return FromRect(AnnotationTool.Rectangle, new Rect(down, point), style with { Pattern = StrokePattern.Dash });
        return new Annotation(kind, new[] { down, point }, style);
    }

    private void EndDrag()
    {
        inPlaceDrag = null;
        start = null;
        dragOriginal = null;
        dragBefore = null;
        resizeHandle = null;
        draft = null;
        cropDraft = null;
        originalCrop = null;
        path.Clear();
        if (canvas.IsMouseCaptured) canvas.ReleaseMouseCapture();
    }

    private void CancelDrag()
    {
        if (dragBefore is DocumentState before) Restore(before);
        EndDrag();
    }

    private void FinishPolygon()
    {
        if (polygon.Count >= 3)
            Add(new Annotation(AnnotationTool.Polygon, polygon.ToArray(), CurrentStyle(AnnotationTool.Polygon)));
        polygon.Clear();
        draft = null;
        RefreshSurface();
    }

    private void Select(int index, bool keepTool = false)
    {
        selected = index;
        if (!keepTool && index >= 0) tool = items[index].Tool;
        UpdateButtons();
    }

    private void Add(Annotation item)
    {
        if (item.IsPrivacyMask) ProtectOriginal?.Invoke();
        Remember();
        items.Add(item);
        if (item.Tool == AnnotationTool.Number && customNextNumber.HasValue)
            customNextNumber = Math.Clamp(item.Number + 1, 1, 999);
        selected = items.Count - 1;
        UpdateButtons();
    }

    private async Task DetectMosaic(Annotation item)
    {
        Rect bounds = Rect.Intersect(item.Bounds, canvas.ImageRect);
        int left = (int)Math.Floor(bounds.Left), top = (int)Math.Floor(bounds.Top);
        int width = (int)Math.Ceiling(bounds.Right) - left, height = (int)Math.Ceiling(bounds.Bottom) - top;
        SetPrivacyScanning(true);
        try
        {
            var image = Images.CropDetached(source, new Int32Rect(left, top, width, height));
            var detections = await detectMosaic!(image, item.Style.DetectFaces, item.Style.DetectText);
            if (!IsLoaded) return;
            var boxes = detections.Select(detection => Rect.Intersect(detection, new Rect(0, 0, width, height)))
                .Where(IsArea).ToArray();
            if (boxes.Length == 0) Add(item);
            else
            {
                Remember();
                foreach (Rect detection in boxes)
                {
                    Rect clipped = detection;
                    clipped.Offset(left, top);
                    items.Add(FromRect(AnnotationTool.Mosaic, clipped, item.Style));
                }
                selected = items.Count - 1;
            }
        }
        catch (Exception)
        {
            if (IsLoaded) Add(item);
        }
        finally
        {
            if (IsLoaded) SetPrivacyScanning(false);
        }
    }

    private void EraseAt(Point point)
    {
        int index = HitIndex(point);
        if (index < 0) return;
        items.RemoveAt(index);
        selected = -1;
    }

    private int HitIndex(Point point) => items.FindLastIndex(item => item.Hit(point, 5 / canvas.Scale));

    private Point Clamp(Point point) => new(Math.Clamp(point.X, 0, canvas.ImageRect.Width),
                                            Math.Clamp(point.Y, 0, canvas.ImageRect.Height));

    private static Annotation FromRect(AnnotationTool kind, Rect rect, AnnotationStyle style)
        => new(kind, new[] { rect.TopLeft, rect.BottomRight }, style);

    private DocumentState Snapshot() => new(items.ToArray(), crop, candidates.ToArray(), ignoredPrivacyBounds.ToArray(), customNextNumber);

    private void Remember(DocumentState? state = null)
    {
        undo.Push(state ?? Snapshot());
        redo.Clear();
    }

    private void Restore(DocumentState state)
    {
        items.Clear();
        items.AddRange(state.Items);
        candidates.Clear();
        candidates.AddRange(state.Candidates);
        ignoredPrivacyBounds.Clear();
        ignoredPrivacyBounds.AddRange(state.Ignored);
        crop = state.Crop;
        customNextNumber = state.CustomNextNumber;
        selected = -1;
    }

    private void TraverseHistory(Stack<DocumentState> from, Stack<DocumentState> to)
    {
        FinishText(save: true);
        if (!from.TryPop(out DocumentState? previous)) return;
        to.Push(Snapshot());
        Restore(previous);
        RefreshSurface();
    }

    private void HandleKey(object sender, KeyEventArgs args)
    {
        if (inline is not null) return;
        if (stylePopup?.IsOpen == true)
        {
            if (args.Key == Key.Escape)
            {
                CloseStylePopup();
                args.Handled = true;
            }
            return;
        }
        if (OperationShortcut.Match(Shortcuts.FromEvent(args), operationHotkeys) is { } action &&
            RunOperationShortcut(action, args.IsRepeat))
        {
            args.Handled = true;
            return;
        }
        if (args.Key == Key.Escape)
        {
            if (inPlaceDrag is { } drag)
            {
                EndDrag();
                inPlaceAnchor = drag.Bounds;
                Desktop.Place(this, inPlaceAnchor);
            }
            else if (start is not null) CancelDrag();
            else if (polygon.Count > 0) { polygon.Clear(); draft = null; }
            else if (tool == AnnotationTool.Crop)
            {
                if (crop is not null) { Remember(); crop = null; }
                tool = null;
            }
            else if (selected >= 0) Select(-1);
            else Close();
        }
        else if (args.Key == Key.Enter && polygon.Count > 0) FinishPolygon();
        else if (args.Key == Key.Enter && tool == AnnotationTool.Crop && crop is not null)
        {
            tool = null;
        }
        else if (args.Key == Key.Enter && inPlaceMode)
        {
            args.Handled = true;
            Confirm();
            return;
        }
        else if (args.Key is (Key.Delete or Key.Back) && selected >= 0)
        {
            Remember();
            var removed = items[selected];
            items.RemoveAt(selected);
            if (removed.Tool == AnnotationTool.Number && customNextNumber == removed.Number + 1)
                customNextNumber = Math.Clamp(removed.Number, 1, 999);
            Select(-1);
        }
        else return;
        args.Handled = true;
        RefreshSurface();
    }

    private bool RunOperationShortcut(OperationShortcut action, bool repeat)
    {
        Action<BitmapSource>? output = action.Output switch
        {
            CaptureAction.Copy => copy,
            CaptureAction.Save => save,
            CaptureAction.Pin when !longShotLayout => pin,
            _ => null
        };
        if (output is not null) { if (!repeat) Export(output); }
        else if (action == OperationShortcut.Undo) TraverseHistory(undo, redo);
        else if (action == OperationShortcut.Redo) TraverseHistory(redo, undo);
        else if (longShotLayout) return false;
        else if (action == OperationShortcut.ZoomIn) ZoomCanvas(ZoomStep);
        else if (action == OperationShortcut.ZoomOut) ZoomCanvas(1 / ZoomStep);
        else if (action == OperationShortcut.FitImage) ZoomCanvas(null);
        else if (action.Tool is { } annotation) { if (!repeat) PickTool(annotation); }
        else return false;
        return true;
    }

    private void BeginText(Annotation item, int index, bool autoSized = false)
    {
        inlineTag = item;
        inlineAutoSized = autoSized;
        textIndex = index;
        var input = new TextBox
        {
            Text = item.Text,
            AcceptsReturn = true,
            TextWrapping = TextWrapping.Wrap,
            BorderThickness = new Thickness(1.25),
            VerticalContentAlignment = VerticalAlignment.Center,
            VerticalScrollBarVisibility = ScrollBarVisibility.Hidden,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Hidden,
            Template = InlineTextTemplate()
        };
        AutomationProperties.SetName(input, "文字标注");
        bool composing = false;
        TextCompositionManager.AddPreviewTextInputStartHandler(input, (_, args) =>
            composing = args.TextComposition.AutoComplete == TextCompositionAutoComplete.Off);
        TextCompositionManager.AddPreviewTextInputUpdateHandler(input, (_, args) =>
            composing = args.TextComposition.CompositionText.Length > 0 || args.TextComposition.SystemCompositionText.Length > 0);
        TextCompositionManager.AddPreviewTextInputHandler(input, (_, _) => composing = false);
        input.LostKeyboardFocus += (_, _) => composing = false;
        input.TextChanged += (_, _) => UpdateInlineAutoBounds();
        input.PreviewKeyDown += (_, args) =>
        {
            if (composing || args.Key == Key.ImeProcessed) return;
            if (args.Key == Key.Escape) { FinishText(save: false); args.Handled = true; }
            if (args.Key == Key.Enter && Keyboard.Modifiers.HasFlag(ModifierKeys.Control))
                { FinishText(save: true); args.Handled = true; }
        };
        inline = input;
        textLayer.IsHitTestVisible = true;
        textLayer.Children.Add(input);
        PositionTextBox();
        input.Focus();
        input.CaretIndex = input.Text.Length;
        RefreshSurface();
    }

    private static ControlTemplate InlineTextTemplate()
    {
        var border = new FrameworkElementFactory(typeof(Border)) { Name = "InlineShell" };
        border.SetValue(Border.CornerRadiusProperty, new CornerRadius(8));
        border.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
        border.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
        border.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));
        border.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
        border.SetValue(UIElement.EffectProperty, new DropShadowEffect
        {
            Color = Colors.Black,
            BlurRadius = 12,
            ShadowDepth = 2,
            Direction = 270,
            Opacity = 0.16
        });
        var host = new FrameworkElementFactory(typeof(ScrollViewer)) { Name = "PART_ContentHost" };
        host.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
        border.AppendChild(host);
        return new ControlTemplate(typeof(TextBox)) { VisualTree = border };
    }

    private void UpdateInlineAutoBounds()
    {
        if (!inlineAutoSized || inline is not TextBox input || inlineTag is not Annotation item) return;
        Rect bounds = item.Bounds;
        var (padX, padY) = AnnotationDrawing.TextPadding(item.Style.FontSize);
        double maxImageW = Math.Max(108, canvas.ImageRect.Right - bounds.X);
        string sample = string.IsNullOrEmpty(input.Text) ? "输入文字" : input.Text;
        var measured = AnnotationDrawing.MeasureText(item, sample, Brushes.Black, Math.Max(20, maxImageW - padX * 2));
        double desiredW = Math.Clamp(measured.WidthIncludingTrailingWhitespace + padX * 2 + 12,
            Math.Max(108, item.Style.FontSize * 4.5 + padX * 2), maxImageW);
        double desiredH = Math.Clamp(measured.Height + padY * 2 + 4,
            Math.Max(34, item.Style.FontSize * 1.45 + padY * 2), Math.Max(34, canvas.ImageRect.Bottom - bounds.Y));
        Rect next = new(bounds.X, bounds.Y, desiredW, desiredH);
        if (Math.Abs(next.Width - bounds.Width) > 1 || Math.Abs(next.Height - bounds.Height) > 1)
        {
            inlineTag = FromRect(item.Tool, next, item.Style) with { Text = item.Text, CapturedAt = item.CapturedAt };
            PositionTextBox();
        }
    }

    private void PositionTextBox()
    {
        if (inline is not TextBox input || inlineTag is not Annotation item) return;
        Rect bounds = item.Bounds;
        Point topLeft = canvas.ToWindow(bounds.TopLeft);
        Canvas.SetLeft(input, topLeft.X);
        Canvas.SetTop(input, topLeft.Y);
        var (padX, padY) = AnnotationDrawing.TextPadding(item.Style.FontSize);
        input.Padding = new Thickness(Math.Max(5, padX * canvas.Scale), Math.Max(3, padY * canvas.Scale),
            Math.Max(5, padX * canvas.Scale), Math.Max(3, padY * canvas.Scale));
        input.Width = Math.Max(48, bounds.Width * canvas.Scale);
        input.MinHeight = Math.Max(28, bounds.Height * canvas.Scale);
        input.MaxHeight = Math.Max(input.MinHeight, canvas.ActualHeight - topLeft.Y);
        input.FontSize = Math.Max(10, item.Style.FontSize * canvas.Scale);
        input.FontFamily = new FontFamily(item.Style.FontFamily);
        input.FontWeight = item.Style.Bold ? FontWeights.Bold : FontWeights.Normal;
        input.FontStyle = item.Style.Italic ? FontStyles.Italic : FontStyles.Normal;
        var decorations = new TextDecorationCollection();
        if (item.Style.Underline) decorations.Add(TextDecorations.Underline);
        if (item.Style.Strikethrough) decorations.Add(TextDecorations.Strikethrough);
        input.TextDecorations = decorations;
        input.TextAlignment = item.Style.Alignment;
        input.VerticalContentAlignment = VerticalAlignment.Center;
        var ink = AnnotationDrawing.Brush(item.Style.Color);
        input.Foreground = ink;
        input.CaretBrush = ink;
        byte inkLuma = (byte)((item.Style.Color.R * 299 + item.Style.Color.G * 587 + item.Style.Color.B * 114) / 1000);
        input.Background = item.Style.TextBackground is Color bg
            ? AnnotationDrawing.Brush(bg)
            : AnnotationDrawing.Brush(inkLuma > 185 ? Color.FromRgb(24, 28, 36) : Colors.White, 0.72);
        input.BorderBrush = AnnotationDrawing.Brush(Color.FromArgb(190, 59, 130, 246));
    }

    private void FinishText(bool save)
    {
        if (inline is not TextBox input || inlineTag is not Annotation item) return;
        int index = textIndex;
        bool wasAutoSized = inlineAutoSized;
        inline = null;
        inlineTag = null;
        inlineAutoSized = false;
        textIndex = -1;
        textLayer.Children.Remove(input);
        textLayer.IsHitTestVisible = false;
        if (save && !string.IsNullOrWhiteSpace(input.Text) && (index < 0 || item.Text != input.Text || item.Style != items[index].Style))
        {
            var (padX, padY) = AnnotationDrawing.TextPadding(item.Style.FontSize);
            Rect bounds = item.Bounds;
            double maxW = Math.Max(20, canvas.ImageRect.Right - bounds.X);
            var measured = AnnotationDrawing.MeasureText(item, input.Text, Brushes.Black,
                Math.Max(20, (wasAutoSized ? maxW : bounds.Width) - padX * 2));
            if (wasAutoSized)
            {
                bounds.Width = Math.Clamp(measured.WidthIncludingTrailingWhitespace + padX * 2 + 4, 24, maxW);
                bounds.Height = Math.Clamp(measured.Height + padY * 2 + 2, item.Style.FontSize * 1.3 + padY * 2,
                    Math.Max(24, canvas.ImageRect.Bottom - bounds.Y));
            }
            else
            {
                double height = Math.Max(bounds.Height, measured.Height + padY * 2 + 2);
                bounds.Height = Math.Min(height, canvas.ImageRect.Bottom - bounds.Y);
            }
            Annotation edited = FromRect(item.Tool, bounds, item.Style) with { Text = input.Text, CapturedAt = item.CapturedAt };
            if (index < 0) Add(edited);
            else { Remember(); items[index] = edited; }
        }
        canvas.Focus();
        RefreshSurface();
    }

    private void RefreshSurface()
    {
        canvas.Items = items;
        canvas.Draft = draft;
        canvas.Crop = crop;
        canvas.DraftCrop = cropDraft;
        canvas.IsCropping = tool == AnnotationTool.Crop;
        canvas.Selected = selected;
        canvas.Editing = textIndex;
        canvas.HoveredMask = hoveredMaskIndex;
        canvas.PeekingMask = peekingMaskIndex;
        canvas.RevealBadgesUntil = badgeRevealUntil;
        canvas.Candidates = candidates;
        canvas.SelectedCandidate = focusedCandidate;
        canvas.InvalidateVisual();
        canvas.Cursor = inPlaceMode && tool is null ? Cursors.SizeAll :
            tool == AnnotationTool.Number && draft is not null ? Cursors.None :
            tool == AnnotationTool.Text ? Cursors.IBeam : tool is null ? Cursors.Arrow : Cursors.Cross;
        status.Visibility = showStatus || transientNotice is not null ? Visibility.Visible : Visibility.Collapsed;
        review.Content = $"待打码 {candidates.Count}";
        review.Visibility = showStatus && candidates.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        stop.Visibility = showStatus && scanning && stopScan is not null ? Visibility.Visible : Visibility.Collapsed;
        statusLabel.Text = transientNotice ?? scanProgress ?? (scanning ? "正在扫描图片…" :
            items.Count(item => item.IsPrivacyMask) is int masked && masked > 0 ? $"已打码 {masked} 处" :
            candidates.Count > 0 ? "请选择要遮盖的内容" : "未识别到敏感内容");
        UpdateButtons();
    }

    private void ApplyCandidate(PendingRedaction candidate)
    {
        Remember();
        candidates.Remove(candidate);
        knownPrivacyBounds.Add(candidate.Bounds);
        focusedCandidate = null;
        items.Add(FromRect(AnnotationTool.Privacy, candidate.Bounds, CurrentStyle(AnnotationTool.Privacy)) with { Text = candidate.Label });
        selected = items.Count - 1;
        RefreshSurface();
    }

    private void ShowReview()
    {
        var panel = new StackPanel { Width = 276, Margin = new Thickness(11) };
        var header = new DockPanel { Margin = new Thickness(0, 0, 0, 7) };
        var popup = new Popup
        {
            PlacementTarget = review, Placement = PlacementMode.Bottom, AllowsTransparency = true, StaysOpen = false,
            Child = new Border { Background = palette.Panel, BorderBrush = palette.Border,
                BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(10), Child = panel }
        };
        var apply = OptionAction("全部打码", () =>
        {
            var pending = candidates.ToArray();
            Remember();
            candidates.Clear();
            focusedCandidate = null;
            foreach (PendingRedaction candidate in pending)
            {
                knownPrivacyBounds.Add(candidate.Bounds);
                items.Add(FromRect(AnnotationTool.Privacy, candidate.Bounds, CurrentStyle(AnnotationTool.Privacy)) with { Text = candidate.Label });
            }
            RefreshSurface();
            popup.IsOpen = false;
        }, closePopup: false);
        DockPanel.SetDock(apply, Dock.Right);
        header.Children.Add(apply);
        header.Children.Add(new TextBlock { Text = "待打码", Foreground = palette.Foreground, FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center });
        panel.Children.Add(header);
        var rows = new StackPanel();
        panel.Children.Add(new ScrollViewer { MaxHeight = 220, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Content = rows });
        foreach (PendingRedaction candidate in candidates)
        {
            var row = new DockPanel();
            void RemoveRow() { rows.Children.Remove(row); if (rows.Children.Count == 0) popup.IsOpen = false; }
            var locate = OptionAction("定位", () =>
            {
                focusedCandidate = candidate.Id;
                var bounds = new Rect(canvas.ToWindow(candidate.Bounds.TopLeft), canvas.ToWindow(candidate.Bounds.BottomRight));
                bounds.Inflate(14, 14);
                canvas.BringIntoView(bounds);
                RefreshSurface();
                popup.IsOpen = false;
            }, closePopup: false);
            var mask = OptionAction("打码", () => { ApplyCandidate(candidate); RemoveRow(); }, closePopup: false);
            var ignore = OptionAction("×", () =>
            {
                Remember();
                candidates.Remove(candidate);
                knownPrivacyBounds.Add(candidate.Bounds);
                ignoredPrivacyBounds.Add(candidate.Bounds);
                if (focusedCandidate == candidate.Id) focusedCandidate = null;
                RefreshSurface();
                RemoveRow();
            }, closePopup: false);
            ignore.ToolTip = $"忽略{candidate.Label}";
            foreach (var button in new[] { ignore, mask, locate })
            {
                DockPanel.SetDock(button, Dock.Right);
                row.Children.Add(button);
            }
            row.Children.Add(new TextBlock { Text = candidate.Label, TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center, Foreground = palette.Foreground });
            rows.Children.Add(row);
        }
        popup.IsOpen = true;
    }
}
