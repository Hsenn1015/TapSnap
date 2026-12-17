using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;
using DrawingRect = System.Drawing.Rectangle;
using DrawingPoint = System.Drawing.Point;

namespace TapSnap.Windows;

internal sealed record Selection(BitmapSource Image, DrawingRect ScreenRegion, CaptureAction Action)
{
    public DateTime CapturedAt { get; init; } = DateTime.Now;
    public AnnotationTool? InitialTool { get; init; }
    public bool RequiresPrivacy { get; init; }
    public string? SourceAppName { get; init; }
}

internal sealed class SelectionWindow : Window
{
    private BitmapSource? screenshot;
    private readonly DrawingRect monitor;
    private readonly CaptureAction action;
    private readonly bool windowsOnly;
    private readonly Settings settings;
    private readonly CaptureSession session;
    private readonly Canvas canvas = new() { Background = Brushes.Transparent };
    private readonly Image backgroundImage;
    private readonly Path shade = new() { Fill = SnapTheme.Brush(0, 89), IsHitTestVisible = false };
    private readonly SelectionBorder border;
    private readonly TextBlock dimensions = new() { Foreground = Brushes.White, FontSize = 11 };
    private readonly Border colorSwatch = new()
    {
        Width = 10, Height = 10, CornerRadius = new CornerRadius(2),
        BorderThickness = new Thickness(0.8), BorderBrush = SnapTheme.Brush(0xffffffu, 170),
        Margin = new Thickness(0, 0, 4, 0), VerticalAlignment = VerticalAlignment.Center
    };
    private readonly TextBlock hex = new() { Foreground = Brushes.White, FontSize = 10, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock colorHint = new()
    {
        Text = "C 复制 · Shift 切换", Foreground = SnapTheme.Brush(0xffffffu, 178), FontSize = 9,
        HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 1, 0, 0)
    };
    private readonly Border tag;
    private readonly Border toolbar;
    private readonly Panel buttons;
    private readonly SnapPalette palette;
    private readonly bool copyOnConfirm;
    private int dockWidthKey = -1;
    private bool minimalToolbarExpanded;
    private bool ShowsEditorDock => action is CaptureAction.Edit or CaptureAction.Privacy;
    private bool ShowsLongShotChoices => action is CaptureAction.LongShot or CaptureAction.HorizontalLongShot;
    private bool ConfirmsOnRelease => action is CaptureAction.QuickCapture or CaptureAction.QuickOcr or CaptureAction.QuickTranslate;
    private bool CanEditSizeLabel => settings.ShowSelectionSize && locked && !windowsOnly && !ConfirmsOnRelease;
    private readonly Border sizeEditor;
    private readonly TextBox widthInput;
    private readonly TextBox heightInput;
    private readonly Border lens;
    private readonly Image zoomed = new() { Width = 108, Height = 108, Stretch = Stretch.Fill };
    private static readonly int[] MagnifierSampleSides = [11, 15, 21, 31];
    private int magnifierZoomIndex = 2;
    private readonly byte[] pixel = new byte[4];
    private bool hasSampledPixel;
    private DrawingPoint lastPointer;
    private DrawingPoint? start;
    private DrawingRect? region;
    private DrawingRect? original;
    private DrawingRect? snapPreview;
    private DrawingRect? pressedSnap;
    private IReadOnlyList<DrawingRect> snapChain = [];
    private int snapChainIndex = -1;
    private DrawingPoint? wheelSnapAnchor;
    private DrawingPoint? lastElementLookupPoint;
    private IntPtr selectedWindow;
    private int handle = -1;
    private bool locked;
    private bool showsToolbar = true;
    private bool closed;
    private bool rightClickCancel;
    private int snapGeneration;

