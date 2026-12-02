using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;

namespace TapSnap.Windows;

internal sealed partial class RecordingPreview : IDisposable
{
    private static readonly double[] SpeedChoices = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

    private readonly RecordingFrames frames;
    private readonly TimeSpan duration;
    private readonly int videoRate;
    private readonly string? audio;
    private readonly CancellationTokenSource lifetime = new();
    private readonly Dictionary<string, string> exportCache = new();
    private Window? window;
    private Task<string>? preparation;
    private Task? exporting;
    private Task<BitmapSource[]>? thumbnails;
    private RecordingMark[] marks = [];
    private double trimStart, trimEnd;
    private double exportSpeed = 1.0;
    private Action<double>? prepareProgressSink;
    private bool previewReady;

    public RecordingPreview(RecordingFrames frames, TimeSpan duration, int videoRate, string? audio)
    {
        this.frames = frames;
        this.duration = duration;
        this.videoRate = videoRate;
        this.audio = audio;
        trimEnd = duration.TotalSeconds;
    }

    public void Show()
    {
        if (lifetime.IsCancellationRequested) return;
        if (window != null) { window.Activate(); return; }
        double full = duration.TotalSeconds, from = trimStart, to = trimEnd, head = from;
        double minimum = Math.Min(full, 1d / videoRate);
        bool opened = false, playing = false, autoplay = true, closed = false;
        CancellationTokenSource? export = null;
        int gifRate = 15, gifLimit = 1280;

        bool isDark = SnapTheme.IsDark;
        var palette = SnapPalette.For(isDark);
        var foreground = palette.Foreground;
        var muted = palette.Muted;
        var accent = SnapTheme.Brush(0x0a84ffu);
        var accentHover = SnapTheme.Brush(0x2d95ffu);
        var accentSoft = SnapTheme.Brush(0x0a84ffu, isDark ? (byte)54 : (byte)30);
        var islandBg = isDark ? SnapTheme.Brush(0x222630u, 232) : SnapTheme.Brush(0xffffffu, 226);
        var islandBorder = isDark ? SnapTheme.Brush(0xffffffu, 28) : SnapTheme.Brush(0x0f172au, 24);
        var fieldBg = isDark ? SnapTheme.Brush(0xffffffu, 18) : SnapTheme.Brush(0x0f172au, 13);
        var readyBrush = SnapTheme.Brush(isDark ? 0x4ade80u : 0x16a34au);

        // 立刻并行启动后台 preview.mp4 转码与 8 帧缩略图解码，不再等窗口 Loaded 后串行排队。
        var warmPreparation = PrepareAsync();
        thumbnails ??= Task.Run(() =>
        {
            var result = new BitmapSource[8];
            Parallel.For(0, 8, new ParallelOptions { CancellationToken = lifetime.Token, MaxDegreeOfParallelism = 4 }, i =>
            {
                using var input = frames.Open();
                result[i] = frames.ReadFrame(input, frames.IndexAt((i + .5) * full / 8), 180);
            });
            return result;
        }, lifetime.Token);

        var panel = new Window
        {
            Title = "录屏预览", Width = 840, Height = 660, WindowStartupLocation = WindowStartupLocation.CenterScreen,
            MinWidth = 600, MinHeight = 540
        };
        SnapTheme.StyleWindow(panel);
        panel.Background = new LinearGradientBrush(
            isDark ? Color.FromRgb(0x1b, 0x1f, 0x29) : Color.FromRgb(0xf6, 0xf8, 0xfc),
            isDark ? Color.FromRgb(0x14, 0x17, 0x20) : Color.FromRgb(0xed, 0xf1, 0xf7),
            90);
        window = panel;
        panel.SourceInitialized += (_, _) => Desktop.Exclude(panel);

        Border MakeIsland(double radius, Thickness padding) => new()
        {
            Background = islandBg,
            BorderBrush = islandBorder,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(radius),
            Padding = padding,
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = isDark ? 22 : 16,
                ShadowDepth = 4,
                Direction = 270,
                Opacity = isDark ? 0.34 : 0.08
            }
        };

