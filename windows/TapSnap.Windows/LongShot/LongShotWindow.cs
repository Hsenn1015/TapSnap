using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using PixelRect = System.Drawing.Rectangle;
using WinButton = System.Windows.Controls.Button;
using WinEllipse = System.Windows.Shapes.Ellipse;
using WinImage = System.Windows.Controls.Image;
using WinLabel = System.Windows.Controls.TextBlock;
using WinPoint = System.Windows.Point;

namespace TapSnap.Windows;

internal sealed class LongShotWindow : Window
{
    private readonly PixelRect selection;
    private readonly bool horizontal;
    private string Forward => horizontal ? "向右" : "向下";
    private string Backward => horizontal ? "向左" : "向上";
    private readonly Func<PixelRect, BitmapSource> capture;
    private readonly Action<BitmapSource> finish;
    private readonly Settings settings;
    private readonly ScrollViewer scroll = new()
    {
        VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled
    };
    private readonly Grid imageLayer = new() { HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top };
    private readonly Border liveViewport = new()
    {
        BorderBrush = SnapTheme.Brush(0x0a84ffu, 220),
        BorderThickness = new Thickness(1.5),
        CornerRadius = new CornerRadius(2),
        IsHitTestVisible = false,
        Visibility = Visibility.Collapsed
    };
    private readonly WinImage image = new() { Stretch = Stretch.Uniform, VerticalAlignment = VerticalAlignment.Top };
    private readonly WinEllipse statusDot = new() { Width = 8, Height = 8, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 7, 0) };
    private readonly WinLabel dimensions = new() { FontSize = 12.5, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
    private readonly WinLabel segmentBadgeText = new() { FontSize = 11, FontWeight = FontWeights.Medium, VerticalAlignment = VerticalAlignment.Center };
    private readonly Border segmentBadge;
    private readonly WinLabel status = new() { FontSize = 11.5, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 4, 0, 0) };
    private readonly WinButton autoScroll;
    private readonly WinButton select;
    private readonly WinButton complete;
    private const int MaxBufferedFrames = 24;
    private const int FastCaptureIntervalMs = 28;
    private const int IdleCaptureIntervalMs = 110;
    private const int PreviewThrottleMs = 120;

    private readonly DispatcherTimer timer = new(DispatcherPriority.Background);
    private readonly object frameQueueLock = new();
    private readonly Queue<ScrollFrame> frameQueue = new();
    private readonly SemaphoreSlim frameSignal = new(0);
    private readonly SemaphoreSlim stitchGate = new(1, 1);
    private readonly CancellationTokenSource pipelineCts = new();
    private Task captureWorker = Task.CompletedTask;
    private Task? initialViewportResolution;
    private Task<bool>? inFlightScroll;
    private ScrollFrame? lastCapturedFrame;
    private long lastScrollActivityTick;
    private long lastPreviewRenderTick;
    private int consecutiveMismatches;
    private volatile bool viewportReady;
    private volatile bool autoActive;
    private volatile bool pickingViewport;
    private volatile bool stopCapture;
    private LongShotFrameOverlay? frameOverlay;
    private ScrollStitcher? stitcher;
    private ScrollInput? input;
    private PixelRect? viewport;
    private ScrollTarget? target;
    private int speedPreset = 1; // 0 = 慢, 1 = 标准, 2 = 快
    private int capturedSegments = 1;
    private bool processing;
    private bool resolving;
    private bool attemptedResolution;
    private bool auto;
    private bool autoCursorPositioned;
    private bool startAutomatically;
    private bool finished;
    private bool finalizing;
    private int stationaryFrames;
    private DateTimeOffset nextAutoScroll;
    private DateTimeOffset settleUntil;
    private DateTimeOffset lastManualScrollUtc;
    private bool pendingAutomaticFrame;
    private IntPtr hwnd;
    private bool controlsExcluded;

    public LongShotWindow(PixelRect physicalRegion, Func<PixelRect, BitmapSource> capture, Action<BitmapSource> finish,
                          Settings? settings = null, BitmapSource? initialImage = null, bool horizontal = false)
    {
        this.horizontal = horizontal;
        if (horizontal)
        {
            scroll.VerticalScrollBarVisibility = ScrollBarVisibility.Disabled;
            scroll.HorizontalScrollBarVisibility = ScrollBarVisibility.Auto;
        }
        selection = physicalRegion;
        this.capture = capture;
        this.finish = finish;
        this.settings = settings ?? new Settings();
        startAutomatically = this.settings.LongShotAutoScroll;
        Title = horizontal ? "TapSnap · 横向长截" : "TapSnap · 正在截取长图";
        Width = 360;
        Height = 500;
        MinWidth = 320;
        MinHeight = 300;
        Topmost = true;
        ShowActivated = false;
        ShowInTaskbar = false;
        WindowStartupLocation = WindowStartupLocation.Manual;
        UseLayoutRounding = true;
        SetResourceReference(BackgroundProperty, "Snap.SettingsCanvas");
        SnapTheme.StyleWindow(this);

        var root = new DockPanel { Margin = new Thickness(12) };

        // Top status header card
        segmentBadge = new Border
        {
            CornerRadius = new CornerRadius(9),
            Padding = new Thickness(7, 2, 7, 2),
            Margin = new Thickness(8, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Child = segmentBadgeText
        };
        segmentBadge.SetResourceReference(Border.BackgroundProperty, "Snap.SidebarHover");
        segmentBadgeText.SetResourceReference(WinLabel.ForegroundProperty, "Snap.Muted");

        var metaRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        metaRow.Children.Add(statusDot);
        metaRow.Children.Add(dimensions);
        metaRow.Children.Add(segmentBadge);

        var headerStack = new StackPanel();
        headerStack.Children.Add(metaRow);
        headerStack.Children.Add(status);

        var headerCard = new Border
        {
            Child = headerStack,
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(12, 9, 12, 9),
            Margin = new Thickness(0, 0, 0, 10)
        };
        headerCard.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
        headerCard.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
        DockPanel.SetDock(headerCard, Dock.Top);
        root.Children.Add(headerCard);

        // Bottom control deck
        var footer = new StackPanel { Margin = new Thickness(0, 10, 0, 0) };

        // Compact 3-speed segmented control (慢 / 标准 / 快)
        var speedBar = new DockPanel { Margin = new Thickness(2, 0, 2, 10) };
        var speedLabel = new WinLabel { Text = "自动滚动速度", FontSize = 11.5, VerticalAlignment = VerticalAlignment.Center };
        speedLabel.SetResourceReference(WinLabel.ForegroundProperty, "Snap.Muted");
        var segmentPill = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(2) };
        segmentPill.SetResourceReference(Border.BackgroundProperty, "Snap.SidebarHover");
        var speedGrid = new StackPanel { Orientation = Orientation.Horizontal };
        string[] speedNames = ["慢", "标准", "快"];
        for (int i = 0; i < speedNames.Length; i++)
        {
            int preset = i;
            var rb = new RadioButton
            {
                GroupName = "LongShotSpeed",
                Content = speedNames[i],
                IsChecked = preset == speedPreset,
                FontSize = 11.5,
                MinWidth = 44,
                Cursor = Cursors.Hand
            };
            rb.SetResourceReference(StyleProperty, "SnapSegment");
            rb.Checked += (_, _) => speedPreset = preset;
            speedGrid.Children.Add(rb);
        }
        segmentPill.Child = speedGrid;
        DockPanel.SetDock(segmentPill, Dock.Right);
        speedBar.Children.Add(segmentPill);
        speedBar.Children.Add(speedLabel);
        footer.Children.Add(speedBar);

        // Primary & secondary action row
        var actions = new Grid();
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        actions.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var cancelBtn = ActionButton("取消", Close, marginRight: 6);
        cancelBtn.ToolTip = "取消长截图（Esc）";
        select = ActionButton("滚动区域", SelectViewport, marginRight: 6);
        select.ToolTip = "仅当页面有固定侧栏或局部滚动区域时手动指定";
        autoScroll = ActionButton("自动滚动", ToggleAutomatic, marginRight: 6);
        autoScroll.HorizontalAlignment = HorizontalAlignment.Stretch;
        complete = ActionButton("完成", Complete, marginRight: 0);
        complete.SetResourceReference(StyleProperty, "SnapPrimary");
        complete.MinWidth = 68;
        complete.ToolTip = "结束截取并预览长图（Enter）";

        Grid.SetColumn(cancelBtn, 0);
        Grid.SetColumn(select, 1);
        Grid.SetColumn(autoScroll, 2);
        Grid.SetColumn(complete, 3);
        actions.Children.Add(cancelBtn);
        actions.Children.Add(select);
        actions.Children.Add(autoScroll);
        actions.Children.Add(complete);
        footer.Children.Add(actions);

        DockPanel.SetDock(footer, Dock.Bottom);
        root.Children.Add(footer);

        // Center live preview card
        RenderOptions.SetBitmapScalingMode(image, BitmapScalingMode.HighQuality);
        scroll.SetResourceReference(Control.BackgroundProperty, "Snap.SettingsCanvas");
        imageLayer.Children.Add(image);
        imageLayer.Children.Add(liveViewport);
        scroll.Content = imageLayer;
        scroll.SizeChanged += (_, _) => LayoutPreview();
        scroll.ScrollChanged += (_, e) =>
        {
            if ((horizontal ? e.ViewportHeightChange : e.ViewportWidthChange) != 0)
                LayoutPreview();
        };

        var shadowPlate = new Border
        {
            CornerRadius = new CornerRadius(10),
            IsHitTestVisible = false,
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = 8,
                ShadowDepth = 2,
                Direction = 270,
                Opacity = 0.06
            }
        };
        shadowPlate.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");

        var previewCard = new Border
        {
            Child = scroll,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(10),
            ClipToBounds = true
        };
        previewCard.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
        previewCard.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");

        var previewHost = new Grid();
        previewHost.Children.Add(shadowPlate);
        previewHost.Children.Add(previewCard);
        root.Children.Add(previewHost);

        Content = root;
        Status($"在蓝框内{Forward}滚动正文，按 Enter 完成");
        UpdateSegmentBadge();

        SourceInitialized += (_, _) =>
        {
            hwnd = new WindowInteropHelper(this).Handle;
            controlsExcluded = Desktop.ExcludeFromCapture(this);
            PlaceWindow();
        };
        Loaded += (_, _) =>
        {
            if (stitcher != null)
                return;
            PlaceWindow();
            try
            {
                frameOverlay = new LongShotFrameOverlay(selection);
                frameOverlay.Show();
                stitcher = new ScrollStitcher(initialImage != null ? ToScrollFrame(initialImage) : ReadFrameSync(), horizontal);
                lock (frameQueueLock) lastCapturedFrame = stitcher.FirstFrame;
                UpdatePreview(ToBitmap(stitcher.Preview()), stitcher.Width, stitcher.Height);
                input = new ScrollInput(horizontal,
                    point =>
                    {
                        if (selection.Contains((int)point.X, (int)point.Y))
                            Volatile.Write(ref lastScrollActivityTick, Environment.TickCount64);
                        Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() => UserScrolled(point)));
                    },
                    point => Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() =>
                    {
                        if (auto && !OverPanel(point)) PauseAutomatic("检测到鼠标点击，自动滚动已暂停。");
                    })));
                captureWorker = Task.Run(() => RunCaptureLoopAsync(pipelineCts.Token));
                _ = Task.Run(() => RunStitchLoopAsync(pipelineCts.Token));
                timer.Start();
                if (startAutomatically || horizontal)
                {
                    var center = new WinPoint(selection.Left + selection.Width / 2.0, selection.Top + selection.Height / 2.0);
                    initialViewportResolution = ResolveViewport(center, triggeredByUserScroll: false);
                }
            }
            catch (Exception error)
            {
                Status($"无法开始长截图：{error.Message}", warning: true);
                complete.IsEnabled = autoScroll.IsEnabled = select.IsEnabled = false;
            }
        };
        Closed += (_, _) =>
        {
            finished = true;
            stopCapture = true;
            timer.Stop();
            pipelineCts.Cancel();
            input?.Dispose();
            if (frameOverlay != null)
            {
                frameOverlay.Close();
                frameOverlay = null;
            }
        };
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape)
            {
                Close();
                e.Handled = true;
            }
            else if (e.Key == Key.Enter && e.OriginalSource is not ComboBox && e.OriginalSource is not WinButton)
            {
                Complete();
                e.Handled = true;
            }
        };
        timer.Interval = TimeSpan.FromMilliseconds(80);
        timer.Tick += async (_, _) => await Tick();
    }

    private void EnqueueFrame(ScrollFrame frame)
    {
        lock (frameQueueLock)
        {
            if (lastCapturedFrame is { } previous && frame.LooksIdentical(previous))
                return;
            lastCapturedFrame = frame;
            if (frameQueue.Count >= MaxBufferedFrames)
            {
                // Thin every other queued frame instead of dropping the front so fast-scroll continuity stays intact.
                int count = frameQueue.Count;
                for (int i = 0; i < count; i++)
                {
                    var item = frameQueue.Dequeue();
                    if ((i & 1) == 0)
                        frameQueue.Enqueue(item);
                }
            }
            frameQueue.Enqueue(frame);
        }
        Volatile.Write(ref lastScrollActivityTick, Environment.TickCount64);
        frameSignal.Release();
    }

    private void ClearBufferedFrames()
    {
        lock (frameQueueLock)
        {
            frameQueue.Clear();
            if (stitcher != null)
                lastCapturedFrame = null;
        }
    }

    private async Task RunCaptureLoopAsync(CancellationToken token)
    {
        while (!token.IsCancellationRequested && !stopCapture)
        {
            try
            {
                if (autoActive || pickingViewport || MustHideForCapture())
                {
                    await Task.Delay(100, token);
                    continue;
                }

                long lastActivity = Volatile.Read(ref lastScrollActivityTick);
                if (!horizontal && !viewportReady && lastActivity == 0)
                {
                    await Task.Delay(40, token);
                    continue;
                }

                var frame = ToScrollFrame(capture(selection));
                EnqueueFrame(frame);

                bool active = Environment.TickCount64 - Volatile.Read(ref lastScrollActivityTick) < 900;
                await Task.Delay(active ? FastCaptureIntervalMs : IdleCaptureIntervalMs, token);
            }
            catch (OperationCanceledException) when (token.IsCancellationRequested)
            {
                break;
            }
            catch
            {
                if (token.IsCancellationRequested || stopCapture) break;
                try { await Task.Delay(120, token); } catch (OperationCanceledException) { break; }
            }
        }
    }

    private async Task RunStitchLoopAsync(CancellationToken token)
    {
        while (!token.IsCancellationRequested)
        {
            try
            {
                await frameSignal.WaitAsync(token);
            }
            catch (OperationCanceledException)
            {
                break;
            }

            if (token.IsCancellationRequested || finished)
                break;

            if (!viewportReady || autoActive || pickingViewport)
                continue;

            var activeStitcher = stitcher;
            if (activeStitcher == null)
                continue;

            bool gateEntered = false;
            try
            {
                await stitchGate.WaitAsync(token);
                gateEntered = true;

                while (!token.IsCancellationRequested && !finished && viewportReady && !autoActive && !pickingViewport)
                {
                    ScrollFrame frame;
                    int remaining;
                    lock (frameQueueLock)
                    {
                        if (frameQueue.Count == 0)
                            break;
                        frame = frameQueue.Dequeue();
                        remaining = frameQueue.Count;
                    }

                    var outcome = activeStitcher.Append(frame);
                    BitmapSource? preview = null;
                    int width = activeStitcher.Width;
                    int height = activeStitcher.Height;
                    if (outcome == ScrollAppendStatus.Added)
                    {
                        long nowTick = Environment.TickCount64;
                        if (remaining == 0 || nowTick - Volatile.Read(ref lastPreviewRenderTick) >= PreviewThrottleMs)
                        {
                            preview = ToBitmap(activeStitcher.Preview());
                            Volatile.Write(ref lastPreviewRenderTick, nowTick);
                        }
                    }

                    if (outcome == ScrollAppendStatus.LimitReached)
                        stopCapture = true;

                    bool queueEmpty = remaining == 0;
                    _ = Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() =>
                        ApplyManualStitchOutcome(outcome, preview, width, height, queueEmpty)));

                    if (outcome == ScrollAppendStatus.LimitReached)
                        break;
                }
            }
            catch (OperationCanceledException) when (token.IsCancellationRequested)
            {
                break;
            }
            catch (Exception error)
            {
                _ = Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(() =>
                {
                    if (!finished)
                        PauseAutomatic($"长截图暂时中断：{error.Message}", warning: true);
                }));
            }
            finally
            {
                if (gateEntered)
                    stitchGate.Release();
            }
        }
    }

    private void ApplyManualStitchOutcome(ScrollAppendStatus outcome, BitmapSource? preview, int width, int height, bool queueEmpty)
    {
        if (finished || finalizing)
            return;

        switch (outcome)
        {
            case ScrollAppendStatus.Added:
                consecutiveMismatches = 0;
                capturedSegments++;
                UpdateSegmentBadge();
                if (preview is not null)
                    UpdatePreview(preview, width, height);
                else
                    dimensions.Text = $"{width:N0} × {height:N0}";
                select.IsEnabled = false;
                Status(viewport is { } vp && vp.Size != selection.Size
                    ? $"已锁定滚动区域，继续{Forward}滚动，按 Enter 完成"
                    : $"拼接正常，继续{Forward}滚动，结束时点击「完成」");
                break;
            case ScrollAppendStatus.Reversed:
                consecutiveMismatches = 0;
                Status($"检测到{Backward}回滚，请回到上次位置继续{Forward}滚动。", warning: true);
                break;
            case ScrollAppendStatus.Mismatch:
                consecutiveMismatches++;
                if (consecutiveMismatches >= 2 || queueEmpty)
                    Status($"未能匹配相邻画面。请稍微{Backward}回滚；若页面有重复内容，可框选带有不同文字的正文。", warning: true);
                break;
            case ScrollAppendStatus.LimitReached:
                Status("已达到 6400 万像素上限，可以点击「完成」。");
                break;
        }
    }

    private async Task Tick()
    {
        if (finished || stitcher == null || processing || resolving || finalizing)
            return;

        if (viewport == null)
        {
            if (input?.IsAvailable != true && !attemptedResolution && Native.GetCursorPos(out var position) &&
                selection.Contains(position.X, position.Y) && !OverPanel(position))
                await ResolveViewport(new WinPoint(position.X, position.Y), triggeredByUserScroll: false);
            return;
        }

        // Only the fallback that must hide the controls captures on the UI thread.
        if (!auto)
        {
            if (MustHideForCapture() && (DateTimeOffset.UtcNow - lastManualScrollUtc) <= TimeSpan.FromMilliseconds(1200))
                EnqueueFrame(ReadFrameSync());
            return;
        }

        var activeStitcher = stitcher;
        processing = true;
        try
        {
            var now = DateTimeOffset.UtcNow;
            if (pendingAutomaticFrame && now < settleUntil)
                return;
            if (!pendingAutomaticFrame && now >= nextAutoScroll)
            {
                if ((Native.GetAsyncKeyState(0x01) & 0x8000) != 0 || (Native.GetAsyncKeyState(0x02) & 0x8000) != 0)
                {
                    PauseAutomatic("检测到鼠标操作，自动滚动已暂停。");
                    return;
                }
                bool moved;
                inFlightScroll = ScrollOnce();
                try { moved = await inFlightScroll; }
                finally { inFlightScroll = null; }
                if (finished || finalizing)
                    return;
                if (!moved)
                {
                    PauseAutomatic($"已暂停自动滚动，请手动{Forward}滚动或点击「完成」。");
                    return;
                }
                var afterScroll = DateTimeOffset.UtcNow;
                double baseInterval = Math.Clamp(settings.LongShotIntervalMilliseconds, 300, 5000) / 1000.0;
                double seconds = speedPreset switch
                {
                    0 => Math.Max(0.75, baseInterval * 1.4),
                    2 => Math.Max(0.28, baseInterval * 0.6),
                    _ => baseInterval
                };
                nextAutoScroll = afterScroll.AddSeconds(seconds);
                settleUntil = afterScroll.AddMilliseconds(speedPreset == 2 ? 120 : 150);
                pendingAutomaticFrame = true;
                return;
            }

            bool hideControls = MustHideForCapture();
            (ScrollAppendStatus outcome, BitmapSource? preview) result;
            await stitchGate.WaitAsync();
            try
            {
                if (finished || finalizing) return;
                if (hideControls)
                {
                    var frame = ReadFrameSync();
                    result = await Task.Run(() =>
                    {
                        var outcome = activeStitcher.Append(frame);
                        var preview = outcome == ScrollAppendStatus.Added
                            ? ToBitmap(activeStitcher.Preview()) : null;
                        return (outcome, preview);
                    });
                }
                else
                {
                    result = await Task.Run(() =>
                    {
                        var frame = ToScrollFrame(capture(selection));
                        var outcome = activeStitcher.Append(frame);
                        var preview = outcome == ScrollAppendStatus.Added
                            ? ToBitmap(activeStitcher.Preview()) : null;
                        return (outcome, preview);
                    });
                }
            }
            finally
            {
                stitchGate.Release();
            }
            if (finished || finalizing)
                return;

            switch (result.outcome)
            {
                case ScrollAppendStatus.Added:
                    pendingAutomaticFrame = false;
                    stationaryFrames = 0;
                    consecutiveMismatches = 0;
                    capturedSegments++;
                    UpdateSegmentBadge();
                    if (result.preview is { } preview)
                        UpdatePreview(preview, activeStitcher.Width, activeStitcher.Height);
                    select.IsEnabled = false;
                    Status("正在自动滚动拼接… 点击窗口外或滚动滚轮可暂停");
                    break;
                case ScrollAppendStatus.Unchanged:
                    if (pendingAutomaticFrame && DateTimeOffset.UtcNow >= nextAutoScroll)
                    {
                        pendingAutomaticFrame = false;
                        if (++stationaryFrames >= 3)
                            PauseAutomatic(activeStitcher.AddedPixels > 0
                                ? "已到滚动区域末端，可点击「完成」预览结果。"
                                : $"当前页面未能自动滚动，请直接手动{Forward}滚动。");
                    }
                    break;
                case ScrollAppendStatus.Reversed:
                    PauseAutomatic($"检测到{Backward}回滚，请回到上次位置继续{Forward}滚动。", warning: true);
                    break;
                case ScrollAppendStatus.Mismatch:
                    if (!pendingAutomaticFrame || DateTimeOffset.UtcNow >= nextAutoScroll)
                        PauseAutomatic($"未能匹配相邻画面，自动滚动已暂停。请稍微{Backward}回滚，或框选特征更明显的正文。", warning: true);
                    break;
                case ScrollAppendStatus.LimitReached:
                    PauseAutomatic("已达到 6400 万像素上限，可以点击「完成」。");
                    break;
            }
        }
        catch (Exception error)
        {
            if (!finished)
            {
                PauseAutomatic($"长截图暂时中断：{error.Message}", warning: true);
                timer.Stop();
            }
        }
        finally
        {
            processing = false;
        }
    }

    private async void UserScrolled(WinPoint point)
    {
        if (finished || finalizing || !selection.Contains((int)point.X, (int)point.Y) || OverPanel(point))
            return;
        lastManualScrollUtc = DateTimeOffset.UtcNow;
        startAutomatically = false;
        if (auto) PauseAutomatic($"已切换为手动滚动，继续{Forward}滚动即可。");
        if (viewport is { } region && !region.Contains((int)point.X, (int)point.Y) && stitcher?.AddedPixels > 0)
        {
            Status("滚动目标已改变，正在保留现有长图。");
            Complete();
        }
        else if (viewport == null && !resolving && !attemptedResolution)
            await ResolveViewport(point, triggeredByUserScroll: true);
    }

    private async Task ResolveViewport(WinPoint point, bool triggeredByUserScroll)
    {
        resolving = true;
        attemptedResolution = true;
        autoScroll.IsEnabled = false;
        try
        {
            Status("正在准备长截图…");
            target = await Task.Run(() => FindScrollTarget(point)).WaitAsync(TimeSpan.FromMilliseconds(250));
            if (finished || finalizing)
                return;
            bool allowAuto = !triggeredByUserScroll && startAutomatically;
            if (target is { } found)
                ConfigureViewport(found.Bounds, allowAutoScroll: allowAuto);
            else
                UseOriginalSelection(allowAutoScroll: allowAuto);
        }
        catch (TimeoutException)
        {
            if (!finished && !finalizing)
                UseOriginalSelection(allowAutoScroll: !triggeredByUserScroll && startAutomatically);
        }
        catch (Exception)
        {
            if (!finished && !finalizing)
                UseOriginalSelection(allowAutoScroll: !triggeredByUserScroll && startAutomatically);
        }
        finally
        {
            resolving = false;
            autoScroll.IsEnabled = !finalizing;
        }
    }

    private void UseOriginalSelection(bool allowAutoScroll)
    {
        target = null;
        SetViewport(selection);
        LayoutPreview();
        timer.Start();
        if (allowAutoScroll)
        {
            startAutomatically = false;
            ToggleAutomatic();
        }
        else
        {
            frameSignal.Release();
            Status($"在蓝框内{Forward}滚动正文，按 Enter 完成");
        }
    }

    private ScrollTarget? FindScrollTarget(WinPoint point)
    {
        try
        {
            var walker = TreeWalker.RawViewWalker;
            var current = AutomationElement.FromPoint(point);
            for (int i = 0; current != null && i < 24; i++, current = walker.GetParent(current))
            {
                if (!current.TryGetCurrentPattern(ScrollPattern.Pattern, out var pattern) ||
                    pattern is not ScrollPattern scrollPattern || !(horizontal ? scrollPattern.Current.HorizontallyScrollable : scrollPattern.Current.VerticallyScrollable))
                    continue;

                var bounds = current.Current.BoundingRectangle;
                if (bounds.IsEmpty || !bounds.Contains(point))
                    continue;
                var rectangle = PixelBounds(bounds);
                for (var parent = walker.GetParent(current); parent != null; parent = walker.GetParent(parent))
                {
                    var limits = parent.Current.BoundingRectangle;
                    if (!limits.IsEmpty && limits.Contains(point))
                        rectangle = PixelRect.Intersect(rectangle, PixelBounds(limits));
                    if (parent.Current.ControlType == ControlType.Window)
                        break;
                }
                rectangle = PixelRect.Intersect(selection, ExcludeIndependentScrollBar(current, rectangle));
                if (ScrollStitcher.FitsViewport(rectangle.Width, rectangle.Height, horizontal))
                    return new ScrollTarget(rectangle, point);
            }
        }
        catch (Exception e) when (e is ElementNotAvailableException or COMException or InvalidOperationException)
        {
        }
        return null;
    }

    private PixelRect ExcludeIndependentScrollBar(AutomationElement viewport, PixelRect bounds)
    {
        var walker = TreeWalker.ControlViewWalker;
        var bar = walker.GetFirstChild(viewport);
        for (int i = 0; bar != null && i < 20; i++, bar = walker.GetNextSibling(bar))
        {
            if (bar.Current.ControlType != ControlType.ScrollBar || bar.Current.Orientation != (horizontal ? OrientationType.Horizontal : OrientationType.Vertical) ||
                bar.Current.IsOffscreen)
                continue;
            var area = bar.Current.BoundingRectangle;
            if (area.IsEmpty)
                continue;
            var strip = PixelRect.Intersect(bounds, PixelBounds(area));
            if (horizontal
                ? strip.Width < bounds.Width * 0.6 || strip.Height < 1 || strip.Height > bounds.Height / 4
                : strip.Height < bounds.Height * 0.6 || strip.Width < 1 || strip.Width > bounds.Width / 4)
                continue;

            var child = walker.GetFirstChild(viewport);
            for (int j = 0; child != null && j < 20; j++, child = walker.GetNextSibling(child))
            {
                if (child.Current.ControlType == ControlType.ScrollBar || child.Current.IsOffscreen)
                    continue;
                var childBounds = child.Current.BoundingRectangle;
                if (childBounds.IsEmpty)
                    continue;
                var content = PixelRect.Intersect(bounds, PixelBounds(childBounds));
                if (content.Width < bounds.Width * 0.6 || content.Height < bounds.Height * 0.6)
                    continue;
                if (horizontal)
                {
                    if (strip.Bottom >= bounds.Bottom - 3 && content.Bottom <= strip.Top)
                        return PixelRect.FromLTRB(bounds.Left, bounds.Top, bounds.Right, strip.Top);
                    if (strip.Top <= bounds.Top + 3 && content.Top >= strip.Bottom)
                        return PixelRect.FromLTRB(bounds.Left, strip.Bottom, bounds.Right, bounds.Bottom);
                    continue;
                }
                if (strip.Right >= bounds.Right - 3 && content.Right <= strip.Left)
                    return PixelRect.FromLTRB(bounds.Left, bounds.Top, strip.Left, bounds.Bottom);
                if (strip.Left <= bounds.Left + 3 && content.Left >= strip.Right)
                    return PixelRect.FromLTRB(strip.Right, bounds.Top, bounds.Right, bounds.Bottom);
            }
        }
        return bounds;
    }

    private static PixelRect PixelBounds(Rect bounds) => PixelRect.FromLTRB(
        (int)Math.Ceiling(bounds.Left), (int)Math.Ceiling(bounds.Top),
        (int)Math.Floor(bounds.Right), (int)Math.Floor(bounds.Bottom));

    private async void SelectViewport()
    {
        if (finished || processing || resolving || pickingViewport || stitcher == null || stitcher.AddedPixels > 0)
            return;
        pickingViewport = true;
        bool hadViewport = viewportReady;
        viewportReady = false;
        PauseAutomatic(null);
        timer.Stop();
        await stitchGate.WaitAsync();
        stitchGate.Release();
        if (finished || finalizing || stitcher == null || stitcher.AddedPixels > 0)
        {
            pickingViewport = false;
            viewportReady = hadViewport;
            return;
        }
        ClearBufferedFrames();
        Status("请在原选区内框选会滚动的部分，按回车确认。");
        var dialog = new ScrollViewportPicker(ToBitmap(stitcher.FirstFrame), selection, settings.SelectionBorder, horizontal) { Owner = this };
        bool? accepted;
        try { accepted = dialog.ShowDialog(); }
        finally { pickingViewport = false; }
        if (accepted == true && dialog.Selection is PixelRect part)
        {
            part.Offset(selection.X, selection.Y);
            target = null;
            ConfigureViewport(part, allowAutoScroll: startAutomatically);
        }
        else if (viewport != null)
        {
            viewportReady = true;
            timer.Start();
            frameSignal.Release();
        }
        else
            Status($"在蓝框内{Forward}滚动正文，按 Enter 完成");
    }

    private void SetViewport(PixelRect region)
    {
        var part = region;
        part.Offset(-selection.X, -selection.Y);
        stitcher!.SetViewport(part);
        viewport = region;
        viewportReady = true;
    }

    private void ConfigureViewport(PixelRect region, bool allowAutoScroll)
    {
        SetViewport(region);
        LayoutPreview();
        timer.Start();
        if (allowAutoScroll)
        {
            startAutomatically = false;
            ToggleAutomatic();
        }
        else
        {
            frameSignal.Release();
            Status($"在蓝框内{Forward}滚动正文，按 Enter 完成");
        }
    }

    private void ToggleAutomatic()
    {
        if (auto)
        {
            PauseAutomatic($"自动滚动已暂停，仍可手动{Forward}滚动。");
            return;
        }
        if (viewport == null)
        {
            UseOriginalSelection(allowAutoScroll: true);
            return;
        }
        auto = true;
        autoActive = true;
        ClearBufferedFrames();
        autoCursorPositioned = false;
        stationaryFrames = 0;
        pendingAutomaticFrame = false;
        nextAutoScroll = DateTimeOffset.UtcNow.AddMilliseconds(200);
        autoScroll.Content = "暂停滚动";
        Status($"正在自动{Forward}滚动… 随时滚动滚轮或点击可接管");
        timer.Start();
    }

    private async Task<bool> ScrollOnce()
    {
        if (viewport is not { } region)
            return false;

        double desired = speedPreset switch
        {
            0 => settings.LongShotStepPixels * 0.6,
            2 => settings.LongShotStepPixels * 1.45,
            _ => settings.LongShotStepPixels
        };
        double overlap = double.IsFinite(settings.LongShotOverlap) ? Math.Clamp(settings.LongShotOverlap, 0.35, 0.9) : 0.4;
        int length = horizontal ? region.Width : region.Height;
        double scrollPixels = Math.Clamp(desired, 40, Math.Max(40, Math.Floor(length * (1 - overlap))));
        var point = target?.Point ?? new WinPoint(region.Left + region.Width / 2.0, region.Top + region.Height / 2.0);
        if (target != null)
        {
            try
            {
                bool ok = await Task.Run(() => MoveScrollPattern(point, scrollPixels / length)).WaitAsync(TimeSpan.FromMilliseconds(900));
                if (ok) return true;
            }
            catch (TimeoutException) { }
            // Fall back to synthetic wheel if UIA ScrollPattern stopped responding.
            target = null;
        }

        // SendInput(MOUSEEVENTF_WHEEL) works reliably across Chromium, Edge, WeChat, Electron, PDF, and Win32 windows.
        int targetX = region.Left + region.Width / 2;
        int targetY = region.Top + region.Height / 2;
        var targetPoint = new Native.Point { X = targetX, Y = targetY };
        if (OverPanel(targetPoint))
            return false;

        if (Native.GetCursorPos(out var cursor))
        {
            bool insideRegion = region.Contains(cursor.X, cursor.Y) && !OverPanel(cursor);
            if (!insideRegion)
            {
                if (autoCursorPositioned)
                    return false; // User intentionally moved cursor away; pause cleanly instead of fighting them.
                Native.SetCursorPos(targetX, targetY);
                autoCursorPositioned = true;
            }
            else
            {
                autoCursorPositioned = true;
            }
        }

        // 120 = 1 standard mouse wheel detent (~100px in browsers). Scale proportionally to scrollPixels.
        int wheelDelta = Math.Clamp((int)Math.Round(scrollPixels * 1.15), 90, 360);
        var wheelInput = new Native.Input
        {
            Type = 0, // INPUT_MOUSE
            Data = new Native.InputUnion
            {
                Mouse = new Native.MouseInput
                {
                    Flags = horizontal ? 0x1000u : 0x0800u, // MOUSEEVENTF_HWHEEL / MOUSEEVENTF_WHEEL
                    MouseData = horizontal ? wheelDelta : -wheelDelta,
                    ExtraInfo = ScrollInput.AutomaticExtraInfo
                }
            }
        };
        return Native.SendInput(1, [wheelInput], Marshal.SizeOf<Native.Input>()) == 1;
    }

    private bool MoveScrollPattern(WinPoint point, double fraction)
    {
        try
        {
            var walker = TreeWalker.RawViewWalker;
            var current = AutomationElement.FromPoint(point);
            for (int i = 0; current != null && i < 24; i++, current = walker.GetParent(current))
            {
                if (!current.TryGetCurrentPattern(ScrollPattern.Pattern, out var pattern) ||
                    pattern is not ScrollPattern scroll || !(horizontal ? scroll.Current.HorizontallyScrollable : scroll.Current.VerticallyScrollable))
                    continue;

                var info = scroll.Current;
                double position = horizontal ? info.HorizontalScrollPercent : info.VerticalScrollPercent;
                if (position >= 99.9)
                    return true; // Stay on this viewport; stationary frames signal completion.
                double viewportPercent = horizontal ? info.HorizontalViewSize : info.VerticalViewSize;
                if (viewportPercent <= 0 || viewportPercent >= 100)
                {
                    scroll.Scroll(horizontal ? ScrollAmount.SmallIncrement : ScrollAmount.NoAmount,
                        horizontal ? ScrollAmount.NoAmount : ScrollAmount.SmallIncrement);
                    return true;
                }
                double percentage = 100 * viewportPercent * fraction / (100 - viewportPercent);
                double next = Math.Min(100, position + percentage);
                scroll.SetScrollPercent(horizontal ? next : ScrollPattern.NoScroll, horizontal ? ScrollPattern.NoScroll : next);
                return true;
            }
        }
        catch (Exception e) when (e is ElementNotAvailableException or COMException or InvalidOperationException)
        {
        }
        return false;
    }

    private void PauseAutomatic(string? message, bool warning = false)
    {
        bool wasAuto = auto;
        auto = false;
        autoActive = false;
        autoCursorPositioned = false;
        pendingAutomaticFrame = false;
        stationaryFrames = 0;
        autoScroll.Content = "自动滚动";
        if (wasAuto && !finalizing && !finished)
        {
            ClearBufferedFrames();
            frameSignal.Release();
        }
        if (message != null)
            Status(message, warning);
        else
            UpdateIndicator(warning: false);
    }

    private async void Complete()
    {
        if (stitcher == null || finished || finalizing)
            return;
        var scrollAtFinish = inFlightScroll;
        finalizing = true;
        stopCapture = true;
        timer.Stop();
        PauseAutomatic("正在生成长图…");
        complete.IsEnabled = false;
        var activeStitcher = stitcher;

        if (horizontal)
        {
            autoScroll.IsEnabled = select.IsEnabled = false;
            if (scrollAtFinish != null)
            {
                try { await scrollAtFinish; }
                catch { /* The latest frame can still contain the last successful scroll. */ }
            }
            // Retain in-flight frames and allow the final input to reach the compositor.
            await Task.WhenAll(captureWorker, initialViewportResolution ?? Task.CompletedTask, Task.Delay(150));
        }

        await stitchGate.WaitAsync();
        try
        {
            if (finished || stitcher == null) return;
            if (horizontal && !viewportReady)
            {
                // A UIA lookup finishing after Complete records the target but skips normal session setup.
                SetViewport(target?.Bounds ?? selection);
            }
            if (viewportReady)
            {
                var remainingFrames = new List<ScrollFrame>();
                lock (frameQueueLock)
                {
                    while (frameQueue.Count > 0)
                        remainingFrames.Add(frameQueue.Dequeue());
                }
                if (remainingFrames.Count > 0)
                {
                    await Task.Run(() =>
                    {
                        foreach (var frame in remainingFrames)
                            if (activeStitcher.Append(frame) == ScrollAppendStatus.LimitReached)
                                break;
                    });
                }
            }
            if (horizontal && !finished)
            {
                // Capture on the UI thread so overlapping controls can be hidden and restored.
                var latest = ReadFrameSync();
                var outcome = await Task.Run(() => activeStitcher.Append(latest));
                if (activeStitcher.AddedPixels == 0 && outcome is ScrollAppendStatus.Mismatch or ScrollAppendStatus.Reversed)
                {
                    ResumeHorizontalCapture(outcome == ScrollAppendStatus.Reversed
                        ? "检测到向左回滚，请回到起点后继续向右滚动。"
                        : "末帧与首屏未能匹配，请向左回滚到有重叠内容的位置，再继续向右滚动。");
                    return;
                }
            }
            if (!finished)
                FinishImage();
        }
        catch (Exception error) when (horizontal)
        {
            ResumeHorizontalCapture($"无法完成横向长截：{error.Message}");
        }
        finally
        {
            stitchGate.Release();
        }
    }

    private void ResumeHorizontalCapture(string message)
    {
        if (finished) return;
        finalizing = false;
        stopCapture = false;
        autoScroll.IsEnabled = complete.IsEnabled = true;
        select.IsEnabled = stitcher?.AddedPixels == 0;
        captureWorker = Task.Run(() => RunCaptureLoopAsync(pipelineCts.Token));
        Status(message, warning: true);
        timer.Start();
    }

    private void FinishImage()
    {
        if (stitcher == null || finished)
            return;
        try
        {
            var output = ToBitmap(stitcher.Render());
            Close();
            finish(output);
        }
        catch (Exception error)
        {
            if (horizontal) ResumeHorizontalCapture($"无法生成长图：{error.Message}");
            else if (!finished)
            {
                finalizing = false;
                complete.IsEnabled = true;
                Status($"无法生成长图：{error.Message}", warning: true);
                timer.Start();
            }
        }
    }

    private bool MustHideForCapture() =>
        !controlsExcluded && Native.IsWindowVisible(hwnd) && VisibleWindowBounds() is { } live && live.IntersectsWith(selection);

    private PixelRect? VisibleWindowBounds()
    {
        if (hwnd == IntPtr.Zero) return null;
        if (Native.DwmGetWindowAttribute(hwnd, 9, out var dwm, Marshal.SizeOf<Native.Rect>()) == 0)
            return dwm.Rectangle;
        return Native.GetWindowRect(hwnd, out var rect) ? rect.Rectangle : null;
    }

    private ScrollFrame ReadFrameSync()
    {
        bool hide = MustHideForCapture();
        if (hide)
        {
            Native.ShowWindow(hwnd, 0);
            Desktop.Flush();
        }
        try
        {
            return ToScrollFrame(capture(selection));
        }
        finally
        {
            if (hide)
                Native.ShowWindow(hwnd, 4);
        }
    }

    private static ScrollFrame ToScrollFrame(BitmapSource bitmap)
    {
        if ((long)bitmap.PixelWidth * bitmap.PixelHeight > 64_000_000)
            throw new InvalidOperationException("选区超过 6400 万像素。");
        bool isBgr32 = bitmap.Format == PixelFormats.Bgr32;
        if (!isBgr32 && bitmap.Format != PixelFormats.Bgra32)
            bitmap = new FormatConvertedBitmap(bitmap, PixelFormats.Bgra32, null, 0);

        var frame = new ScrollFrame(bitmap.PixelWidth, bitmap.PixelHeight,
            new byte[checked(bitmap.PixelWidth * bitmap.PixelHeight * 4)]);
        bitmap.CopyPixels(frame.Pixels, frame.Stride, 0);
        if (isBgr32)
        {
            var pixels = frame.Pixels;
            for (int i = 3; i < pixels.Length; i += 4)
                pixels[i] = 255;
        }
        return frame;
    }

    private static BitmapSource ToBitmap(ScrollFrame frame)
    {
        var bitmap = BitmapSource.Create(frame.Width, frame.Height, 96, 96, PixelFormats.Bgra32,
            null, frame.Pixels, frame.Stride);
        bitmap.Freeze();
        return bitmap;
    }

    private void LayoutPreview()
    {
        if (image.Source is not BitmapSource value || stitcher == null) return;
        double available = horizontal ? scroll.ViewportHeight : scroll.ViewportWidth;
        if (available <= 1) return;
        if (horizontal)
        {
            image.Height = Math.Max(1, available - 1);
            image.Width = image.Height * value.PixelWidth / value.PixelHeight;
        }
        else
        {
            image.Width = Math.Max(1, available - 1);
            image.Height = image.Width * value.PixelHeight / value.PixelWidth;
        }
        imageLayer.Width = image.Width;
        imageLayer.Height = image.Height;
        if (viewport is not { } view) return;

        double scale = horizontal ? image.Height / selection.Height : image.Width / selection.Width;
        liveViewport.Width = view.Width * scale;
        liveViewport.Height = view.Height * scale;
        liveViewport.Margin = new Thickness((view.X - selection.X + (horizontal ? stitcher.AddedPixels : 0)) * scale,
            (view.Y - selection.Y + (horizontal ? 0 : stitcher.AddedPixels)) * scale, 0, 0);
        liveViewport.HorizontalAlignment = HorizontalAlignment.Left;
        liveViewport.VerticalAlignment = VerticalAlignment.Top;
        liveViewport.Visibility = Visibility.Visible;
    }

    private void UpdatePreview(BitmapSource bitmap, int width, int height)
    {
        bool atEnd = horizontal ? scroll.ScrollableWidth - scroll.HorizontalOffset < 3 : scroll.ScrollableHeight - scroll.VerticalOffset < 3;
        image.Source = bitmap;
        dimensions.Text = $"{width:N0} × {height:N0}";
        LayoutPreview();
        if (atEnd && stitcher?.AddedPixels > 0)
            Dispatcher.BeginInvoke(DispatcherPriority.Loaded, (Action)(horizontal ? scroll.ScrollToRightEnd : scroll.ScrollToBottom));
    }

    private void UpdateSegmentBadge()
    {
        segmentBadgeText.Text = capturedSegments > 1 ? $"已拼 {capturedSegments} 屏" : "第 1 屏";
    }

    private void UpdateIndicator(bool warning)
    {
        uint rgb = warning ? 0xf59e0bu : auto ? 0x10b981u : 0x0a84ffu;
        statusDot.Fill = SnapTheme.Brush(rgb);
        frameOverlay?.SetState(auto, warning);
    }

    private void Status(string message, bool warning = false)
    {
        status.Text = message;
        status.Foreground = warning
            ? SnapTheme.Brush(SnapTheme.IsDark ? 0xffc975u : 0x9a5b08u)
            : SnapPalette.For(SnapTheme.IsDark).Muted;
        UpdateIndicator(warning);
    }

    private void PlaceWindow()
    {
        if (VisibleWindowBounds() is not { Width: > 0, Height: > 0 } frame)
            return;
        int width = frame.Width;
        int height = frame.Height;
        PixelRect best = default;
        long minOverlap = long.MaxValue;
        var monitors = System.Windows.Forms.Screen.AllScreens.OrderByDescending(screen => Overlap(screen.Bounds, selection)).ToArray();
        void Consider(int x, int y, int w, int h)
        {
            var candidate = new PixelRect(x, y, w, h);
            long area = Overlap(candidate, selection);
            if (area < minOverlap)
            {
                minOverlap = area;
                best = candidate;
            }
        }
        foreach (var monitor in monitors)
        {
            var work = monitor.WorkingArea;
            int left = work.Left + 12, top = work.Top + 12;
            int right = Math.Max(left, work.Right - width - 12);
            int bottom = Math.Max(top, work.Bottom - height - 12);
            int alignedY = Math.Clamp(selection.Top, top, bottom);
            if (selection.Right + 16 + width <= work.Right) Consider(selection.Right + 16, alignedY, width, height);
            if (selection.Left - 16 - width >= work.Left) Consider(selection.Left - 16 - width, alignedY, width, height);
            foreach (int x in new[] { right, left })
                foreach (int y in new[] { bottom, top })
                    Consider(x, y, width, height);
        }
        if (minOverlap > 0 && monitors.Length > 0)
        {
            var work = monitors[0].WorkingArea;
            double scale = Desktop.ScaleForMonitor(work);
            int minW = (int)Math.Ceiling(MinWidth * scale);
            int rightSpace = work.Right - selection.Right - 28;
            int leftSpace = selection.Left - work.Left - 28;
            int alignedY = Math.Clamp(selection.Top, work.Top + 12, Math.Max(work.Top + 12, work.Bottom - height - 12));
            if (rightSpace >= minW)
            {
                int fitW = Math.Min(width, rightSpace);
                Width = Math.Floor(fitW / scale);
                Desktop.Place(this, new PixelRect(selection.Right + 16, alignedY, fitW, height), keepSize: false);
                return;
            }
            if (leftSpace >= minW)
            {
                int fitW = Math.Min(width, leftSpace);
                Width = Math.Floor(fitW / scale);
                Desktop.Place(this, new PixelRect(selection.Left - 16 - fitW, alignedY, fitW, height), keepSize: false);
                return;
            }
        }
        if (minOverlap != long.MaxValue)
            Desktop.Place(this, best, keepSize: true);
    }

    private static long Overlap(PixelRect first, PixelRect second)
    {
        var overlap = PixelRect.Intersect(first, second);
        return (long)overlap.Width * overlap.Height;
    }

    private bool OverPanel(Native.Point point) => Native.GetWindowRect(hwnd, out var bounds) &&
        bounds.Rectangle.Contains(point.X, point.Y);

    private bool OverPanel(WinPoint point) => OverPanel(new Native.Point { X = (int)point.X, Y = (int)point.Y });

    private static WinButton ActionButton(string label, Action action, double marginRight)
    {
        var button = new WinButton
        {
            Content = label,
            Margin = new Thickness(0, 0, marginRight, 0),
            Padding = new Thickness(9, 4, 9, 4),
            FontSize = 12,
            Cursor = Cursors.Hand
        };
        button.Click += (_, _) => action();
        return button;
    }

    public static FrameworkElement SettingsContent(Settings settings)
    {
        var panel = new StackPanel();
        var rows = SettingsLayout.Group(panel, "自动滚动");
        SettingsLayout.Toggle(rows, "开始长截图后自动滚动", settings.LongShotAutoScroll, value =>
        {
            settings.LongShotAutoScroll = value;
            settings.Save();
        });
        SettingsLayout.Slider(rows, "滚动步长", 40, 1000, Math.Clamp(settings.LongShotStepPixels, 40, 1000), 10, v => settings.LongShotStepPixels = (int)v, settings.Save, " px");
        SettingsLayout.Slider(rows, "滚动间隔", 300, 3000, Math.Clamp(settings.LongShotIntervalMilliseconds, 300, 3000), 50, v => settings.LongShotIntervalMilliseconds = (int)v, settings.Save, " ms");
        SettingsLayout.Slider(rows, "保留重叠", 35, 90, Math.Round(100 * settings.LongShotOverlap), 1, v => settings.LongShotOverlap = v / 100d, settings.Save, "%");
        return panel;
    }

    private sealed record ScrollTarget(PixelRect Bounds, WinPoint Point);

    private static class Native
    {
        [StructLayout(LayoutKind.Sequential)]
        internal struct Point { public int X; public int Y; }

        [StructLayout(LayoutKind.Sequential)]
        internal struct Rect
        {
            public int Left;
            public int Top;
            public int Right;
            public int Bottom;
            public readonly PixelRect Rectangle => PixelRect.FromLTRB(Left, Top, Right, Bottom);
        }

        [StructLayout(LayoutKind.Sequential)]
        internal struct MouseInput
        {
            public int Dx;
            public int Dy;
            public int MouseData;
            public uint Flags;
            public uint Time;
            public IntPtr ExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        internal struct KeybdInput
        {
            public ushort Vk;
            public ushort Scan;
            public uint Flags;
            public uint Time;
            public IntPtr ExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        internal struct HardwareInput
        {
            public uint Msg;
            public ushort ParamL;
            public ushort ParamH;
        }

        [StructLayout(LayoutKind.Explicit)]
        internal struct InputUnion
        {
            [FieldOffset(0)] public MouseInput Mouse;
            [FieldOffset(0)] public KeybdInput Keybd;
            [FieldOffset(0)] public HardwareInput Hardware;
        }

        [StructLayout(LayoutKind.Sequential)]
        internal struct Input
        {
            public uint Type;
            public InputUnion Data;
        }

        [DllImport("user32.dll")]
        public static extern bool GetWindowRect(IntPtr window, out Rect bounds);
        [DllImport("dwmapi.dll")]
        public static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out Rect result, int size);
        [DllImport("user32.dll")]
        public static extern bool ShowWindow(IntPtr window, int command);
        [DllImport("user32.dll")]
        public static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")]
        public static extern bool GetCursorPos(out Point point);
        [DllImport("user32.dll")]
        public static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")]
        public static extern short GetAsyncKeyState(int key);
        [DllImport("user32.dll", SetLastError = true)]
        public static extern uint SendInput(uint count, Input[] inputs, int size);
    }
}