    private SelectionWindow(DrawingRect monitor, BitmapSource screenshot, CaptureAction action, bool windowsOnly,
        Settings settings, CaptureSession session, bool preset)
    {
        this.monitor = monitor;
        this.screenshot = screenshot;
        this.action = action;
        this.windowsOnly = windowsOnly;
        this.settings = settings;
        this.session = session;
        copyOnConfirm = action == CaptureAction.Edit && !preset;
        palette = SnapPalette.For(settings.DarkTheme);
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        Cursor = Cursors.Cross;
        Background = Brushes.Black;
        Content = canvas;
        Focusable = true;
        WindowStartupLocation = WindowStartupLocation.Manual;
        double initialScale = Math.Max(1.0, Desktop.ScaleForMonitor(monitor));
        Left = monitor.Left / initialScale;
        Top = monitor.Top / initialScale;
        Width = monitor.Width / initialScale;
        Height = monitor.Height / initialScale;

        backgroundImage = new Image { Source = screenshot, Stretch = Stretch.Fill, IsHitTestVisible = false, Width = Width, Height = Height };
        canvas.Children.Add(backgroundImage);
        canvas.Children.Add(shade);
        border = new SelectionBorder(settings.SelectionBorder, settings.SelectionBorderMotion, settings.SelectionBorderPalette)
        {
            Width = Width,
            Height = Height
        };
        canvas.Children.Add(border);

        tag = Badge(dimensions);
        tag.IsHitTestVisible = false;
        tag.ToolTip = "点击输入精确像素宽高";
        tag.MouseLeftButtonDown += (_, e) =>
        {
            if (!CanEditSizeLabel || region is not { } current) return;
            e.Handled = true;
            OpenSizeEditor(current);
        };
        canvas.Children.Add(tag);

        widthInput = new TextBox
        {
            Width = 52, Height = 22, FontSize = 11.5, Padding = new Thickness(4, 1, 4, 1),
            HorizontalContentAlignment = HorizontalAlignment.Right, VerticalContentAlignment = VerticalAlignment.Center
        };
        heightInput = new TextBox
        {
            Width = 52, Height = 22, FontSize = 11.5, Padding = new Thickness(4, 1, 4, 1),
            HorizontalContentAlignment = HorizontalAlignment.Right, VerticalContentAlignment = VerticalAlignment.Center
        };
        var sizeApply = new Button
        {
            Content = "确定", Height = 22, Padding = new Thickness(8, 0, 8, 0), Margin = new Thickness(4, 0, 0, 0),
            FontSize = 11, Cursor = Cursors.Hand
        };
        sizeApply.SetResourceReference(StyleProperty, "SnapPrimary");
        sizeApply.Click += (_, _) => CommitSizeEditor();
        void HandleSizeEditorKey(object _, KeyEventArgs ke)
        {
            if (ke.Key == Key.Enter) { ke.Handled = true; CommitSizeEditor(); }
            else if (ke.Key == Key.Escape) { ke.Handled = true; CloseSizeEditor(); }
        }
        widthInput.PreviewKeyDown += HandleSizeEditorKey;
        heightInput.PreviewKeyDown += HandleSizeEditorKey;
        var sizeRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        sizeRow.Children.Add(widthInput);
        sizeRow.Children.Add(new TextBlock
        {
            Text = " × ", Foreground = Brushes.White, FontSize = 11.5, VerticalAlignment = VerticalAlignment.Center
        });
        sizeRow.Children.Add(heightInput);
        sizeRow.Children.Add(sizeApply);
        sizeEditor = new Border
        {
            Background = SnapTheme.Brush(0x1c1f26u, 244),
            BorderBrush = SnapTheme.Brush(0xffffffu, 56),
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(7),
            Padding = new Thickness(6, 4, 6, 4),
            Child = sizeRow,
            Visibility = Visibility.Collapsed,
            Cursor = Cursors.Arrow
        };
        sizeEditor.MouseLeftButtonDown += (_, e) => e.Handled = true;
        canvas.Children.Add(sizeEditor);
        buttons = ShowsEditorDock ? new StackPanel { Orientation = Orientation.Horizontal } : new WrapPanel();
        toolbar = Badge(buttons);
        if (ShowsEditorDock)
        {
            toolbar.Background = Brushes.Transparent;
            toolbar.BorderThickness = new Thickness(0);
            toolbar.Padding = new Thickness(0);
            toolbar.CornerRadius = new CornerRadius(0);
            AutomationProperties.SetName(toolbar, "标注工具栏");
        }
        else
        {
            if (ShowsLongShotChoices)
            {
                AutomationProperties.SetName(toolbar, "长截图方向");
                buttons.Children.Add(Choice("取消", "取消框选（Esc）", null));
                bool vertical = action == CaptureAction.LongShot;
                buttons.Children.Add(Choice("纵向长截", vertical ? "向下滚动截取长图（Enter）" : "向下滚动截取长图",
                    CaptureAction.LongShot, primary: vertical));
                buttons.Children.Add(Choice("横向长截", vertical ? "向右滚动截取长图" : "向右滚动截取长图（Enter）",
                    CaptureAction.HorizontalLongShot, primary: !vertical));
                toolbar.Padding = new Thickness(3);
            }
            else
            {
                buttons.Children.Add(Choice("取消 ⎋", "取消框选 Esc", null));
                buttons.Children.Add(Choice(action switch
                {
                    CaptureAction.Record => "开始录屏", CaptureAction.Pin => "贴图 ↵",
                    CaptureAction.QuickTranslate => "秒译 ↵", _ => "确认 ↵"
                }, "确认当前选区 ↵", action, primary: true));
                toolbar.Padding = new Thickness(6, 4, 6, 4);
            }
            ToolbarStyleChrome.StyleActionChoiceBar(toolbar, settings.ToolbarStyle, settings.DarkTheme);
            toolbar.Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 16, ShadowDepth = 3, Direction = 270, Opacity = .34 };
        }
        toolbar.Cursor = Cursors.Arrow;
        toolbar.MouseLeftButtonDown += (_, e) => e.Handled = true;
        canvas.Children.Add(toolbar);