        Button MakePillButton(string label, string? automationName = null, bool primary = false, double height = 30, double horizontalPad = 12)
        {
            var btn = new Button
            {
                Content = label,
                Height = height,
                Padding = new Thickness(horizontalPad, 0, horizontalPad, 0),
                FontSize = 12,
                FontWeight = primary ? FontWeights.SemiBold : FontWeights.Medium,
                Foreground = primary ? Brushes.White : foreground,
                Background = primary ? accent : fieldBg,
                BorderBrush = primary ? accent : islandBorder,
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand,
                VerticalAlignment = VerticalAlignment.Center
            };
            var border = new FrameworkElementFactory(typeof(Border)) { Name = "Pill" };
            border.SetValue(Border.CornerRadiusProperty, new CornerRadius(height / 2));
            border.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
            border.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
            border.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));
            border.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
            var presenter = new FrameworkElementFactory(typeof(ContentPresenter));
            presenter.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            presenter.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            border.AppendChild(presenter);
            var template = new ControlTemplate(typeof(Button)) { VisualTree = border };
            var hover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hover.Setters.Add(new Setter(Border.BackgroundProperty, primary ? accentHover : (isDark ? SnapTheme.Brush(0xffffffu, 32) : SnapTheme.Brush(0x0f172au, 22)), "Pill"));
            var pressed = new Trigger { Property = ButtonBase.IsPressedProperty, Value = true };
            pressed.Setters.Add(new Setter(UIElement.OpacityProperty, 0.85, "Pill"));
            var disabled = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
            disabled.Setters.Add(new Setter(UIElement.OpacityProperty, 0.42));
            template.Triggers.Add(hover);
            template.Triggers.Add(pressed);
            template.Triggers.Add(disabled);
            btn.Template = template;
            AutomationProperties.SetName(btn, automationName ?? label);
            return btn;
        }

        Border MakeHairline(double height = 18) => new()
        {
            Width = 1,
            Height = height,
            Background = islandBorder,
            Margin = new Thickness(4, 0, 4, 0),
            VerticalAlignment = VerticalAlignment.Center
        };

        var root = new Grid { Margin = new Thickness(14, 10, 14, 12) };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 0: 顶部规格 + 标注浮岛
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) }); // 1: 柔和视频舞台
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 2: 统一时间轴浮岛
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 3: 底部悬浮操作胶囊
        panel.Content = root;

        // ── 1. 顶部悬浮行：左侧规格徽章 + 右侧标注浮岛 ──
        var media = new MediaElement
        {
            LoadedBehavior = MediaState.Manual, UnloadedBehavior = MediaState.Close,
            Volume = 0.75, Stretch = Stretch.Uniform, ScrubbingEnabled = true
        };
        var poster = new Image { Stretch = Stretch.Uniform };
        BitmapSource reference;
        using (var handle = frames.Open()) reference = frames.Read(handle, 0);
        poster.Source = reference;
        var ink = new RecordingMarkupEditor(reference, marks, full, videoRate, palette);
        var timeline = new RecordingTimeline(full, videoRate, palette);
        int posterIndex = 0;
        media.Visibility = Visibility.Hidden;

        var topRow = new Grid { Margin = new Thickness(0, 0, 0, 10) };
        topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var specDot = new System.Windows.Shapes.Ellipse { Width = 7, Height = 7, Fill = accent, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 7, 0) };
        var specText = new TextBlock
        {
            FontFamily = new FontFamily("Consolas"), FontSize = 11.5, FontWeight = FontWeights.SemiBold,
            Foreground = foreground, VerticalAlignment = VerticalAlignment.Center
        };
        void UpdateSpecText()
        {
            string speedPart = Math.Abs(exportSpeed - 1.0) > 0.01 ? $" · {exportSpeed:0.##}×" : string.Empty;
            string audioPart = audio != null ? " · 含音频" : string.Empty;
            specText.Text = $"{frames.Width} × {frames.Height} · {videoRate}fps{speedPart}{audioPart}";
        }
        UpdateSpecText();
        var specStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        specStack.Children.Add(specDot);
        specStack.Children.Add(specText);
        var specBadge = MakeIsland(17, new Thickness(12, 0, 12, 0));
        specBadge.Height = 34;
        specBadge.Child = specStack;
        Grid.SetColumn(specBadge, 0);
        topRow.Children.Add(specBadge);

        var annotationIsland = MakeIsland(18, new Thickness(8, 3, 8, 3));
        annotationIsland.HorizontalAlignment = HorizontalAlignment.Right;
        annotationIsland.VerticalAlignment = VerticalAlignment.Center;
        annotationIsland.Child = ink.Controls;
        Grid.SetColumn(annotationIsland, 1);
        topRow.Children.Add(annotationIsland);
        Grid.SetRow(topRow, 0);
        root.Children.Add(topRow);

        // ── 2. 柔和视频舞台（去掉大黑边，标注属性胶囊悬浮于画布下沿不挤动画面） ──
        var scene = new Grid();
        scene.Children.Add(poster);
        scene.Children.Add(media);
        scene.Children.Add(ink);

        var stageFrame = new Border
        {
            CornerRadius = new CornerRadius(8),
            ClipToBounds = true,
            Background = isDark ? SnapTheme.Brush(0x0b0e14u) : SnapTheme.Brush(0xe2e8f0u, 96),
            Child = scene
        };

        var inspectorIsland = MakeIsland(16, new Thickness(10, 4, 10, 4));
        inspectorIsland.HorizontalAlignment = HorizontalAlignment.Center;
        inspectorIsland.VerticalAlignment = VerticalAlignment.Bottom;
        inspectorIsland.Margin = new Thickness(0, 0, 0, 10);
        inspectorIsland.Child = ink.Inspector;
        inspectorIsland.Visibility = ink.Inspector.Visibility;
        Panel.SetZIndex(inspectorIsland, 10);

        var stageHost = new Grid();
        stageHost.Children.Add(stageFrame);
        stageHost.Children.Add(inspectorIsland);

        var stageBorder = new Border
        {
            CornerRadius = new CornerRadius(12),
            Padding = new Thickness(10),
            Margin = new Thickness(0, 0, 0, 10),
            Background = isDark ? SnapTheme.Brush(0x0e1118u, 185) : SnapTheme.Brush(0xffffffu, 165),
            BorderBrush = islandBorder,
            BorderThickness = new Thickness(1),
            MinHeight = 200,
            Child = stageHost
        };
        Grid.SetRow(stageBorder, 1);
        root.Children.Add(stageBorder);

        // ── 3. 统一时间轴浮岛（播放头 + 帧步进 + 条件音量条 + 裁剪起止 + 胶片轨 + 进度） ──
        var time = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(20) };
        var play = new Button
        {
            Width = 30, Height = 30, Cursor = Cursors.Hand, Focusable = false,
            Background = accent, Foreground = Brushes.White, BorderThickness = new Thickness(0),
            Content = ToolbarGlyph.Make("play", 13, Brushes.White),
            ToolTip = "播放／暂停（空格）", IsEnabled = false,
            Margin = new Thickness(0, 0, 4, 0)
        };
        {
            var playPill = new FrameworkElementFactory(typeof(Border)) { Name = "Circle" };
            playPill.SetValue(Border.CornerRadiusProperty, new CornerRadius(15));
            playPill.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
            var pres = new FrameworkElementFactory(typeof(ContentPresenter));
            pres.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            pres.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            playPill.AppendChild(pres);
            var tpl = new ControlTemplate(typeof(Button)) { VisualTree = playPill };
            var hov = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hov.Setters.Add(new Setter(Border.BackgroundProperty, accentHover, "Circle"));
            var dis = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
            dis.Setters.Add(new Setter(UIElement.OpacityProperty, 0.45));
            tpl.Triggers.Add(hov);
            tpl.Triggers.Add(dis);
            play.Template = tpl;
            AutomationProperties.SetName(play, "播放／暂停");
        }

        var previousFrame = ToolbarGlyph.CreateButton("上一帧", "previous-frame", palette);
        var nextFrame = ToolbarGlyph.CreateButton("下一帧", "next-frame", palette);
        var clock = new TextBlock
        {
            VerticalAlignment = VerticalAlignment.Center, Foreground = foreground,
            Margin = new Thickness(6, 0, 6, 0), FontFamily = new FontFamily("Consolas"),
            FontSize = 12, FontWeight = FontWeights.SemiBold
        };
        AutomationProperties.SetName(clock, "当前播放时间");

        // 音量控件：带清晰的喇叭图标，且仅在本次录屏实际含音频轨道时显示，彻底消除无声录屏右上角莫名其妙的孤立滑块。
        var volume = new Slider
        {
            Width = 58, Minimum = 0, Maximum = 1, Value = media.Volume,
            VerticalAlignment = VerticalAlignment.Center, IsMoveToPointEnabled = true,
            ToolTip = "播放音量"
        };
        volume.ValueChanged += (_, _) => media.Volume = volume.Value;
        AutomationProperties.SetName(volume, "音量");
        var volumeStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var speakerGlyph = ToolbarGlyph.Make("volume", 13, muted);
        speakerGlyph.Margin = new Thickness(0, 0, 5, 0);
        volumeStack.Children.Add(speakerGlyph);
        volumeStack.Children.Add(volume);
        var volumePill = new Border
        {
            Background = fieldBg,
            BorderBrush = islandBorder,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(12),
            Padding = new Thickness(8, 2, 8, 2),
            Margin = new Thickness(4, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Visibility = audio != null ? Visibility.Visible : Visibility.Collapsed,
            Child = volumeStack
        };

        var tlLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        tlLeft.Children.Add(play);
        tlLeft.Children.Add(previousFrame);
        tlLeft.Children.Add(nextFrame);
        tlLeft.Children.Add(clock);
        tlLeft.Children.Add(volumePill);

        var tlRight = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        TextBox TimeField(string label, double initial)
        {
            tlRight.Children.Add(new TextBlock
            {
                Text = label, VerticalAlignment = VerticalAlignment.Center, Foreground = muted,
                FontSize = 11.5, Margin = new Thickness(6, 0, 4, 0)
            });
            var field = new TextBox
            {
                Width = 60, Height = 24, Text = TimeText(initial), FontFamily = new FontFamily("Consolas"),
                FontSize = 11.5, TextAlignment = TextAlignment.Right, VerticalContentAlignment = VerticalAlignment.Center,
                Padding = new Thickness(4, 0, 5, 0)
            };
            AutomationProperties.SetName(field, label + "秒数");
            tlRight.Children.Add(field);
            return field;
        }
        var startField = TimeField("开始", from);
        var endField = TimeField("结束", to);
        var reset = MakePillButton("恢复全段", "恢复全段", primary: false, height: 24, horizontalPad: 9);
        reset.FontSize = 11;
        reset.Margin = new Thickness(8, 0, 0, 0);
        tlRight.Children.Add(reset);

        var tlHeader = new DockPanel { LastChildFill = false };
        DockPanel.SetDock(tlLeft, Dock.Left);
        DockPanel.SetDock(tlRight, Dock.Right);
        tlHeader.Children.Add(tlLeft);
        tlHeader.Children.Add(tlRight);

        var timelineScroll = new ScrollViewer
        {
            Content = timeline, MaxHeight = 114, Margin = new Thickness(0, 7, 0, 5),
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Auto
        };

        var readyDot = new System.Windows.Shapes.Ellipse
        {
            Width = 6, Height = 6, Fill = accent, VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 6, 0)
        };
        var status = new TextBlock
        {
            Text = "正在加速准备视频…", VerticalAlignment = VerticalAlignment.Center,
            Foreground = muted, FontSize = 11.5, TextTrimming = TextTrimming.CharacterEllipsis
        };
        var statusLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        statusLeft.Children.Add(readyDot);
        statusLeft.Children.Add(status);

        var cancel = MakePillButton("取消导出", "取消导出", primary: false, height: 22, horizontalPad: 9);
        cancel.FontSize = 11;
        cancel.Margin = new Thickness(8, 0, 0, 0);
        cancel.Visibility = Visibility.Collapsed;
        cancel.Click += (_, _) => export?.Cancel();

        var progress = new ProgressBar
        {
            Width = 112, Height = 5, Minimum = 0, Maximum = 100, IsIndeterminate = true,
            VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 0, 0)
        };
        var statusRow = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(cancel, Dock.Right);
        DockPanel.SetDock(progress, Dock.Right);
        statusRow.Children.Add(cancel);
        statusRow.Children.Add(progress);
        statusRow.Children.Add(statusLeft);

        var timelineStack = new StackPanel();
        timelineStack.Children.Add(tlHeader);
        timelineStack.Children.Add(timelineScroll);
        timelineStack.Children.Add(statusRow);

        var timelineIsland = MakeIsland(14, new Thickness(12, 9, 12, 8));
        timelineIsland.Margin = new Thickness(0, 0, 0, 10);
        timelineIsland.Child = timelineStack;
        Grid.SetRow(timelineIsland, 2);
        root.Children.Add(timelineIsland);

        // ── 4. 底部悬浮操作胶囊（倍速一键外露 + GIF + MP4 主操作） ──
        var close = MakePillButton("关闭", "关闭", primary: false, height: 32, horizontalPad: 14);
        close.Click += (_, _) => panel.Close();

        var speedIcon = ToolbarGlyph.Make("speed", 13, foreground);
        speedIcon.Margin = new Thickness(0, 0, 5, 0);
        var speedText = new TextBlock { Text = "1×", FontFamily = new FontFamily("Consolas"), FontWeight = FontWeights.SemiBold, FontSize = 12, VerticalAlignment = VerticalAlignment.Center };
        var speedArrow = new TextBlock { Text = "⌄", FontSize = 11, Margin = new Thickness(4, -2, 0, 0), VerticalAlignment = VerticalAlignment.Center, Foreground = muted };
        var speedContent = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        speedContent.Children.Add(speedIcon);
        speedContent.Children.Add(speedText);
        speedContent.Children.Add(speedArrow);

        var speedPill = MakePillButton(string.Empty, "导出倍速", primary: false, height: 30, horizontalPad: 11);
        speedPill.Content = speedContent;
        speedPill.ToolTip = "一键切换播放与导出倍速（MP4 与 GIF 均生效）";

        var speedPopup = new Popup
        {
            PlacementTarget = speedPill,
            Placement = PlacementMode.Top,
            VerticalOffset = -6,
            StaysOpen = false,
            AllowsTransparency = true
        };

        void ApplySpeed(double val)
        {
            exportSpeed = val;
            bool nonDefault = Math.Abs(exportSpeed - 1.0) > 0.01;
            speedText.Text = $"{exportSpeed:0.##}×";
            speedText.Foreground = nonDefault ? accent : foreground;
            speedPill.Background = nonDefault ? accentSoft : fieldBg;
            speedPill.BorderBrush = nonDefault ? SnapTheme.Brush(0x0a84ffu, 110) : islandBorder;
            UpdateSpecText();
            if (opened)
            {
                try { media.SpeedRatio = exportSpeed; }
                catch (Exception) { }
            }
            if (export == null && opened) status.Text = RangeText();
        }

        speedPill.Click += (_, _) =>
        {
            var grid = new UniformGrid { Columns = 3, Width = 186 };
            foreach (double sp in SpeedChoices)
            {
                double val = sp;
                bool active = Math.Abs(exportSpeed - val) < 0.01;
                var chip = MakePillButton($"{val:0.##}×", $"倍速 {val:0.##}×", primary: active, height: 28, horizontalPad: 0);
                chip.FontFamily = new FontFamily("Consolas");
                chip.FontSize = 11.5;
                chip.Margin = new Thickness(2);
                chip.Click += (_, _) =>
                {
                    ApplySpeed(val);
                    speedPopup.IsOpen = false;
                };
                grid.Children.Add(chip);
            }
            var popStack = new StackPanel();
            popStack.Children.Add(new TextBlock
            {
                Text = "播放与导出倍速（MP4 / GIF）",
                FontSize = 10.5, FontWeight = FontWeights.SemiBold, Foreground = muted,
                Margin = new Thickness(4, 2, 4, 6)
            });
            popStack.Children.Add(grid);
            var popCard = MakeIsland(12, new Thickness(6));
            popCard.Background = isDark ? SnapTheme.Brush(0x1e222cu, 248) : SnapTheme.Brush(0xffffffu, 250);
            popCard.Child = popStack;
            speedPopup.Child = popCard;
            speedPopup.IsOpen = true;
        };

        var copyGif = MakePillButton("复制 GIF", "复制 GIF", primary: false, height: 30, horizontalPad: 12);
        var gifOptions = MakePillButton($"{gifRate}fps ⌄", "GIF 导出选项", primary: false, height: 30, horizontalPad: 9);
        gifOptions.FontSize = 11.5;
        gifOptions.Margin = new Thickness(4, 0, 0, 0);
        gifOptions.ToolTip = "GIF 帧率、尺寸、倍速与保存选项";

        var saveVideo = MakePillButton("保存视频…", "保存视频…", primary: false, height: 30, horizontalPad: 12);
        var copyVideo = MakePillButton("复制视频", "复制视频", primary: true, height: 32, horizontalPad: 16);
        copyVideo.Margin = new Thickness(6, 0, 0, 0);
        copyVideo.ToolTip = "将当前片段作为 MP4 文件复制（Ctrl+C）";

        var dockStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        dockStack.Children.Add(speedPill);
        dockStack.Children.Add(MakeHairline());
        dockStack.Children.Add(copyGif);
        dockStack.Children.Add(gifOptions);
        dockStack.Children.Add(MakeHairline());
        dockStack.Children.Add(saveVideo);
        dockStack.Children.Add(copyVideo);

        var actionDock = MakeIsland(22, new Thickness(8, 0, 8, 0));
        actionDock.Height = 44;
        actionDock.HorizontalAlignment = HorizontalAlignment.Center;
        actionDock.Child = dockStack;

        var footerGrid = new Grid();
        footerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        footerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        close.HorizontalAlignment = HorizontalAlignment.Left;
        close.Margin = new Thickness(0, 0, 10, 0);
        Grid.SetColumn(close, 0);
        Grid.SetColumn(actionDock, 1);
        footerGrid.Children.Add(close);
        footerGrid.Children.Add(actionDock);
        Grid.SetRow(footerGrid, 3);
        root.Children.Add(footerGrid);

        // ── 播放与时间轴联动 ──
        void SetHead(double value, bool showStill)
        {
            head = Math.Clamp(value, from, to);
            double visible = head >= to ? Math.Max(from, (Math.Ceiling(to * videoRate - 1e-7) - 1) / videoRate) : head;
            ink.SetTime(visible, to);
            timeline.Playhead(head);
            clock.Text = $"{head:0.000} / {full:0.000} s";
            if (!showStill) return;
            int index = frames.IndexAt(Math.Floor(visible * videoRate + 1e-7) / videoRate);
            if (index != posterIndex)
            {
                using var handle = frames.Open();
                poster.Source = frames.ReadFrame(handle, index, Math.Max(960, (int)Math.Ceiling(scene.ActualWidth *
                    VisualTreeHelper.GetDpi(scene).DpiScaleX)));
                posterIndex = index;
            }
            media.Visibility = Visibility.Hidden;
            poster.Visibility = Visibility.Visible;
        }
        void SetPlaying(bool value)
        {
            autoplay = value;
            if (!opened) return;
            if (value == playing) return;
            playing = value;
            play.Content = ToolbarGlyph.Make(value ? "pause" : "play", 13, Brushes.White);
            if (value)
            {
                if (head >= to) SetHead(from, false);
                media.Position = TimeSpan.FromSeconds(head);
                try { media.SpeedRatio = exportSpeed; }
                catch (Exception) { }
                media.Visibility = Visibility.Visible;
                poster.Visibility = Visibility.Collapsed;
                media.Play();
                time.Start();
            }
            else
            {
                time.Stop();
                media.Pause();
                SetHead(media.Position.TotalSeconds, true);
            }
        }
        void Seek(double seconds)
        {
            SetPlaying(false);
            SetHead(seconds, true);
            if (opened) media.Position = TimeSpan.FromSeconds(head);
        }
        void Step(int direction)
        {
            double current = playing ? media.Position.TotalSeconds : head;
            double last = Math.Max(from, (Math.Ceiling(to * videoRate - 1e-7) - 1) / videoRate);
            int index = (int)Math.Floor(Math.Min(current, last) * videoRate + 1e-7);
            Seek(Math.Clamp((index + direction) / (double)videoRate, from, last));
        }

        play.Click += (_, _) => SetPlaying(!playing);
        previousFrame.Click += (_, _) => Step(-1);
        nextFrame.Click += (_, _) => Step(1);
        reset.Click += (_, _) => ApplyRange(0, full, 0);

        time.Tick += (_, _) =>
        {
            if (!playing) return;
            if (media.Position.TotalSeconds >= to) media.Position = TimeSpan.FromSeconds(from);
            SetHead(media.Position.TotalSeconds, false);
        };
        ink.Pause += () => SetPlaying(false);
        ink.Seek += Seek;
        timeline.Marks(marks, ink.Selection);
        timeline.SelectMark += i => ink.SelectMark(i, true);
        timeline.MarkRange += ink.ChangeRange;
        timeline.Seek += Seek;
        timeline.Range(from, to);
        SetHead(from, true);

        string RangeText()
        {
            double selected = Math.Max(0, to - from);
            double effective = selected / exportSpeed;
            string speedInfo = Math.Abs(exportSpeed - 1.0) > 0.01 ? $"（{exportSpeed:0.##}× 后约 {effective:F2} 秒）" : string.Empty;
            string readyTag = previewReady && from == 0 && to == full && marks.Length == 0 && Math.Abs(exportSpeed - 1.0) < 0.01
                ? " · 已就绪，可瞬间复制" : string.Empty;
            return $"已选择 {selected:F2} 秒{speedInfo}{readyTag}";
        }

        ink.Changed += () =>
        {
            inspectorIsland.Visibility = ink.Inspector.Visibility;
            if (marks != ink.Items && export == null && opened) status.Text = RangeText();
            marks = ink.Items;
            timeline.Marks(marks, ink.Selection);
        };

        void ApplyRange(double start, double end, double seek)
        {
            trimStart = from = start;
            trimEnd = to = end;
            startField.Text = TimeText(from);
            endField.Text = TimeText(to);
            timeline.Range(from, to);
            Seek(seek);
            if (export == null && opened) status.Text = RangeText();
        }

        void Adjust(bool start, double value)
        {
            if (start) { double n = Math.Clamp(value, 0, Math.Max(0, to - minimum)); ApplyRange(n, to, n); }
            else { double n = Math.Clamp(value, Math.Min(full, from + minimum), full); ApplyRange(from, n, n); }
        }
        timeline.Trim += Adjust;

        void Commit(TextBox field, bool changeStart)
        {
            bool parsed = double.TryParse(field.Text, NumberStyles.Float, CultureInfo.CurrentCulture, out double value) ||
                double.TryParse(field.Text, NumberStyles.Float, CultureInfo.InvariantCulture, out value);
            if (!parsed || !double.IsFinite(value))
            {
                field.Text = TimeText(changeStart ? from : to);
                return;
            }
            Adjust(changeStart, value);
        }

        startField.LostKeyboardFocus += (_, _) => { if (startField.Text != TimeText(from)) Commit(startField, true); };
        endField.LostKeyboardFocus += (_, _) => { if (endField.Text != TimeText(to)) Commit(endField, false); };
        startField.PreviewKeyDown += (_, e) => { if (e.Key == Key.Enter) { Commit(startField, true); e.Handled = true; } };
        endField.PreviewKeyDown += (_, e) => { if (e.Key == Key.Enter) { Commit(endField, false); e.Handled = true; } };

        // ── 导出与菜单 ──
        saveVideo.Click += (_, _) => StartExport(".mp4", false);
        copyVideo.Click += (_, _) => StartExport(".mp4", true);
        copyGif.Click += (_, _) => StartExport(".gif", true);
        gifOptions.Click += (_, _) =>
        {
            var menu = new ContextMenu { PlacementTarget = gifOptions };
            var save = new MenuItem { Header = "保存 GIF…" };
            save.Click += (_, _) => _ = panel.Dispatcher.BeginInvoke(() => StartExport(".gif", false), DispatcherPriority.Background);
            menu.Items.Add(save);
            void Choices(string title, int[] values, int selected, Func<int, string> label, Action<int> choose)
            {
                var group = new MenuItem { Header = title };
                foreach (int n in values)
                {
                    int picked = n;
                    var item = new MenuItem { Header = label(picked), IsChecked = picked == selected };
                    item.Click += (_, _) => choose(picked);
                    group.Items.Add(item);
                }
                menu.Items.Add(group);
            }
            Choices("帧率", new[] { 10, 15, 24, 30 }, gifRate, n => $"{n} FPS", n => { gifRate = n; gifOptions.Content = $"{gifRate}fps ⌄"; });
            Choices("最长边", new[] { 640, 960, 1280, 1920, 0 }, gifLimit, n => n == 0 ? "原始尺寸" : $"{n} 像素", n => gifLimit = n);
            var speedGroup = new MenuItem { Header = "倍速" };
            foreach (double sp in SpeedChoices)
            {
                double val = sp;
                var item = new MenuItem { Header = $"{val:0.##}×", IsChecked = Math.Abs(exportSpeed - val) < 0.01 };
                item.Click += (_, _) => ApplySpeed(val);
                speedGroup.Items.Add(item);
            }
            menu.Items.Add(speedGroup);
            gifOptions.ContextMenu = menu;
            menu.IsOpen = true;
        };

        void UpdateProgressUi(double ratio, string prefix)
        {
            if (closed) return;
            _ = panel.Dispatcher.BeginInvoke(() =>
            {
                if (closed) return;
                int pct = Math.Clamp((int)Math.Round(ratio * 100), 0, 100);
                progress.IsIndeterminate = false;
                progress.Value = pct;
                progress.Visibility = Visibility.Visible;
                status.Text = $"{prefix} {pct}%";
            }, DispatcherPriority.Background);
        }

        prepareProgressSink = r =>
        {
            if (export == null && !previewReady) UpdateProgressUi(r, "正在加速准备视频…");
            else if (export != null && !previewReady) UpdateProgressUi(r, "正在导出…");
        };

        void SetExporting(bool busy)
        {
            foreach (var control in new UIElement[] { timeline, ink, ink.Controls, ink.Inspector, startField, endField, reset, speedPill, saveVideo, gifOptions, copyGif, copyVideo })
                control.IsEnabled = !busy;
            readyDot.Fill = busy ? accent : (previewReady ? readyBrush : accent);
            if (busy)
            {
                progress.IsIndeterminate = true;
                progress.Value = 0;
                progress.Visibility = Visibility.Visible;
            }
            else if (opened)
            {
                progress.Visibility = Visibility.Collapsed;
            }
            cancel.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        }

        void StartExport(string format, bool copy)
        {
            if (export != null || closed) return;
            var current = RunExportAsync();
            exporting = exporting is { IsCompleted: false } pending ? Task.WhenAll(pending, current) : current;
            async Task RunExportAsync()
            {
                try { await ExportAsync(format, copy); }
                catch (Exception error) { if (!closed) status.Text = $"导出失败：{error.Message}"; }
            }
        }

        async Task ExportAsync(string format, bool copy)
        {
            string path;
            if (copy)
            {
                string cache = Path.Combine(Settings.DirectoryPath, "RecordingClipboard");
                Directory.CreateDirectory(cache);
                path = Path.Combine(cache, $"TapSnap-{DateTime.Now:yyyy-MM-dd-HHmmss}-{Guid.NewGuid():N}{format}");
            }
            else
            {
                var dialog = new SaveFileDialog
                {
                    Filter = $"{format[1..].ToUpperInvariant()}|*{format}",
                    FileName = $"TapSnap-{DateTime.Now:yyyy-MM-dd-HHmmss}{format}"
                };
                if (dialog.ShowDialog(panel) != true) return;
                path = dialog.FileName;
            }
            using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token);
            export = cancellation;
            double start = from, end = to, speed = exportSpeed;
            int rate = gifRate, limit = gifLimit;
            var snapshotMarks = marks;
            string cacheKey = $"{format}|{start:F4}|{end:F4}|{speed:F3}|{rate}|{limit}|{MarksFingerprint(snapshotMarks)}";
            SetExporting(true);
            status.Text = "正在导出…";
            bool placedOnClipboard = false;
            try
            {
                if (exportCache.TryGetValue(cacheKey, out var cachedFile) && File.Exists(cachedFile))
                {
                    await Task.Run(() => CopyVideo(cachedFile, path, cancellation.Token), cancellation.Token);
                }
                else
                {
                    RecordingOverlay[] layers = [];
                    if (snapshotMarks.Any(m => m.Start < end && start < m.End))
                    {
                        int w = frames.Width & ~1, h = frames.Height & ~1;
                        if (format == ".gif")
                        {
                            using var input = frames.Open();
                            var frame = frames.ReadFrame(input, frames.IndexAt(start), limit);
                            w = frame.PixelWidth; h = frame.PixelHeight;
                        }
                        layers = RecordingOverlay.Prepare(snapshotMarks, reference, start, end, w, h, format == ".gif");
                    }
                    bool fullUntouchedMp4 = format == ".mp4" && start == 0 && end == full && layers.Length == 0 && Math.Abs(speed - 1.0) < 1e-6;
                    if (format == ".gif")
                        await Task.Run(() => SaveGif(path, start, end, rate, limit, cancellation.Token, layers, speed,
                            r => UpdateProgressUi(r, "正在导出 GIF…")), cancellation.Token);
                    else if (fullUntouchedMp4)
                    {
                        string original = await PrepareAsync().WaitAsync(cancellation.Token);
                        await Task.Run(() => CopyVideo(original, path, cancellation.Token), cancellation.Token);
                    }
                    else
                        await Task.Run(() => SaveMp4(path, start, end, cancellation.Token, layers, speed,
                            r => UpdateProgressUi(r, "正在导出视频…")), cancellation.Token);

                    // 把已导出的结果硬链接缓存到会话临时目录，再次复制或另存为同参数文件可毫秒级完成。
                    try
                    {
                        string cacheCopy = Path.Combine(frames.Folder, $"export-cache-{exportCache.Count}{format}");
                        await Task.Run(() => CopyVideo(path, cacheCopy, cancellation.Token), cancellation.Token);
                        exportCache[cacheKey] = cacheCopy;
                    }
                    catch (Exception) { }
                }

                if (copy && !closed)
                {
                    var files = new StringCollection { path };
                    var data = new DataObject();
                    if (format == ".gif") data.SetData("GIF", new MemoryStream(await File.ReadAllBytesAsync(path, cancellation.Token)), false);
                    cancellation.Token.ThrowIfCancellationRequested();
                    data.SetFileDropList(files);
                    Clipboard.SetDataObject(data, true);
                    placedOnClipboard = true;
                }
                readyDot.Fill = readyBrush;
                status.Text = !copy ? "已保存" : format == ".gif" ? "已复制 GIF" : "已复制视频";
            }
            catch (OperationCanceledException) { if (!closed) status.Text = "已取消导出"; }
            catch (Exception error) { if (!closed) status.Text = $"导出失败：{error.Message}"; }
            finally
            {
                export = null;
                if (!closed) SetExporting(false);
                if (copy && !placedOnClipboard) File.Delete(path);
            }
        }

        media.MediaOpened += (_, _) =>
        {
            if (closed) return;
            opened = true;
            previewReady = true;
            play.IsEnabled = true;
            readyDot.Fill = readyBrush;
            media.Pause();
            media.Position = TimeSpan.FromSeconds(head);
            try { media.SpeedRatio = exportSpeed; }
            catch (Exception) { }
            if (export == null) { progress.Visibility = Visibility.Collapsed; status.Text = RangeText(); }
            SetPlaying(autoplay);
        };
        media.MediaEnded += (_, _) =>
        {
            if (!opened || !playing) return;
            media.Position = TimeSpan.FromSeconds(from);
            media.Play();
        };
        media.MediaFailed += (_, failure) =>
        {
            opened = false;
            time.Stop();
            playing = false;
            play.IsEnabled = false;
            media.Visibility = Visibility.Hidden;
            poster.Visibility = Visibility.Visible;
            if (export == null) { progress.Visibility = Visibility.Collapsed; status.Text = $"无法播放视频：{failure.ErrorException.Message}"; }
        };
        panel.Loaded += async (_, _) =>
        {
            // 缩略图与 preview.mp4 独立并行落盘，缩略图先出不卡预览，预览就绪即播。
            _ = LoadThumbnailsAsync();
            try
            {
                var path = await warmPreparation;
                previewReady = true;
                if (!closed)
                {
                    media.Source = new Uri(path, UriKind.Absolute);
                    // Opening the media resource is lazy in manual mode.
                    media.Play();
                }
            }
            catch (OperationCanceledException) { }
            catch (Exception error)
            {
                if (!closed && export == null) { progress.Visibility = Visibility.Collapsed; status.Text = $"无法读取视频：{error.Message}"; }
            }

            async Task LoadThumbnailsAsync()
            {
                try
                {
                    var film = await thumbnails!;
                    if (!closed) timeline.SetFilm(film);
                }
                catch (OperationCanceledException) { }
                catch (Exception) { }
            }
        };
        panel.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape)
            {
                if (speedPopup.IsOpen) { speedPopup.IsOpen = false; e.Handled = true; return; }
                if (!ink.CancelTool()) panel.Close();
                e.Handled = true;
                return;
            }
            if (Keyboard.FocusedElement is TextBox or ComboBox) return;
            if (export == null && Keyboard.Modifiers == ModifierKeys.Control && e.Key is Key.Z or Key.Y)
            { ink.History(e.Key == Key.Y); e.Handled = true; return; }
            if (export == null && e.Key == Key.Delete) { ink.DeleteSelection(); e.Handled = true; return; }
            if (e.Key is Key.Left or Key.Right) { Step(e.Key == Key.Left ? -1 : 1); e.Handled = true; return; }
            if (e.Key == Key.C && Keyboard.Modifiers == ModifierKeys.Control && Keyboard.FocusedElement is not TextBox)
            { if (!e.IsRepeat) StartExport(".mp4", true); e.Handled = true; }
            if (e.Key == Key.Space && Keyboard.FocusedElement is not TextBox and not ComboBox)
            { SetPlaying(!playing); e.Handled = true; }
        };
        panel.Closed += (_, _) =>
        {
            closed = true;
            prepareProgressSink = null;
            speedPopup.IsOpen = false;
            time.Stop();
            media.Close();
            export?.Cancel();
            if (window == panel) window = null;
        };
        panel.Show();
        Desktop.BringToFront(panel);
    }

    private static string TimeText(double value) => value.ToString("0.###", CultureInfo.CurrentCulture);

    private static string MarksFingerprint(RecordingMark[] items)
    {
        if (items.Length == 0) return "none";
        var sb = new StringBuilder();
        foreach (var m in items)
        {
            var b = m.Shape.Bounds;
            var s = m.Shape.Style;
            sb.Append((int)m.Shape.Tool).Append(':').Append(m.Start.ToString("F4", CultureInfo.InvariantCulture))
              .Append('-').Append(m.End.ToString("F4", CultureInfo.InvariantCulture))
              .Append('@').Append(b.X.ToString("F1", CultureInfo.InvariantCulture)).Append(',')
              .Append(b.Y.ToString("F1", CultureInfo.InvariantCulture)).Append(',')
              .Append(b.Width.ToString("F1", CultureInfo.InvariantCulture)).Append(',')
              .Append(b.Height.ToString("F1", CultureInfo.InvariantCulture))
              .Append('#').Append(s.Color.ToString()).Append('|').Append(s.LineWidth.ToString("F1", CultureInfo.InvariantCulture))
              .Append('|').Append(s.FontSize.ToString("F1", CultureInfo.InvariantCulture))
              .Append('|').Append(m.Shape.Text).Append(';');
        }
        return sb.ToString();
    }

    private Task<string> PrepareAsync() => preparation ??= Task.Run(async () =>
    {
        string path = Path.Combine(frames.Folder, "preview.mp4");
        await SaveMp4(path, 0, duration.TotalSeconds, lifetime.Token, onProgress: r => prepareProgressSink?.Invoke(r));
        previewReady = true;
        return path;
    }, lifetime.Token);

    private static void CopyVideo(string source, string target, CancellationToken cancellation)
    {
        cancellation.ThrowIfCancellationRequested();
        string temporary = target + ".tapsnap-" + Guid.NewGuid().ToString("N");
        try
        {
            // 同卷优先走 NTFS 硬链接（<1ms 零拷贝，且源临时目录清理后剪贴板文件仍保持有效）。
            if (!CreateHardLinkW(temporary, source, IntPtr.Zero))
            {
                using (var input = File.OpenRead(source))
                using (var output = File.Create(temporary))
                {
                    var buffer = new byte[256 * 1024];
                    for (int read; (read = input.Read(buffer)) != 0;)
                    {
                        cancellation.ThrowIfCancellationRequested();
                        output.Write(buffer, 0, read);
                    }
                }
            }
            cancellation.ThrowIfCancellationRequested();
            File.Move(temporary, target, true);
        }
        finally { File.Delete(temporary); }
    }

    public void Dispose()
    {
        if (lifetime.IsCancellationRequested) return;
        lifetime.Cancel();
        window?.Close();
        _ = CleanAsync();
    }

    private async Task CleanAsync()
    {
        try { if (thumbnails != null) await thumbnails; }
        catch (Exception) { }
        try { if (preparation != null) await preparation; }
        catch (Exception) { }
        try { if (exporting != null) await exporting; }
        catch (Exception) { }
        frames.Clean();
        lifetime.Dispose();
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateHardLinkW(string lpFileName, string lpExistingFileName, IntPtr lpSecurityAttributes);
}