        var zoomGrid = new Grid();
        zoomGrid.Children.Add(zoomed);
        var crosshair = SelectionBorder.BrushFor(0xff453a, .85);
        zoomGrid.Children.Add(new Border { Width = 1, Background = crosshair, HorizontalAlignment = HorizontalAlignment.Center });
        zoomGrid.Children.Add(new Border { Height = 1, Background = crosshair, VerticalAlignment = VerticalAlignment.Center });
        var samples = new StackPanel();
        samples.Children.Add(new Border { Child = zoomGrid, BorderThickness = new Thickness(1), BorderBrush = Brushes.White });
        var colorRow = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            HorizontalAlignment = HorizontalAlignment.Center,
            Margin = new Thickness(0, 3, 0, 0)
        };
        colorRow.Children.Add(colorSwatch);
        colorRow.Children.Add(hex);
        samples.Children.Add(colorRow);
        samples.Children.Add(colorHint);
        lens = Badge(samples);
        lens.Padding = new Thickness(5, 5, 5, 4);
        lens.IsHitTestVisible = false;
        RenderOptions.SetBitmapScalingMode(zoomed, BitmapScalingMode.NearestNeighbor);
        canvas.Children.Add(lens);

        SourceInitialized += (_, _) =>
        {
            Desktop.DisableTransitions(this);
            Desktop.Place(this, monitor);
            var handle = new WindowInteropHelper(this).Handle;
            HwndSource.FromHwnd(handle)?.AddHook(ActivateOnClick);
        };
        Loaded += (_, _) =>
        {
            Desktop.Place(this, monitor);
            var pointer = Desktop.Cursor;
            if (monitor.Contains(pointer) && !locked)
            {
                lastPointer = pointer;
                if (windowsOnly) SnapWindow(pointer);
                else if (settings.AutoSnapSelection) UpdateHoverSnap(pointer);
                if (settings.ShowMagnifier && !windowsOnly) ShowMagnifier(pointer);
            }
            Update();
        };
        SizeChanged += (_, _) =>
        {
            backgroundImage.Width = border.Width = ActualWidth;
            backgroundImage.Height = border.Height = ActualHeight;
            Update();
        };
        Closed += (_, _) => { closed = true; ReleaseCaptureResources(); session.End(); };
        canvas.MouseLeftButtonDown += Begin;
        canvas.MouseMove += Move;
        canvas.MouseLeftButtonUp += End;
        PreviewMouseWheel += HandleMouseWheel;
        canvas.LostMouseCapture += (_, _) =>
        {
            if (!start.HasValue) return;
            start = null;
            region = original;
            original = null;
            locked = region.HasValue;
            PublishSelection();
        };
        canvas.MouseLeave += (_, _) =>
        {
            lens.Visibility = Visibility.Collapsed;
            if (!locked && !start.HasValue && !windowsOnly && snapPreview.HasValue)
            {
                ClearSnapPreview();
                Update();
            }
        };
        PreviewMouseRightButtonDown += (_, e) =>
        {
            if (session.Finishing) return;
            if (sizeEditor.Visibility == Visibility.Visible && e.OriginalSource is DependencyObject source &&
                IsInside(source, sizeEditor))
                return;
            rightClickCancel = true;
            e.Handled = true;
        };
        PreviewMouseRightButtonUp += (_, e) =>
        {
            if (!rightClickCancel) return;
            rightClickCancel = false;
            e.Handled = true;
            if (session.Finishing) return;
            if (canvas.IsMouseCaptured)
            {
                start = null;
                canvas.ReleaseMouseCapture();
            }
            session.End();
        };
        PreviewKeyDown += (_, e) =>
        {
            var actualKey = e.Key == Key.System ? e.SystemKey : e.Key;
            if (sizeEditor.Visibility == Visibility.Visible)
            {
                if (actualKey == Key.Escape) { e.Handled = true; CloseSizeEditor(); }
                return;
            }
            if (actualKey == Key.Escape) { e.Handled = true; session.End(); return; }
            if (actualKey == Key.Tab && action == CaptureAction.QuickTranslate)
            {
                e.Handled = true;
                CycleQuickTranslateTarget();
                return;
            }
            if (start.HasValue || session.Finishing) return;

            // 按 Tab 一键选中当前屏幕全屏（默认不含任务栏工作区）；已锁定全屏时再按 Tab 可在「不含任务栏 / 含任务栏」间切换。
            if (!windowsOnly && actualKey == Key.Tab && Keyboard.Modifiers == ModifierKeys.None && !e.IsRepeat)
            {
                var workArea = System.Windows.Forms.Screen.FromRectangle(monitor).WorkingArea;
                if (region is null && !locked)
                {
                    e.Handled = true;
                    ClearSnapPreview();
                    region = SelectionGeometry.TabFullScreenRegion(monitor, workArea);
                    locked = true;
                    PublishSelection();
                    if (ConfirmsOnRelease) _ = Finish(action);
                    return;
                }
                if (locked && !ConfirmsOnRelease && region is { } current)
                {
                    var toggled = SelectionGeometry.TabFullScreenRegion(monitor, workArea, current);
                    if (toggled != current)
                    {
                        e.Handled = true;
                        region = toggled;
                        PublishSelection();
                        return;
                    }
                }
            }

            // 待选状态：按 Shift 切换取色格式（HEX / RGB / HSL / HSV），按 C 复制当前色值并结束。
            if (region is null && !locked && !windowsOnly)
            {
                if (actualKey is Key.LeftShift or Key.RightShift && !e.IsRepeat)
                {
                    e.Handled = true;
                    session.ColorFormat = SelectionColorPicker.Next(session.ColorFormat);
                    var currentCursor = Desktop.Cursor;
                    if (monitor.Contains(currentCursor))
                        ShowMagnifier(currentCursor);
                    else if (hasSampledPixel)
                        UpdateColorDisplay();
                    return;
                }
                if (actualKey == Key.C && Keyboard.Modifiers == ModifierKeys.None && !e.IsRepeat)
                {
                    var currentCursor = Desktop.Cursor;
                    if (monitor.Contains(currentCursor))
                    {
                        SamplePixelAt(currentCursor);
                        string formatted = SelectionColorPicker.Format(pixel[2], pixel[1], pixel[0], session.ColorFormat);
                        try
                        {
                            Clipboard.SetText(formatted);
                            session.CopiedColor = formatted;
                        }
                        catch (ExternalException) { }
                        e.Handled = true;
                        session.End();
                        return;
                    }
                }
            }

            // 尚未框选时按 R 恢复上次选区（已有选区后再按 R 仍走矩形标注快捷键）。
            if (region is null && !windowsOnly && !ConfirmsOnRelease &&
                actualKey == Key.R && Keyboard.Modifiers == ModifierKeys.None &&
                session.LastSelection is { Width: >= 2, Height: >= 2 } previous)
            {
                var restored = DrawingRect.Intersect(session.Bounds, previous);
                if (restored.Width >= 2 && restored.Height >= 2)
                {
                    e.Handled = true;
                    ClearSnapPreview();
                    region = restored;
                    locked = true;
                    PublishSelection();
                    return;
                }
            }

            // 方向键按 1px / 10px（Shift）微调选区位置；Alt + 方向键以左上角为锚点精确增减宽高。
            if (locked && region is { } currentRect && !windowsOnly && !ConfirmsOnRelease &&
                actualKey is Key.Left or Key.Right or Key.Up or Key.Down)
            {
                int step = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) ? 10 : 1;
                bool resize = Keyboard.Modifiers.HasFlag(ModifierKeys.Alt);
                int dx = actualKey == Key.Left ? -step : actualKey == Key.Right ? step : 0;
                int dy = actualKey == Key.Up ? -step : actualKey == Key.Down ? step : 0;
                region = SelectionGeometry.Nudge(currentRect, session.Bounds, dx, dy, resize);
                e.Handled = true;
                PublishSelection();
                return;
            }

            var operation = ShowsEditorDock ? OperationShortcut.Match(Shortcuts.FromEvent(e), settings.OperationHotkeys) : null;
            if (locked && region.HasValue && operation?.Tool is { } tool)
            {
                e.Handled = true;
                if (!e.IsRepeat) _ = Finish(CaptureAction.Edit, tool);
                return;
            }
            CaptureAction? output = operation?.Output;
            if (output is null && actualKey != Key.Enter) return;
            e.Handled = true;
            if (region.HasValue && (output is null || !e.IsRepeat))
                _ = Finish(output ?? (copyOnConfirm ? CaptureAction.Confirm : action));
            else if (region is null && output is null) session.End();
        };
    }

    private static IntPtr ActivateOnClick(IntPtr hwnd, int message, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (message != 0x0021) return IntPtr.Zero; // WM_MOUSEACTIVATE
        handled = true;
        return new IntPtr(1); // MA_ACTIVATE also delivers the initiating mouse press.
    }

    private sealed class CaptureSession
    {
        public readonly DispatcherFrame Frame = new();
        public readonly List<SelectionWindow> Windows = [];
        public IReadOnlyList<(IntPtr Handle, DrawingRect Bounds)> VisibleWindows = [];
        public DrawingRect Bounds;
        public DrawingRect? LastSelection;
        public string? SourceAppName;
        public ColorCopyFormat ColorFormat = ColorCopyFormat.Hex;
        public string? CopiedColor;
        public readonly DateTime CapturedAt = DateTime.Now;
        public Selection? Result;
        public bool Finishing;
        public bool Ended;

        public void End()
        {
            Ended = true;
            Frame.Continue = false;
        }

        public void ClearOthers(SelectionWindow owner)
        {
            foreach (var window in Windows)
            {
                if (window == owner) continue;
                window.CloseSizeEditor();
                window.region = null;
                window.locked = false;
                window.ClearSnapPreview();
                window.Update();
            }
        }
    }

    public static Selection? Select(CaptureAction action, Settings settings, bool windowsOnly = false, bool preset = false,
        DrawingRect? lastSelection = null, string? sourceAppName = null, Action<Selection, Action>? handoff = null,
        Action<string>? onColorCopied = null)
    {
        var session = new CaptureSession { LastSelection = lastSelection, SourceAppName = sourceAppName };
        var screens = Desktop.Monitors();
        if (screens.Count == 0) return null;
        session.Bounds = screens.Select(screen => screen.Bounds).Aggregate(DrawingRect.Union);
        session.VisibleWindows = Desktop.VisibleWindows(IntPtr.Zero);
        bool includePins = settings.IncludePinsInScreenshots && action is not (CaptureAction.LongShot or CaptureAction.HorizontalLongShot or CaptureAction.Record);
        var images = Desktop.CaptureDesktop(screens.Select(screen => screen.Bounds).ToArray(), settings.HideDesktopIcons, includePins);
        bool dismissed = false;
        void Dismiss()
        {
            if (dismissed) return;
            dismissed = true;
            foreach (var window in session.Windows.ToArray())
            {
                if (!window.closed)
                {
                    window.Hide();
                    window.Close();
                }
                window.ReleaseCaptureResources();
            }
            session.Windows.Clear();
            session.VisibleWindows = [];
            session.Result = null;
        }
        bool deferredDismiss = false;
        try
        {
            for (int i = 0; i < screens.Count; i++)
                session.Windows.Add(new SelectionWindow(screens[i].Bounds, images[i], action, windowsOnly, settings, session, preset));
            Array.Clear(images);
            if (session.Windows.Count == 0) return null;
            foreach (var window in session.Windows) window.Show();
            var active = session.Windows.FirstOrDefault(w => w.monitor.Contains(Desktop.Cursor)) ?? session.Windows[0];
            active.Activate();
            Keyboard.Focus(active);
            Dispatcher.PushFrame(session.Frame);
            if (session.CopiedColor is { Length: > 0 } copied)
            {
                Dismiss();
                onColorCopied?.Invoke(copied);
                return null;
            }
            if (session.Result is { } result && handoff is not null)
            {
                deferredDismiss = true;
                try { handoff(result, Dismiss); }
                catch { Dismiss(); throw; }
                return result;
            }
            return session.Result;
        }
        finally
        {
            if (!deferredDismiss) Dismiss();
        }
    }

    private void Begin(object sender, MouseButtonEventArgs args)
    {
        if (session.Finishing) return;
        if (sizeEditor.Visibility == Visibility.Visible) CloseSizeEditor();
        Activate();
        Keyboard.Focus(this);
        session.ClearOthers(this);
        showsToolbar = true;
        snapGeneration++;
        var pointer = Desktop.Cursor;
        if (args.ClickCount == 2 && locked && region?.Contains(pointer) == true)
        {
            _ = Finish(copyOnConfirm ? CaptureAction.Confirm : action);
            args.Handled = true;
            return;
        }
        if (windowsOnly)
        {
            SnapWindow(pointer);
            locked = region.HasValue;
            PublishSelection();
            args.Handled = true;
            return;
        }

        start = pointer;
        handle = locked ? HandleAt(pointer) : -1;
        original = region is { } r && locked && (handle >= 0 || Outline(r).Contains(Local(pointer))) ? r : null;
        pressedSnap = !original.HasValue && snapPreview is { } preview && preview.Contains(pointer) ? preview : null;
        ClearSnapPreview();
        if (!original.HasValue)
        {
            region = null;
            selectedWindow = IntPtr.Zero;
        }
        locked = false;
        if (!canvas.CaptureMouse())
        {
            start = null;
            locked = region.HasValue;
        }
        Update();
        args.Handled = true;
    }

    private void Move(object sender, MouseEventArgs args)
    {
        if (session.Finishing) return;
        var pointer = Desktop.Cursor;
        lastPointer = pointer;
        if (start is { } origin)
        {
            UpdateDrag(origin, pointer);
            PublishSelection();
        }
        else if (windowsOnly && !locked)
        {
            SnapWindow(pointer);
            Update();
        }
        else if (!locked && region is null && settings.AutoSnapSelection && monitor.Contains(pointer))
        {
            UpdateHoverSnap(pointer);
        }

        canvas.Cursor = (start is null && locked && !windowsOnly ? HandleAt(pointer) : -1) switch
            {
                0 or 4 => Cursors.SizeNWSE,
                2 or 6 => Cursors.SizeNESW,
                1 or 5 => Cursors.SizeNS,
                3 or 7 => Cursors.SizeWE,
                _ => Cursors.Cross
        };
        if (settings.ShowMagnifier && !locked && !windowsOnly && monitor.Contains(pointer))
            ShowMagnifier(pointer);
    }

    private async void End(object sender, MouseButtonEventArgs args)
    {
        if (start is not { } anchor) return;
        var pointer = Desktop.Cursor;
        UpdateDrag(anchor, pointer);
        start = null;
        canvas.ReleaseMouseCapture();
        bool creating = !original.HasValue;
        original = null;
        var snappedAtPress = pressedSnap;
        pressedSnap = null;
        args.Handled = true;
        int generation = ++snapGeneration;
        double scale = Desktop.ScaleForMonitor(monitor);
        if (creating && Math.Abs(pointer.X - anchor.X) < 4 * scale && Math.Abs(pointer.Y - anchor.Y) < 4 * scale)
        {
            if (snappedAtPress is { Width: > 1, Height: > 1 } chosen)
            {
                region = chosen;
                locked = true;
                PublishSelection();
                if (ConfirmsOnRelease && chosen is { Width: >= 4, Height: >= 4 })
                    _ = Finish(action);
                return;
            }
            SnapWindow(pointer);
            locked = region.HasValue;
            PublishSelection();
            var target = selectedWindow;
            if (target != IntPtr.Zero && region is { } windowBounds)
            {
                var search = Task.Run(() => ElementHierarchyAt(target, pointer, windowBounds));
                var done = await Task.WhenAny(search, Task.Delay(300));
                if (done == search && !closed && !session.Ended && generation == snapGeneration)
                {
                    var chain = await search;
                    if (chain.Count > 0)
                    {
                        region = chain[0];
                        locked = true;
                        PublishSelection();
                        if (ConfirmsOnRelease && region is { Width: >= 4, Height: >= 4 })
                            _ = Finish(action);
                    }
                }
            }
        }
        else
        {
            locked = region.HasValue;
            PublishSelection();
            if (ConfirmsOnRelease && region is { Width: >= 4, Height: >= 4 })
                _ = Finish(action);
        }
    }

    private void HandleMouseWheel(object sender, MouseWheelEventArgs e)
    {
        if (session.Finishing || start.HasValue || locked || region is not null || windowsOnly) return;
        var pointer = Desktop.Cursor;
        if (!monitor.Contains(pointer)) return;

        // Ctrl + 滚轮调节放大镜倍率；直接滚轮在待选态逐级放大/缩小自动吸附选中范围。
        if (Keyboard.Modifiers.HasFlag(ModifierKeys.Control))
        {
            int next = Math.Clamp(magnifierZoomIndex + (e.Delta > 0 ? -1 : 1), 0, MagnifierSampleSides.Length - 1);
            if (next != magnifierZoomIndex)
            {
                magnifierZoomIndex = next;
                if (settings.ShowMagnifier) ShowMagnifier(pointer);
            }
            e.Handled = true;
            return;
        }

        if (snapChain.Count == 0)
        {
            var fallback = new List<DrawingRect>();
            if (WindowAt(pointer) is { } match)
                fallback.Add(match.Bounds);
            snapChain = SelectionSnapHierarchy.Build(fallback, monitor, session.Bounds);
            snapChainIndex = 0;
        }
        if (snapChain.Count == 0) return;

        int nextIndex = SelectionSnapHierarchy.Step(snapChainIndex, snapChain.Count, e.Delta);
        snapChainIndex = nextIndex;
        wheelSnapAnchor = pointer;
        snapPreview = snapChain[nextIndex];
        Update();
        e.Handled = true;
    }

    private void ClearSnapPreview()
    {
        snapGeneration++;
        snapPreview = null;
        snapChain = [];
        snapChainIndex = -1;
        wheelSnapAnchor = null;
        lastElementLookupPoint = null;
    }

    private (IntPtr Handle, DrawingRect Bounds)? WindowAt(DrawingPoint pointer)
    {
        foreach (var entry in session.VisibleWindows)
            if (entry.Bounds.Contains(pointer))
                return entry;
        return null;
    }

    private void UpdateHoverSnap(DrawingPoint pointer)
    {
        // 如果用户刚用滚轮调整了选中层级，小幅移动鼠标不打断当前层级；移出选区或大幅移动后恢复自动吸附。
        if (wheelSnapAnchor is { } anchor && snapPreview is { } currentPreview)
        {
            long dx = pointer.X - anchor.X, dy = pointer.Y - anchor.Y;
            if (currentPreview.Contains(pointer) && dx * dx + dy * dy <= 24 * 24)
                return;
            wheelSnapAnchor = null;
        }

        var win = WindowAt(pointer);
        DrawingRect? winRect = win is { } match ? DrawingRect.Intersect(session.Bounds, match.Bounds) : null;
        if (winRect is not { Width: > 1, Height: > 1 }) winRect = null;

        // 鼠标仍在已查出的最内层控件内时无需重复查 UI Automation。
        if (snapChain.Count > 0 && snapChainIndex >= 0 && snapChainIndex < snapChain.Count &&
            snapChain[0].Contains(pointer) && win?.Handle == selectedWindow)
            return;

        selectedWindow = win?.Handle ?? IntPtr.Zero;
        if (winRect is { } wb)
        {
            snapChain = SelectionSnapHierarchy.Build([wb], monitor, session.Bounds);
            snapChainIndex = 0;
            snapPreview = snapChain[0];
        }
        else
        {
            snapChain = SelectionSnapHierarchy.Build([], monitor, session.Bounds);
            snapChainIndex = 0;
            snapPreview = monitor;
        }
        Update();

        if (win is not { } targetWin || winRect is not { } windowBounds) return;
        if (lastElementLookupPoint is { } prev)
        {
            long dx = pointer.X - prev.X, dy = pointer.Y - prev.Y;
            if (dx * dx + dy * dy < 16) return;
        }

        lastElementLookupPoint = pointer;
        int generation = ++snapGeneration;
        IntPtr targetHandle = targetWin.Handle;
        _ = RefreshElementHierarchyAsync(targetHandle, pointer, windowBounds, generation);
    }

    private async Task RefreshElementHierarchyAsync(IntPtr windowHandle, DrawingPoint pointer, DrawingRect windowBounds, int generation)
    {
        await Task.Delay(55);
        if (closed || session.Ended || generation != snapGeneration || start.HasValue || locked || region is not null)
            return;
        var chain = await Task.Run(() => ElementHierarchyAt(windowHandle, pointer, windowBounds));
        if (closed || session.Ended || generation != snapGeneration || start.HasValue || locked || region is not null || wheelSnapAnchor.HasValue)
            return;
        if (chain.Count == 0 || !chain[0].Contains(lastPointer))
            return;

        snapChain = chain;
        snapChainIndex = 0;
        snapPreview = chain[0];
        Update();
    }

    private void OpenSizeEditor(DrawingRect current)
    {
        widthInput.Text = current.Width.ToString();
        heightInput.Text = current.Height.ToString();
        sizeEditor.Visibility = Visibility.Visible;
        sizeEditor.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double left = Canvas.GetLeft(tag);
        double top = Canvas.GetTop(tag);
        if (double.IsNaN(left)) left = 8;
        if (double.IsNaN(top)) top = 8;
        Canvas.SetLeft(sizeEditor, ClampPosition(left, ActualWidth, sizeEditor.DesiredSize.Width));
        Canvas.SetTop(sizeEditor, ClampPosition(top, ActualHeight, sizeEditor.DesiredSize.Height));
        widthInput.Focus();
        widthInput.SelectAll();
    }

    private void CommitSizeEditor()
    {
        if (region is { } current &&
            int.TryParse(widthInput.Text.Trim(), out int w) &&
            int.TryParse(heightInput.Text.Trim(), out int h) &&
            w >= 2 && h >= 2)
        {
            region = SelectionGeometry.ApplyPixelSize(current, session.Bounds, w, h);
            locked = true;
            CloseSizeEditor();
            PublishSelection();
            return;
        }
        CloseSizeEditor();
    }

    private void CloseSizeEditor()
    {
        if (sizeEditor.Visibility != Visibility.Visible) return;
        sizeEditor.Visibility = Visibility.Collapsed;
        Keyboard.Focus(this);
    }

    private void CycleQuickTranslateTarget()
    {
        var list = TranslationCatalog.TargetLanguages;
        var ts = RecognitionService.Settings.Translation;
        int current = Array.FindIndex(list, l => l.Code.Equals(ts.TargetLanguage, StringComparison.OrdinalIgnoreCase));
        var next = list[(current + 1) % list.Length];
        ts.TargetLanguage = next.Code;
        RecognitionService.SaveSettings(RecognitionService.Settings);
        dimensions.Text = $"目标语言：{next.DisplayName}";
        tag.Visibility = Visibility.Visible;
    }

    private void PublishSelection()
    {
        var pointer = Desktop.Cursor;
        var owner = session.Windows.FirstOrDefault(w => w.monitor.Contains(pointer)) ?? this;
        if (region is { } selected && !owner.monitor.IntersectsWith(selected))
            owner = session.Windows.FirstOrDefault(w => w.monitor.IntersectsWith(selected)) ?? this;
        foreach (var window in session.Windows)
        {
            if (window != this)
            {
                window.region = region is { } rect && window.monitor.IntersectsWith(rect) ? rect : null;
                window.locked = locked && window.region.HasValue;
                if (windowsOnly) window.selectedWindow = selectedWindow;
            }
            window.showsToolbar = window == owner;
            window.Update();
        }
    }

    private void UpdateDrag(DrawingPoint origin, DrawingPoint pointer)
    {
        var bounds = session.Bounds;
        if (original is { } initial)
        {
            int dx = pointer.X - origin.X, dy = pointer.Y - origin.Y;
            region = handle >= 0 ? SelectionGeometry.Resize(initial, bounds, handle, dx, dy)
                : SelectionGeometry.Move(initial, bounds, dx, dy);
            return;
        }
        region = SelectionGeometry.Create(origin, pointer, bounds);
    }

    private IReadOnlyList<DrawingRect> ElementHierarchyAt(IntPtr window, DrawingPoint point, DrawingRect bounds)
    {
        var collected = new List<DrawingRect> { bounds };
        try
        {
            // FromPoint would return our overlay. Walk the visible descendants of the underlying window instead.
            var walker = TreeWalker.ControlViewWalker;
            var current = AutomationElement.FromHandle(window);
            long bestArea = (long)bounds.Width * bounds.Height;
            var watch = System.Diagnostics.Stopwatch.StartNew();
            for (int depth = 0; depth < 12 && current is not null && watch.ElapsedMilliseconds < 200; depth++)
            {
                AutomationElement? childAtPoint = null;
                DrawingRect? levelBest = null;
                long levelArea = bestArea;
                int visited = 0;
                for (var child = walker.GetFirstChild(current); child != null; child = walker.GetNextSibling(child))
                {
                    if (++visited > 140 || watch.ElapsedMilliseconds >= 200) break;
                    var information = child.Current;
                    var box = information.BoundingRectangle;
                    if (information.IsOffscreen || box.IsEmpty || !box.Contains(point.X, point.Y)) continue;
                    var clipped = DrawingRect.Intersect(bounds, DrawingRect.FromLTRB((int)Math.Floor(box.Left),
                        (int)Math.Floor(box.Top), (int)Math.Ceiling(box.Right), (int)Math.Ceiling(box.Bottom)));
                    long area = (long)clipped.Width * clipped.Height;
                    if (clipped.Width <= 6 || clipped.Height <= 6 || area > levelArea) continue;
                    childAtPoint = child;
                    levelBest = clipped;
                    levelArea = area;
                }
                if (levelBest is { } matched)
                {
                    collected.Add(matched);
                    bestArea = levelArea;
                }
                current = childAtPoint;
            }
        }
        catch (Exception error) when (error is COMException or InvalidOperationException or ArgumentException or ElementNotAvailableException)
        {
        }
        return SelectionSnapHierarchy.Build(collected, monitor, session.Bounds);
    }

    private int HandleAt(DrawingPoint pointer)
    {
        if (region is not { } r) return -1;
        var rim = Outline(r);
        if (rim.IsEmpty) return -1;
        var handles = SelectionBorder.Handles(rim);
        var point = Local(pointer);
        for (int i = 0; i < handles.Length; i++)
            if (Math.Abs(handles[i].X - point.X) <= 7 && Math.Abs(handles[i].Y - point.Y) <= 7) return i;
        return -1;
    }

    private void SnapWindow(DrawingPoint pointer)
    {
        var window = WindowAt(pointer) ?? Desktop.WindowUnder(pointer, new WindowInteropHelper(this).Handle);
        region = window is { } match ? DrawingRect.Intersect(session.Bounds, match.Bounds) : null;
        selectedWindow = window?.Handle ?? IntPtr.Zero;
        if (region is not { Width: > 1, Height: > 1 }) region = null;
    }

    private void ReleaseCaptureResources()
    {
        screenshot = null;
        backgroundImage.Source = null;
        zoomed.Source = null;
        canvas.Children.Clear();
        Content = null;
    }

    private void SamplePixelAt(DrawingPoint pointer)
    {
        if (screenshot is not { } shot) return;
        int px = Math.Clamp(pointer.X - monitor.X, 0, Math.Max(0, shot.PixelWidth - 1));
        int py = Math.Clamp(pointer.Y - monitor.Y, 0, Math.Max(0, shot.PixelHeight - 1));
        shot.CopyPixels(new Int32Rect(px, py, 1, 1), pixel, 4, 0);
        hasSampledPixel = true;
    }

    private void UpdateColorDisplay()
    {
        colorSwatch.Background = new SolidColorBrush(Color.FromRgb(pixel[2], pixel[1], pixel[0]));
        hex.Text = SelectionColorPicker.Format(pixel[2], pixel[1], pixel[0], session.ColorFormat);
    }

    private void ShowMagnifier(DrawingPoint pointer)
    {
        if (screenshot is not { } shot) return;
        int px = Math.Clamp(pointer.X - monitor.X, 0, Math.Max(0, shot.PixelWidth - 1));
        int py = Math.Clamp(pointer.Y - monitor.Y, 0, Math.Max(0, shot.PixelHeight - 1));
        int side = MagnifierSampleSides[Math.Clamp(magnifierZoomIndex, 0, MagnifierSampleSides.Length - 1)];
        int x = Math.Clamp(px - side / 2, 0, Math.Max(0, shot.PixelWidth - side));
        int y = Math.Clamp(py - side / 2, 0, Math.Max(0, shot.PixelHeight - side));
        zoomed.Source = new CroppedBitmap(shot, new Int32Rect(x, y, Math.Min(side, shot.PixelWidth), Math.Min(side, shot.PixelHeight)));
        SamplePixelAt(pointer);
        UpdateColorDisplay();
        var local = Local(pointer);
        lens.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double lensW = Math.Max(120, lens.DesiredSize.Width);
        double lensH = Math.Max(148, lens.DesiredSize.Height);
        Canvas.SetLeft(lens, ClampPosition(local.X + 24 + lensW <= ActualWidth - 8 ? local.X + 24 : local.X - lensW - 24, ActualWidth, lensW));
        Canvas.SetTop(lens, ClampPosition(local.Y + 24 + lensH <= ActualHeight - 8 ? local.Y + 24 : local.Y - lensH - 24, ActualHeight, lensH));
        lens.Visibility = Visibility.Visible;
    }

    private void Update()
    {
        if (ActualWidth <= 0 || ActualHeight <= 0) return;
        var full = new Rect(0, 0, ActualWidth, ActualHeight);
        tag.Visibility = toolbar.Visibility = Visibility.Collapsed;
        if (locked || windowsOnly) lens.Visibility = Visibility.Collapsed;
        bool isSnapPreview = region is null && snapPreview.HasValue;
        DrawingRect? activeRect = region ?? snapPreview;
        if (activeRect is not { } r)
        {
            shade.Data = new RectangleGeometry(full);
            border.Update(Rect.Empty, false);
            return;
        }

        var rect = new Rect(Local(new DrawingPoint(r.Left, r.Top)), Local(new DrawingPoint(r.Right, r.Bottom)));
        var rim = Outline(r);
        shade.Data = new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(full), new RectangleGeometry(rect));
        border.Update(rim, !isSnapPreview && locked && !windowsOnly && !ConfirmsOnRelease);
        dimensions.Text = isSnapPreview && snapChain.Count > 1
            ? $"{r.Width:N0} × {r.Height:N0} · 滚轮调整 · Tab 全屏"
            : isSnapPreview
                ? $"{r.Width:N0} × {r.Height:N0} · Tab 全屏"
                : $"{r.Width:N0} × {r.Height:N0}";
        if (rim.IsEmpty) rim = rect;
        if (settings.ShowSelectionSize && showsToolbar)
        {
            tag.Visibility = Visibility.Visible;
            tag.IsHitTestVisible = !isSnapPreview && CanEditSizeLabel;
            tag.Cursor = !isSnapPreview && CanEditSizeLabel ? Cursors.Hand : Cursors.Cross;
            tag.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(tag, ClampPosition(rim.Left, ActualWidth, tag.DesiredSize.Width));
            Canvas.SetTop(tag, ClampPosition(rim.Top - 24, ActualHeight, tag.DesiredSize.Height));
        }
        if (isSnapPreview || !locked || !showsToolbar || ConfirmsOnRelease) return;
        rim.Intersect(full);
        if (rim.IsEmpty) return;
        Rect available = full;
        if (ShowsEditorDock || ShowsLongShotChoices || action == CaptureAction.Record)
        {
            var work = System.Windows.Forms.Screen.FromRectangle(monitor).WorkingArea;
            available = new Rect(Local(work.Location), Local(new DrawingPoint(work.Right, work.Bottom)));
        }
        if (ShowsEditorDock)
        {
            var style = settings.ToolbarStyle;
            double styleBudget = style switch
            {
                ActionsBarStyle.LiquidGlass => 480,
                ActionsBarStyle.SplitIslands or ActionsBarStyle.Precision => 520,
                ActionsBarStyle.CompactMinimal when minimalToolbarExpanded => 720,
                _ => 44 * 9
            };
            double limit = Math.Min(available.Width - 16, Math.Max(rim.Width, styleBudget));
            UpdateDock(limit);
        }
        else buttons.MaxWidth = Math.Max(1, available.Width - 28);
        toolbar.Visibility = Visibility.Visible;
        toolbar.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double height = toolbar.DesiredSize.Height;
        double top = SelectionGeometry.PlaceToolbarTop(rim.Top, rim.Bottom, height,
            available.Top, available.Bottom, settings.ShowSelectionSize);
        Canvas.SetLeft(toolbar, available.Left + ClampPosition(rim.Left + (rim.Width - toolbar.DesiredSize.Width) / 2 - available.Left,
            available.Width, toolbar.DesiredSize.Width));
        Canvas.SetTop(toolbar, available.Top + ClampPosition(top - available.Top, available.Height, height));
    }

    private void UpdateDock(double availableWidth, bool force = false)
    {
        int key = (int)Math.Round(availableWidth) * 2 + (minimalToolbarExpanded ? 1 : 0);
        if (!force && dockWidthKey == key) return;
        dockWidthKey = key;

        var style = settings.ToolbarStyle;
        var layout = SelectionToolbarModel.LayoutForStyle(
            availableWidth, copyOnConfirm, style, minimalToolbarExpanded, settings.SelectionToolbarActions);
        string? Shortcut(ToolbarItem item)
        {
            var operation = item.Tool is { } tool ? OperationShortcut.ForTool(tool) : OperationShortcut.ForOutput(item.Action);
            return operation?.Binding(settings.OperationHotkeys) is { } k ? Shortcuts.Display(k) : null;
        }
        string baseConfirmTitle = SelectionToolbarModel.ConfirmationTitle(
            settings.CopyAfterConfirm, settings.SaveAfterConfirm, RecognitionService.ShouldScanAutomatically);
        string confirmTitle = copyOnConfirm
            ? (settings.SaveAfterConfirm
                ? baseConfirmTitle
                : Shortcuts.WithHint(baseConfirmTitle,
                    OperationShortcut.Copy.Binding(settings.OperationHotkeys) is { } copyKey ? Shortcuts.Display(copyKey) : null))
            : "编辑 ↵";

        toolbar.Child = ToolbarStyleChrome.BuildFloatingSelectionDock(
            layout,
            palette,
            settings.DarkTheme,
            confirmTitle,
            Shortcut,
            item => _ = Finish(item.Action, item.Tool),
            session.End,
            () => _ = Finish(copyOnConfirm ? CaptureAction.Confirm : action),
            onToggleExpand: () =>
            {
                minimalToolbarExpanded = !minimalToolbarExpanded;
                dockWidthKey = -1;
                Update();
            },
            floating: true);
    }

    private async Task Finish(CaptureAction act, AnnotationTool? initialTool = null)
    {
        if (session.Finishing || session.Ended || region is not { Width: > 0, Height: > 0 } rect) return;
        session.Finishing = true;

        try
        {
            BitmapSource image;
            if (windowsOnly && selectedWindow != IntPtr.Zero)
            {
                foreach (var window in session.Windows) window.Hide();
                Desktop.Flush();
                var native = await GraphicsCapture.WindowAsync(selectedWindow);
                if (session.Ended) return;
                image = native is not null && native.PixelWidth == rect.Width && native.PixelHeight == rect.Height
                    ? native : Desktop.CaptureWindow(selectedWindow, rect);
            }
            else if (monitor.Contains(rect) && screenshot is { } shot)
            {
                var area = SelectionGeometry.OffsetToImage(rect, monitor);
                image = Images.CropDetached(shot, new Int32Rect(area.X, area.Y, area.Width, area.Height));
            }
            else
            {
                image = Images.CropDesktop(rect, session.Windows.Select(w => (w.monitor, w.screenshot!)));
            }
            session.Result = new Selection(image, rect, act)
            {
                CapturedAt = session.CapturedAt,
                InitialTool = initialTool,
                RequiresPrivacy = action == CaptureAction.Privacy || initialTool == AnnotationTool.Privacy,
                SourceAppName = session.SourceAppName
            };
        }
        catch (Exception error)
        {
            MessageBox.Show(error.Message, "截图失败", MessageBoxButton.OK, MessageBoxImage.Error);
        }
        session.End();
    }

    private Point Local(DrawingPoint p) => new((p.X - monitor.X) * ActualWidth / monitor.Width,
        (p.Y - monitor.Y) * ActualHeight / monitor.Height);

    private Rect Outline(DrawingRect r)
    {
        var rect = new Rect(Local(new DrawingPoint(r.Left, r.Top)), Local(new DrawingPoint(r.Right, r.Bottom)));
        if (monitor.Contains(r)) return SelectionBorder.Outline(rect, new Rect(0, 0, ActualWidth, ActualHeight));
        rect.Inflate(8, 8);
        return rect;
    }

    private static double ClampPosition(double value, double extent, double size) =>
        Math.Clamp(value, 8, Math.Max(8, extent - size - 8));

    private static bool IsInside(DependencyObject? current, DependencyObject ancestor)
    {
        while (current is not null)
        {
            if (ReferenceEquals(current, ancestor)) return true;
            current = current is Visual or System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(current)
                : LogicalTreeHelper.GetParent(current);
        }
        return false;
    }

    private Button Choice(string title, string help, CaptureAction? act, bool primary = false)
    {
        var style = settings.ToolbarStyle;
        uint primaryRgb = ToolbarStyleChrome.ActionChoicePrimaryRgb(style);
        uint primaryHoverRgb = ToolbarStyleChrome.ActionChoicePrimaryHoverRgb(style);
        double corner = ToolbarStyleChrome.ActionChoiceButtonRadius(style);
        var scale = new ScaleTransform(1, 1);
        var button = new Button
        {
            Content = title, Width = 64, Height = 32, Margin = new Thickness(2, 0, 2, 0),
            Foreground = Brushes.White, FontSize = 12, FontWeight = primary ? FontWeights.SemiBold : FontWeights.Normal,
            ToolTip = help, Cursor = Cursors.Hand, Focusable = false, Tag = act,
            Background = primary ? SelectionBorder.BrushFor(primaryRgb) : Brushes.Transparent,
            RenderTransform = scale, RenderTransformOrigin = new Point(.5, .5)
        };
        var surface = new FrameworkElementFactory(typeof(Border)) { Name = "Surface" };
        surface.SetValue(Border.CornerRadiusProperty, new CornerRadius(corner));
        surface.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(BackgroundProperty));
        if (ShowsLongShotChoices)
        {
            button.Width = button.Height = double.NaN;
            button.MinWidth = act is null ? 56 : 106;
            button.MinHeight = 34;
            button.Margin = new Thickness(3);
            button.FontSize = 13;
            button.Padding = act is null ? new Thickness(10, 6, 10, 6) : new Thickness(15, 6, 15, 6);
            surface.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
            AutomationProperties.SetName(button, title);
            AutomationProperties.SetHelpText(button, help);
            if (act is null) button.Foreground = SnapTheme.Brush(0xffffff, 194);
            else
            {
                if (!primary) button.Background = SnapTheme.Brush(0xffffff, 22);
                var row = new StackPanel { Orientation = Orientation.Horizontal, IsHitTestVisible = false };
                row.Children.Add(ToolbarGlyph.Make(act == CaptureAction.LongShot ? "↕" : "↔", 16));
                row.Children.Add(new TextBlock { Text = title, VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(6, 0, 0, 0) });
                button.Content = row;
            }
        }
        var label = new FrameworkElementFactory(typeof(ContentPresenter));
        label.SetValue(HorizontalAlignmentProperty, HorizontalAlignment.Center);
        label.SetValue(VerticalAlignmentProperty, VerticalAlignment.Center);
        surface.AppendChild(label);
        var template = new ControlTemplate(typeof(Button)) { VisualTree = surface };
        var hover = new Trigger { Property = IsMouseOverProperty, Value = true };
        hover.Setters.Add(new Setter(Border.BackgroundProperty,
            SelectionBorder.BrushFor(primary ? primaryHoverRgb : 0xffffffu, primary ? 1 : .14), "Surface"));
        template.Triggers.Add(hover);
        var pressed = new Trigger { Property = System.Windows.Controls.Primitives.ButtonBase.IsPressedProperty, Value = true };
        pressed.Setters.Add(new Setter(Border.BackgroundProperty,
            SnapTheme.Brush(primary ? primaryRgb : 0xffffffu, primary ? (byte)210 : (byte)66), "Surface"));
        template.Triggers.Add(pressed);
        button.Template = template;
        ToolTipService.SetInitialShowDelay(button, 320);
        void Animate(double value, double milliseconds)
        {
            if (!SystemParameters.ClientAreaAnimation) return;
            var time = TimeSpan.FromMilliseconds(milliseconds);
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(value, time));
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(value, time));
        }
        button.PreviewMouseLeftButtonDown += (_, _) => Animate(.94, 70);
        button.PreviewMouseLeftButtonUp += (_, _) => Animate(1, 130);
        button.LostMouseCapture += (_, _) => Animate(1, 130);
        button.Click += async (_, _) =>
        {
            if (act is not { } selected) { session.End(); return; }
            await Finish(selected);
        };
        return button;
    }

    private static Border Badge(UIElement content) => new()
    {
        Background = SnapTheme.Brush(0, 153), Padding = new Thickness(4, 2, 4, 2),
        CornerRadius = new CornerRadius(4), Child = content, Visibility = Visibility.Collapsed
    };
}

internal sealed class RelayCommand(Action run) : ICommand
{
    public event EventHandler? CanExecuteChanged { add { } remove { } }
    public bool CanExecute(object? parameter) => true;
    public void Execute(object? parameter) => run();
}
