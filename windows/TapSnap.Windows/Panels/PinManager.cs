using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using DrawingRect = System.Drawing.Rectangle;

namespace TapSnap.Windows;

internal sealed record PinInfo(Guid Id, string Group, int X, int Y, double Width, double Height, double Opacity,
    bool Topmost, bool ClickThrough, long ContentBytes = 0, int QuarterTurns = 0, bool FlipHorizontal = false,
    bool FlipVertical = false, string? SourceText = null);

internal static class PinShadowCatalog
{
    public static readonly string[] Styles =
    [
        "极光环境柔晕", "物理悬浮深影", "自适应取色溢光", "磨砂玻璃画框", "锐利纸片硬影", "电光聚焦微晕"
    ];

    public static string Resolve(string? raw) =>
        raw is not null && Styles.Contains(raw) ? raw : Styles[0];

    public static Color SampleAmbientColor(BitmapSource image)
    {
        try
        {
            var bgra = image.Format == PixelFormats.Bgra32 ? image : new FormatConvertedBitmap(image, PixelFormats.Bgra32, null, 0);
            int w = bgra.PixelWidth, h = bgra.PixelHeight;
            if (w < 2 || h < 2) return Color.FromRgb(0x63, 0x66, 0xf1);
            int stride = w * 4;
            byte[] row = new byte[stride];
            long rSum = 0, gSum = 0, bSum = 0, count = 0;
            int stepY = Math.Max(1, h / 12);
            int stepX = Math.Max(1, w / 16);
            for (int y = 0; y < h; y += stepY)
            {
                bgra.CopyPixels(new Int32Rect(0, y, w, 1), row, stride, 0);
                for (int x = 0; x < w; x += stepX)
                {
                    int idx = x * 4;
                    byte b = row[idx], g = row[idx + 1], r = row[idx + 2];
                    int max = Math.Max(r, Math.Max(g, b));
                    int min = Math.Min(r, Math.Min(g, b));
                    int weight = 1 + (max - min) / 24;
                    rSum += r * weight;
                    gSum += g * weight;
                    bSum += b * weight;
                    count += weight;
                }
            }
            if (count == 0) return Color.FromRgb(0x63, 0x66, 0xf1);
            return Color.FromRgb((byte)(rSum / count), (byte)(gSum / count), (byte)(bSum / count));
        }
        catch
        {
            return Color.FromRgb(0x63, 0x66, 0xf1);
        }
    }
}

internal sealed record PinPreferences(bool DoubleClickToClose = true, bool Shadow = true, bool Snap = true,
    bool HideInFullscreen = false, bool DefaultTopmost = true, double DefaultOpacity = 1,
    string ShadowStyle = "极光环境柔晕", double ShadowIntensity = 1.0, double ShadowSpread = 1.0);

internal sealed class PinManager
{
    private const long MaximumContentBytes = 512L * 1024 * 1024;
    private readonly string folder = Path.Combine(Settings.DirectoryPath, "Pins");
    private readonly List<PinInfo> closed = [];
    private readonly List<PinWindow> open = [];
    private readonly HashSet<string> groups = ["默认"];
    private readonly HashSet<string> hiddenGroups = [];
    private readonly DispatcherTimer fullscreenMonitor = new() { Interval = TimeSpan.FromMilliseconds(750) };
    private readonly StatusToast toast;
    private PinPreferences preferences = new();
    private Window? groupWindow;
    private bool allHidden;
    private bool otherAppFullscreen;
    private bool quitting;

    public Action<PinWindow>? OnEditPin { get; set; }
    public Action<PinWindow>? OnAddToDropZone { get; set; }

    public PinManager(StatusToast toast)
    {
        this.toast = toast;
        fullscreenMonitor.Tick += (_, _) =>
        {
            bool fullscreen = IsOtherForegroundFullscreen();
            if (fullscreen == otherAppFullscreen) return;
            otherAppFullscreen = fullscreen;
            RefreshVisibility();
        };
        try
        {
            var file = Path.Combine(folder, "index.json");
            if (!File.Exists(file)) return;
            var store = JsonSerializer.Deserialize<PinStore>(File.ReadAllText(file));
            if (store == null) return;
            preferences = store.Preferences ?? new PinPreferences();
            allHidden = store.AllHidden;
            foreach (string group in store.Groups) groups.Add(group);
            if (store.HiddenGroups is { } hidden) hiddenGroups.UnionWith(hidden);
            foreach (var pin in store.Closed.Take(20))
                if (TryRead(pin, out var saved, out _)) closed.Add(saved);
            long closedBytes = closed.Sum(item => item.ContentBytes);
            while (closedBytes > MaximumContentBytes) closedBytes -= RemoveOldestClosed();
            foreach (var pin in store.Open.Take(40))
                if (TryRead(pin, out var saved, out var image))
                {
                    MakeRoom(saved.ContentBytes);
                    Show(saved, image);
                }
            StartFullscreenMonitor();
            RefreshVisibility();
            Save();
        }
        catch (IOException) { }
        catch (JsonException) { }
    }

    public bool IsAllHidden => allHidden;
    public bool CanRestore => closed.Count > 0 && open.Count < 40;

    public void Add(BitmapSource image) => Add(image, null, null, null);

    public void Add(BitmapSource image, DrawingRect? screenRegion, Action? onPresented = null) =>
        Add(image, screenRegion, null, onPresented);

    public bool AddText(string text, bool isDark)
    {
        string trimmed = text.Trim();
        if (trimmed.Length == 0) return false;
        double scale = Desktop.ScaleForMonitor(Desktop.CursorMonitor);
        var rendered = PinTextRenderer.Render(trimmed, isDark, Math.Max(2.0, scale));
        if (rendered is null) return false;
        Add(rendered, null, trimmed, null);
        return true;
    }

    public void Add(BitmapSource image, DrawingRect? screenRegion, string? sourceText, Action? onPresented = null)
    {
        var bytes = ContentBytes(image);
        Directory.CreateDirectory(folder);
        double width, height;
        int x, y;
        DrawingRect? captured = null;
        double frameInset = PinWindow.FrameInset(preferences);
        if (screenRegion is { Width: > 0, Height: > 0 } rect)
        {
            var monitor = System.Windows.Forms.Screen.FromRectangle(rect).Bounds;
            double scale = Desktop.ScaleForMonitor(monitor);
            var frame = PinWindow.CaptureBounds(rect, frameInset, scale, monitor.Contains(rect));
            x = frame.X;
            y = frame.Y;
            width = frame.Width / scale;
            height = frame.Height / scale;
            if (monitor.IntersectsWith(rect)) captured = rect;
        }
        else
        {
            var cursor = Desktop.Cursor;
            var screen = System.Windows.Forms.Screen.FromPoint(cursor).WorkingArea;
            double scale = Desktop.ScaleForMonitor(screen);
            double logicalW = image.DpiX > 0 ? image.PixelWidth * 96d / image.DpiX : image.PixelWidth / scale;
            double logicalH = image.DpiY > 0 ? image.PixelHeight * 96d / image.DpiY : image.PixelHeight / scale;
            double maxLogicalW = Math.Max(64, screen.Width / scale * 0.92 - frameInset * 2);
            double maxLogicalH = Math.Max(64, screen.Height / scale * 0.92 - frameInset * 2);
            double fit = Math.Min(1, Math.Min(maxLogicalW / Math.Max(1, logicalW), maxLogicalH / Math.Max(1, logicalH)));
            width = Math.Max(32, logicalW * fit + frameInset * 2);
            height = Math.Max(32, logicalH * fit + frameInset * 2);
            int physW = Math.Max(32, (int)Math.Round(width * scale));
            int physH = Math.Max(32, (int)Math.Round(height * scale));
            x = Math.Clamp(cursor.X, screen.Left, Math.Max(screen.Left, screen.Right - physW));
            y = Math.Clamp(cursor.Y, screen.Top, Math.Max(screen.Top, screen.Bottom - physH));
        }
        var item = new PinInfo(Guid.NewGuid(), "默认", x, y, width, height,
            preferences.DefaultOpacity, preferences.DefaultTopmost, false, bytes, SourceText: sourceText);
        MakeRoom(bytes);
        var pin = Show(item, image, activate: true, onPresented: onPresented, captured: captured);
        void Persist()
        {
            try
            {
                if (bytes <= MaximumContentBytes) Images.Save(image, PathFor(item.Id));
                Save();
            }
            catch (IOException) { }
        }
        if (pin.IsVisible)
            _ = pin.Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(Persist));
        else
            Persist();
    }

    public void Toggle()
    {
        allHidden = !allHidden;
        RefreshVisibility();
        Save();
    }

    public bool Restore()
    {
        if (closed.Count == 0 || open.Count >= 40) return false;
        PinInfo info;
        BitmapSource image;
        while (!TryRead(closed[0], out info, out image))
        {
            closed.RemoveAt(0);
            if (closed.Count != 0) continue;
            Save();
            return false;
        }
        closed.RemoveAt(0);
        MakeRoom(info.ContentBytes);
        Show(info with { ClickThrough = false }, image, activate: true);
        allHidden = false;
        hiddenGroups.Remove(info.Group);
        RefreshVisibility();
        Save();
        return true;
    }

    public void Groups()
    {
        if (groupWindow is { } existing) { existing.Activate(); return; }
        var window = new Window { Title = "贴图分组", Width = 485, Height = 465, WindowStartupLocation = WindowStartupLocation.CenterScreen };
        SnapTheme.StyleWindow(window);
        groupWindow = window;
        window.Closed += (_, _) => groupWindow = null;
        var body = new DockPanel { Margin = new Thickness(12) };
        var groupActions = new WrapPanel { Margin = new Thickness(0, 0, 0, 6) };
        DockPanel.SetDock(groupActions, Dock.Top);
        body.Children.Add(groupActions);
        var name = new TextBox { Width = 135, Margin = new Thickness(2), VerticalContentAlignment = VerticalAlignment.Center };
        groupActions.Children.Add(name);
        groupActions.Children.Add(RecordingWindow.Button("贴图设置…", () => ShowOptions(window)));
        var rows = new StackPanel();
        void Refresh()
        {
            rows.Children.Clear();
            foreach (string group in groups.OrderBy(g => g))
            {
                var heading = new WrapPanel();
                var pins = open.Where(p => p.Info.Group == group).ToList();
                heading.Children.Add(new TextBlock { Text = $"{group}  ({pins.Count})", FontWeight = FontWeights.SemiBold, Margin = new Thickness(5) });
                heading.Children.Add(RecordingWindow.Button(hiddenGroups.Contains(group) ? "显示" : "隐藏", () =>
                {
                    if (!hiddenGroups.Remove(group)) hiddenGroups.Add(group);
                    RefreshVisibility();
                    Save();
                    Refresh();
                }));
                if (group != "默认")
                {
                    heading.Children.Add(RecordingWindow.Button("重命名", () =>
                    {
                        var newName = name.Text.Trim();
                        if (newName.Length == 0 || !groups.Add(newName)) return;
                        groups.Remove(group);
                        if (hiddenGroups.Remove(group)) hiddenGroups.Add(newName);
                        foreach (var pin in pins) pin.Info = pin.Info with { Group = newName };
                        RewriteClosedGroup(group, newName);
                        Save();
                        Refresh();
                    }));
                    heading.Children.Add(RecordingWindow.Button("删除", () =>
                    {
                        groups.Remove(group);
                        hiddenGroups.Remove(group);
                        foreach (var pin in pins) pin.Info = pin.Info with { Group = "默认" };
                        RewriteClosedGroup(group, "默认");
                        RefreshVisibility();
                        Save();
                        Refresh();
                    }));
                }
                rows.Children.Add(heading);
                foreach (var pin in pins)
                {
                    var row = new WrapPanel { Margin = new Thickness(15, 0, 0, 4) };
                    row.Children.Add(new Image { Source = pin.Image, Width = 64, Height = 43 });
                    row.Children.Add(RecordingWindow.Button("显示", () => Reveal(pin)));
                    row.Children.Add(RecordingWindow.Button("恢复鼠标交互", () => { pin.SetClickThrough(false); Reveal(pin); }));
                    var move = new ComboBox { ItemsSource = groups.ToArray(), SelectedItem = group, MinWidth = 100, Margin = new Thickness(4) };
                    move.SelectionChanged += (_, _) =>
                    {
                        if (move.SelectedItem is not string dest || dest == pin.Info.Group) return;
                        pin.Info = pin.Info with { Group = dest };
                        RefreshVisibility();
                        Save();
                        Refresh();
                    };
                    row.Children.Add(move);
                    row.Children.Add(RecordingWindow.Button("关闭", () => { pin.Close(); Refresh(); }));
                    rows.Children.Add(row);
                }
            }
        }
        groupActions.Children.Add(RecordingWindow.Button("新建分组", () =>
        {
            if (name.Text.Trim() is { Length: > 0 } text && groups.Add(text)) { Save(); Refresh(); }
        }));
        groupActions.Children.Add(RecordingWindow.Button("清空已关闭", () =>
        {
            if (closed.Count == 0 || MessageBox.Show(window, "清空后将无法恢复这些贴图。", "清空已关闭的贴图",
                    MessageBoxButton.OKCancel, MessageBoxImage.Question) != MessageBoxResult.OK) return;
            while (closed.Count > 0) RemoveOldestClosed();
            Save();
        }));
        body.Children.Add(new ScrollViewer { Content = rows });
        window.Content = body;
        Refresh();
        window.Show();
    }

    public bool ReplaceImage(Guid id, BitmapSource newImage)
    {
        var pin = open.FirstOrDefault(p => p.Info.Id == id);
        if (pin == null) return false;
        long bytes = ContentBytes(newImage);
        pin.ReplaceImage(newImage, bytes);
        try
        {
            Directory.CreateDirectory(folder);
            if (bytes <= MaximumContentBytes) Images.Save(newImage, PathFor(id));
            Save();
        }
        catch (IOException) { }
        pin.Activate();
        Keyboard.Focus(pin);
        return true;
    }

    private PinWindow Show(PinInfo info, BitmapSource image, bool activate = false, Action? onPresented = null,
                           DrawingRect? captured = null)
    {
        var pin = new PinWindow(
            info,
            image,
            preferences,
            toast,
            style => SetPreferences(preferences with { Shadow = true, ShadowStyle = style }),
            captured,
            onEdit: w => OnEditPin?.Invoke(w),
            onAddToDropZone: w => OnAddToDropZone?.Invoke(w));
        open.Add(pin);
        pin.Changed += Save;
        pin.Closed += (_, _) =>
        {
            bool wasManaged = open.Remove(pin);
            if (quitting) return;
            if (!wasManaged) return;
            if (pin.Info.ContentBytes <= MaximumContentBytes)
                closed.Insert(0, pin.Info);
            while (closed.Count > 20) RemoveOldestClosed();
            Save();
        };
        if (ShouldShow(pin))
        {
            if (onPresented is not null)
            {
                Action? pending = onPresented;
                EventHandler? onRendered = null;
                EventHandler? onClosed = null;
                void Notify()
                {
                    var callback = pending;
                    if (callback is null) return;
                    pending = null;
                    if (onRendered is not null) { pin.ContentRendered -= onRendered; onRendered = null; }
                    if (onClosed is not null) { pin.Closed -= onClosed; onClosed = null; }
                    callback();
                    if (activate && !info.ClickThrough && pin.IsVisible)
                    {
                        pin.Activate();
                        Keyboard.Focus(pin);
                    }
                }
                onRendered = (_, _) => Notify();
                onClosed = (_, _) => Notify();
                pin.ContentRendered += onRendered;
                pin.Closed += onClosed;
            }
            pin.Show();
            if (onPresented is null && activate && !info.ClickThrough)
            {
                pin.Activate();
                Keyboard.Focus(pin);
            }
        }
        else
        {
            onPresented?.Invoke();
        }
        return pin;
    }

    public void Shutdown()
    {
        Save();
        quitting = true;
        fullscreenMonitor.Stop();
    }

    private string PathFor(Guid id) => Path.Combine(folder, id + ".png");

    private static long ContentBytes(BitmapSource image) =>
        (long)image.PixelWidth * image.PixelHeight * Math.Max(4, (image.Format.BitsPerPixel + 7) / 8);

    private bool TryRead(PinInfo info, out PinInfo saved, out BitmapSource image)
    {
        saved = info;
        image = null!;
        if (info.ContentBytes > MaximumContentBytes || !File.Exists(PathFor(info.Id))) return false;
        try
        {
            image = Images.Read(PathFor(info.Id));
            saved = info with { ContentBytes = ContentBytes(image), Group = groups.Contains(info.Group) ? info.Group : "默认" };
            return saved.ContentBytes <= MaximumContentBytes;
        }
        catch (Exception error) when (error is IOException or FileFormatException or NotSupportedException)
        {
            return false;
        }
    }

    private void MakeRoom(long newBytes)
    {
        long total = newBytes + open.Sum(pin => pin.Info.ContentBytes) + closed.Sum(pin => pin.ContentBytes);
        while (closed.Count > 0 && total > MaximumContentBytes)
            total -= RemoveOldestClosed();
        while (open.Count > 0 && (open.Count >= 40 || total > MaximumContentBytes))
        {
            var oldest = open[0];
            total -= oldest.Info.ContentBytes;
            // Evicted windows no longer have a manifest entry or a restorable file.
            open.RemoveAt(0);
            oldest.Close();
            File.Delete(PathFor(oldest.Info.Id));
        }
    }

    private long RemoveOldestClosed()
    {
        var oldest = closed[^1];
        closed.RemoveAt(closed.Count - 1);
        File.Delete(PathFor(oldest.Id));
        return oldest.ContentBytes;
    }

    private void RewriteClosedGroup(string group, string replacement)
    {
        for (int i = 0; i < closed.Count; i++)
            if (closed[i].Group == group)
                closed[i] = closed[i] with { Group = replacement };
    }

    private bool ShouldShow(PinWindow pin) => !allHidden && !hiddenGroups.Contains(pin.Info.Group) &&
                                               !(preferences.HideInFullscreen && otherAppFullscreen);

    private void RefreshVisibility()
    {
        foreach (var pin in open)
        {
            bool visible = ShouldShow(pin);
            if (visible && !pin.IsVisible) pin.Show();
            else if (!visible && pin.IsVisible) pin.Hide();
        }
    }

    private void Reveal(PinWindow pin)
    {
        allHidden = false;
        hiddenGroups.Remove(pin.Info.Group);
        RefreshVisibility();
        if (pin.IsVisible) pin.Activate();
        Save();
    }

    private void ShowOptions(Window owner)
    {
        var panel = PreferencesContent();
        panel.Margin = new Thickness(14);
        var window = new Window
        {
            Owner = owner, Title = "贴图设置", Content = panel, Width = 335, SizeToContent = SizeToContent.Height,
            WindowStartupLocation = WindowStartupLocation.CenterOwner, ResizeMode = ResizeMode.NoResize, ShowInTaskbar = false
        };
        SnapTheme.StyleWindow(window);
        panel.Children.Add(RecordingWindow.Button("完成", window.Close));
        window.Closed += (_, _) => Save();
        window.ShowDialog();
    }

    public StackPanel PreferencesContent()
    {
        var panel = new StackPanel();
        var appearance = SettingsLayout.Group(panel, "阴影与外观");
        SettingsLayout.Toggle(appearance, "显示阴影", preferences.Shadow,
            v => SetPreferences(preferences with { Shadow = v }));
        var styleBox = new ComboBox
        {
            ItemsSource = PinShadowCatalog.Styles,
            SelectedItem = PinShadowCatalog.Resolve(preferences.ShadowStyle),
            Width = 152
        };
        styleBox.ToolTip = "在桌面贴图上右键也可快速切换";
        styleBox.SelectionChanged += (_, _) =>
        {
            if (styleBox.SelectedItem is string s)
                SetPreferences(preferences with { ShadowStyle = s });
        };
        SettingsLayout.Row(appearance, "阴影样式", styleBox);
        SettingsLayout.Slider(appearance, "阴影浓淡", 50, 160,
            Math.Round(preferences.ShadowIntensity * 100), 10,
            v => SetPreferences(preferences with { ShadowIntensity = v / 100d }, save: false), Save, "%");
        SettingsLayout.Slider(appearance, "扩散范围", 60, 150,
            Math.Round(preferences.ShadowSpread * 100), 10,
            v => SetPreferences(preferences with { ShadowSpread = v / 100d }, save: false), Save, "%");
        SettingsLayout.Slider(appearance, "默认不透明度", 15, 100,
            preferences.DefaultOpacity * 100, 1,
            v => SetPreferences(preferences with { DefaultOpacity = v / 100d }, save: false), Save, "%");

        var rows = SettingsLayout.Group(panel, "行为");
        Option("默认置顶", preferences.DefaultTopmost, value => preferences with { DefaultTopmost = value });
        Option("双击关闭贴图", preferences.DoubleClickToClose, value => preferences with { DoubleClickToClose = value });
        Option("拖动时吸附到屏幕边缘", preferences.Snap, value => preferences with { Snap = value });
        Option("其他应用全屏时隐藏", preferences.HideInFullscreen, value => preferences with { HideInFullscreen = value });
        return panel;

        void Option(string title, bool value, Func<bool, PinPreferences> apply) =>
            SettingsLayout.Toggle(rows, title, value, v => SetPreferences(apply(v)));
    }

    private void SetPreferences(PinPreferences updated, bool save = true)
    {
        var previous = preferences;
        preferences = updated;
        foreach (var pin in open)
            pin.UpdatePreferences(previous, updated);
        StartFullscreenMonitor();
        RefreshVisibility();
        if (save) Save();
    }

    private void StartFullscreenMonitor()
    {
        if (preferences.HideInFullscreen)
        {
            otherAppFullscreen = IsOtherForegroundFullscreen();
            fullscreenMonitor.Start();
        }
        else
        {
            fullscreenMonitor.Stop();
            otherAppFullscreen = false;
        }
    }

    private static bool IsOtherForegroundFullscreen()
    {
        IntPtr window = GetForegroundWindow();
        if (window == IntPtr.Zero || GetWindowThreadProcessId(window, out uint process) == 0 || process == Environment.ProcessId)
            return false;
        if (DwmGetWindowAttribute(window, 9, out var rect, Marshal.SizeOf<ForegroundRect>()) != 0)
            return false;
        if (rect.Right - rect.Left < 1 || rect.Bottom - rect.Top < 1) return false;
        var foreground = DrawingRect.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom);
        var screen = System.Windows.Forms.Screen.FromRectangle(foreground);
        var bounds = screen.Bounds;
        if (Math.Abs(bounds.Left - foreground.Left) > 2 || Math.Abs(bounds.Top - foreground.Top) > 2 ||
            Math.Abs(bounds.Right - foreground.Right) > 2 || Math.Abs(bounds.Bottom - foreground.Bottom) > 2)
            return false;
        // A normal maximized overlapped window can cover the work area when the taskbar auto-hides.
        return (GetWindowLongW(window, -16) & 0x00C00000) == 0 || screen.WorkingArea != bounds;
    }

    private void Save()
    {
        Directory.CreateDirectory(folder);
        var path = Path.Combine(folder, "index.json");
        var snapshot = new PinStore(open.Select(p => p.Info).Where(p => p.ContentBytes <= MaximumContentBytes).ToArray(),
            closed.ToArray(), groups.ToArray(), hiddenGroups.ToArray(), allHidden, preferences);
        File.WriteAllText(path + ".tmp", JsonSerializer.Serialize(snapshot));
        File.Move(path + ".tmp", path, true);
    }

    private sealed record PinStore(PinInfo[] Open, PinInfo[] Closed, string[] Groups,
        string[]? HiddenGroups = null, bool AllHidden = false, PinPreferences? Preferences = null);

    [StructLayout(LayoutKind.Sequential)] private struct ForegroundRect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("dwmapi.dll")] private static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out ForegroundRect rect, int size);
    [DllImport("user32.dll")] private static extern int GetWindowLongW(IntPtr window, int index);
}

internal sealed class PinWindow : Window
{
    public PinInfo Info { get; set; }
    public BitmapSource Image { get; private set; }
    public event Action? Changed;
    private BitmapSource original;
    private readonly Border imageFrame;
    private readonly Image imageView;
    private readonly PinTextSelectionOverlay textOverlay;
    private Color ambientColor;
    private readonly Action<string>? selectShadowStyle;
    private readonly Action<PinWindow>? onEdit;
    private readonly Action<PinWindow>? onAddToDropZone;
    private readonly DispatcherTimer persistTimer = new() { Interval = TimeSpan.FromMilliseconds(350) };
    private readonly DispatcherTimer zoomSettleTimer = new() { Interval = TimeSpan.FromMilliseconds(180) };
    private CancellationTokenSource? ocrCts;
    private bool ocrStarted;
    private PinPreferences preferences;
    private bool zoomAnimating;
    private double curPhysW, curPhysH;
    private double targetPhysW, targetPhysH;
    private double anchorRatioX = 0.5, anchorRatioY = 0.5;
    private double anchorScreenX, anchorScreenY;
    private long lastZoomTick;

    public PinWindow(PinInfo info, BitmapSource image, PinPreferences preferences, StatusToast toast,
                     Action<string>? selectShadowStyle = null, DrawingRect? captured = null,
                     Action<PinWindow>? onEdit = null, Action<PinWindow>? onAddToDropZone = null)
    {
        Info = info;
        this.preferences = preferences;
        this.selectShadowStyle = selectShadowStyle;
        this.onEdit = onEdit;
        this.onAddToDropZone = onAddToDropZone;
        original = Image = image;
        ambientColor = PinShadowCatalog.SampleAmbientColor(image);
        Title = "TapSnap 贴图";
        Width = info.Width;
        Height = info.Height;
        MinWidth = MinHeight = 32;
        ShowInTaskbar = false;
        ShowActivated = false;
        Focusable = true;
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ResizeMode = ResizeMode.NoResize;
        Topmost = info.Topmost;
        Opacity = info.Opacity;
        imageView = new Image { Source = image, Stretch = Stretch.Uniform };
        RenderOptions.SetBitmapScalingMode(imageView, BitmapScalingMode.HighQuality);
        textOverlay = new PinTextSelectionOverlay(text =>
        {
            Clipboard.SetText(text);
            toast.Show($"已复制 {text.Length} 个字符");
        });
        var stage = new Grid();
        stage.Children.Add(imageView);
        stage.Children.Add(textOverlay);
        stage.PreviewMouseMove += (_, e) =>
        {
            if (string.IsNullOrEmpty(Info.SourceText)) EnsurePinOcr();
            textOverlay.UpdateHover(e.GetPosition(textOverlay));
        };
        stage.MouseLeave += (_, _) => textOverlay.ClearHover();
        imageFrame = new Border { Child = stage };
        Content = imageFrame;
        UpdateShadow();
        ApplyImageTransform();
        Loaded += (_, _) =>
        {
            if (string.IsNullOrEmpty(Info.SourceText)) EnsurePinOcr();
        };
        SourceInitialized += (_, _) =>
        {
            Desktop.DisableTransitions(this);
            var region = captured.GetValueOrDefault();
            var screen = captured.HasValue ? System.Windows.Forms.Screen.FromRectangle(region).Bounds : DrawingRect.Empty;
            if (screen.IntersectsWith(region))
            {
                // A valid screenshot can have its transparent shadow corner in a desktop gap.
                void PlaceCapture(double dpi)
                {
                    var frame = CaptureBounds(region, FrameInset(this.preferences), dpi, screen.Contains(region));
                    MinWidth = Math.Min(32, frame.Width / dpi);
                    MinHeight = Math.Min(32, frame.Height / dpi);
                    Width = frame.Width / dpi;
                    Height = frame.Height / dpi;
                    if (!Desktop.TryWindowBounds(this, out var actual) || actual != frame) Desktop.Place(this, frame);
                    Info = Info with { X = frame.X, Y = frame.Y, Width = Width, Height = Height };
                }
                PlaceCapture(Desktop.ScaleForMonitor(screen));
                // WM_DPICHANGED can adjust the suggested bounds when the HWND first crosses the seam.
                void AlignAfterDpiChange(object sender, RoutedEventArgs args)
                {
                    Loaded -= AlignAfterDpiChange;
                    PlaceCapture(VisualTreeHelper.GetDpi(this).DpiScaleX);
                }
                Loaded += AlignAfterDpiChange;
            }
            else
            {
                var location = new System.Drawing.Point(info.X, info.Y);
                if (!Desktop.Monitors().Any(d => d.Bounds.Contains(location))) location = Desktop.Cursor;
                var monitor = System.Windows.Forms.Screen.FromPoint(location).Bounds;
                double scale = Desktop.ScaleForMonitor(monitor);
                int physW = Math.Max(32, (int)Math.Round(info.Width * scale));
                int physH = Math.Max(32, (int)Math.Round(info.Height * scale));
                Desktop.Place(this, new DrawingRect(location.X, location.Y, physW, physH));
            }
            Desktop.Exclude(this);
            if (Info.ClickThrough) ApplyClickThrough(true);
        };
        persistTimer.Tick += (_, _) =>
        {
            persistTimer.Stop();
            Changed?.Invoke();
        };
        zoomSettleTimer.Tick += (_, _) =>
        {
            zoomSettleTimer.Stop();
            if (!zoomAnimating)
                RenderOptions.SetBitmapScalingMode(imageView, BitmapScalingMode.HighQuality);
        };
        Closed += (_, _) =>
        {
            StopZoomAnimation(restoreQuality: false);
            persistTimer.Stop();
            zoomSettleTimer.Stop();
            ocrCts?.Cancel();
            ocrCts?.Dispose();
            ocrCts = null;
            imageView.Source = null;
        };
        Activated += (_, _) => Keyboard.Focus(this);
        MouseLeftButtonDown += (_, e) =>
        {
            if (e.Handled) return;
            textOverlay.ClearSelection();
            StopZoomAnimation(restoreQuality: true);
            Activate();
            Keyboard.Focus(this);
            if (e.ClickCount == 2 && this.preferences.DoubleClickToClose) { Close(); return; }
            DragMove();
            var hwnd = new WindowInteropHelper(this).Handle;
            if (GetWindowRect(hwnd, out var frame))
            {
                var monitor = Desktop.CursorMonitor;
                int x = frame.Left, y = frame.Top;
                if (this.preferences.Snap)
                {
                    if (Math.Abs(x - monitor.Left) < 16) x = monitor.Left;
                    if (Math.Abs(y - monitor.Top) < 16) y = monitor.Top;
                    if (Math.Abs(frame.Right - monitor.Right) < 16) x = monitor.Right - (frame.Right - frame.Left);
                    if (Math.Abs(frame.Bottom - monitor.Bottom) < 16) y = monitor.Bottom - (frame.Bottom - frame.Top);
                    Desktop.Place(this, new DrawingRect(x, y, 1, 1), keepSize: true);
                }
                Info = Info with { X = x, Y = y };
                Changed?.Invoke();
            }
        };
        MouseWheel += (_, e) =>
        {
            if (Keyboard.Modifiers.HasFlag(ModifierKeys.Control))
            {
                double delta = 0.08 * (e.Delta / 120.0);
                Opacity = Math.Clamp(Opacity + delta, 0.15, 1);
                Info = Info with { Opacity = Opacity };
                SchedulePersist();
            }
            else
            {
                ZoomByWheel(e.Delta);
            }
            e.Handled = true;
        };
        ContextMenu = new ContextMenu();
        MenuItem? copySelectedMenuItem = null;
        if (!string.IsNullOrEmpty(info.SourceText))
        {
            Add("复制文字", () => Clipboard.SetText(Info.SourceText!));
            Add("复制为图片", () => Images.Copy(Image));
            Add("移入暂存空间", () => this.onAddToDropZone?.Invoke(this));
        }
        else
        {
            copySelectedMenuItem = new MenuItem { Header = "复制选中文字", Visibility = Visibility.Collapsed };
            copySelectedMenuItem.Click += (_, _) =>
            {
                if (textOverlay.SelectedText is { Length: > 0 } selected)
                {
                    Clipboard.SetText(selected);
                    toast.Show($"已复制 {selected.Length} 个字符");
                    textOverlay.ClearSelection();
                }
            };
            ContextMenu.Items.Add(copySelectedMenuItem);
            Add("重新编辑…", () => this.onEdit?.Invoke(this));
            Add("复制", () => Images.Copy(Image));
            var recognize = new MenuItem { Header = "识别并复制文字" };
            recognize.Click += async (_, _) =>
            {
                recognize.IsEnabled = false;
                using var cancellation = new CancellationTokenSource();
                void Cancel(object? sender, EventArgs e) => cancellation.Cancel();
                Closed += Cancel;
                try { await RecognitionService.RunQuickOcrAsync(Image, toast, cancellation.Token); }
                finally { Closed -= Cancel; recognize.IsEnabled = true; }
            };
            ContextMenu.Items.Add(recognize);
            Add("移入暂存空间", () => this.onAddToDropZone?.Invoke(this));
        }
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape && textOverlay.HasSelection)
            {
                e.Handled = true;
                textOverlay.ClearSelection();
                return;
            }
            if (e.Key is Key.Escape or Key.Delete or Key.Back ||
                (e.Key == Key.W && Keyboard.Modifiers == ModifierKeys.Control))
            {
                e.Handled = true;
                Close();
                return;
            }
            if ((e.Key == Key.E && Keyboard.Modifiers is ModifierKeys.None or ModifierKeys.Control) &&
                string.IsNullOrEmpty(Info.SourceText))
            {
                e.Handled = true;
                this.onEdit?.Invoke(this);
                return;
            }
            if (e.Key == Key.C && Keyboard.Modifiers == ModifierKeys.Control)
            {
                e.Handled = true;
                if (textOverlay.SelectedText is { Length: > 0 } selected)
                {
                    Clipboard.SetText(selected);
                    toast.Show($"已复制 {selected.Length} 个字符");
                    return;
                }
                if (!string.IsNullOrEmpty(Info.SourceText)) Clipboard.SetText(Info.SourceText);
                else Images.Copy(Image);
            }
        };
        Add("保存", () => Images.SaveWithDialog(Image));
        Add("向右旋转", () => Rotate(1));
        Add("向左旋转", () => Rotate(-1));
        Add("水平翻转", () => Flip(horizontal: true));
        Add("垂直翻转", () => Flip(horizontal: false));
        Add("置顶 / 取消置顶", () => { Topmost = !Topmost; Info = Info with { Topmost = Topmost }; Changed?.Invoke(); });
        var shadowMenu = new MenuItem { Header = "阴影样式" };
        foreach (string styleName in PinShadowCatalog.Styles)
        {
            string s = styleName;
            var item = new MenuItem { Header = s };
            item.Click += (_, _) => selectShadowStyle?.Invoke(s);
            shadowMenu.Items.Add(item);
        }
        ContextMenu.Opened += (_, _) =>
        {
            if (copySelectedMenuItem is not null)
                copySelectedMenuItem.Visibility = textOverlay.HasSelection ? Visibility.Visible : Visibility.Collapsed;
            string current = PinShadowCatalog.Resolve(this.preferences.ShadowStyle);
            foreach (var entry in shadowMenu.Items.OfType<MenuItem>())
                entry.IsChecked = this.preferences.Shadow && Equals(entry.Header, current);
        };
        ContextMenu.Items.Add(shadowMenu);
        Add("鼠标穿透", () => SetClickThrough(true));
        Add("关闭", Close);
    }

    public void ReplaceImage(BitmapSource updated, long contentBytes)
    {
        original = Image = updated;
        ambientColor = PinShadowCatalog.SampleAmbientColor(updated);
        imageView.Source = updated;
        double inset = FrameInset(preferences);
        double scale = Math.Max(1.0, Desktop.ScaleForMonitor(Desktop.CursorMonitor));
        double logicalW = updated.DpiX > 0 ? updated.PixelWidth * 96d / updated.DpiX : updated.PixelWidth / scale;
        double logicalH = updated.DpiY > 0 ? updated.PixelHeight * 96d / updated.DpiY : updated.PixelHeight / scale;
        double newW = Math.Max(32, logicalW + inset * 2);
        double newH = Math.Max(32, logicalH + inset * 2);
        Width = newW;
        Height = newH;
        Info = Info with
        {
            Width = newW,
            Height = newH,
            ContentBytes = contentBytes,
            QuarterTurns = 0,
            FlipHorizontal = false,
            FlipVertical = false,
            SourceText = null
        };
        ocrCts?.Cancel();
        ocrStarted = false;
        textOverlay.SetLines([], updated.PixelWidth, updated.PixelHeight);
        UpdateShadow();
        EnsurePinOcr();
        Changed?.Invoke();
    }

    public void SetClickThrough(bool value)
    {
        ApplyClickThrough(value);
        Info = Info with { ClickThrough = value };
        Changed?.Invoke();
    }

    private void ApplyClickThrough(bool value)
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd == IntPtr.Zero) return;
        int style = GetWindowLongW(hwnd, -20);
        // WS_EX_TRANSPARENT forwards mouse input to underlying windows for layered windows.
        SetWindowLongW(hwnd, -20, value ? style | 0x20 : style & ~0x20);
    }

    public void UpdatePreferences(PinPreferences previous, PinPreferences updated)
    {
        preferences = updated;
        if (previous.Shadow != updated.Shadow ||
            previous.ShadowStyle != updated.ShadowStyle ||
            Math.Abs(previous.ShadowIntensity - updated.ShadowIntensity) > 0.001 ||
            Math.Abs(previous.ShadowSpread - updated.ShadowSpread) > 0.001)
            UpdateShadow();
        if (previous.DefaultTopmost != updated.DefaultTopmost)
        {
            Topmost = updated.DefaultTopmost;
            Info = Info with { Topmost = Topmost };
        }
        if (previous.DefaultOpacity != updated.DefaultOpacity)
        {
            Opacity = updated.DefaultOpacity;
            Info = Info with { Opacity = Opacity };
        }
    }

    internal static double FrameInset(PinPreferences prefs)
    {
        if (!prefs.Shadow) return 0;
        double spread = Math.Clamp(prefs.ShadowSpread, 0.6, 1.5);
        double margin = Math.Round(12 * spread);
        return PinShadowCatalog.Resolve(prefs.ShadowStyle) switch
        {
            "磨砂玻璃画框" => margin + 6,
            "锐利纸片硬影" or "电光聚焦微晕" => margin + 1,
            _ => margin
        };
    }

    internal static DrawingRect CaptureBounds(DrawingRect capture, double frameInset, double dpi, bool singleMonitor)
    {
        int pad = (int)Math.Round(frameInset * dpi);
        int minimum = singleMonitor ? (int)Math.Ceiling(32 * dpi) : 1;
        return new DrawingRect(capture.Left - pad, capture.Top - pad,
            Math.Max(minimum, capture.Width + 2 * pad), Math.Max(minimum, capture.Height + 2 * pad));
    }

    private void UpdateShadow()
    {
        if (!preferences.Shadow)
        {
            imageFrame.Margin = new Thickness(0);
            imageFrame.Padding = new Thickness(0);
            imageFrame.BorderThickness = new Thickness(0);
            imageFrame.Background = Brushes.Transparent;
            imageFrame.CornerRadius = new CornerRadius(0);
            imageFrame.Effect = null;
            return;
        }

        double intensity = Math.Clamp(preferences.ShadowIntensity, 0.5, 1.6);
        double spread = Math.Clamp(preferences.ShadowSpread, 0.6, 1.5);
        string style = PinShadowCatalog.Resolve(preferences.ShadowStyle);

        imageFrame.Margin = new Thickness(Math.Round(12 * spread));
        imageFrame.Padding = new Thickness(0);
        imageFrame.BorderThickness = new Thickness(0);
        imageFrame.Background = Brushes.Transparent;
        imageFrame.CornerRadius = new CornerRadius(0);

        switch (style)
        {
            case "物理悬浮深影":
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = Colors.Black,
                    BlurRadius = 24 * spread,
                    ShadowDepth = 8 * spread,
                    Direction = 270,
                    Opacity = Math.Clamp(0.42 * intensity, 0.12, 0.85)
                };
                break;
            case "自适应取色溢光":
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = ambientColor,
                    BlurRadius = 26 * spread,
                    ShadowDepth = 2,
                    Direction = 270,
                    Opacity = Math.Clamp(0.55 * intensity, 0.15, 0.90)
                };
                break;
            case "磨砂玻璃画框":
                imageFrame.Padding = new Thickness(5);
                imageFrame.CornerRadius = new CornerRadius(6);
                imageFrame.Background = SnapTheme.Brush(SnapTheme.IsDark ? 0x1e293bu : 0xf8fafcu, 215);
                imageFrame.BorderBrush = SnapTheme.Brush(0xffffffu, 128);
                imageFrame.BorderThickness = new Thickness(1);
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = Colors.Black,
                    BlurRadius = 18 * spread,
                    ShadowDepth = 4,
                    Direction = 270,
                    Opacity = Math.Clamp(0.28 * intensity, 0.10, 0.72)
                };
                break;
            case "锐利纸片硬影":
                imageFrame.BorderBrush = SnapTheme.Brush(0x18181bu, 190);
                imageFrame.BorderThickness = new Thickness(1);
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = Color.FromRgb(0x18, 0x18, 0x1b),
                    BlurRadius = 2,
                    ShadowDepth = 6 * spread,
                    Direction = 315,
                    Opacity = Math.Clamp(0.50 * intensity, 0.15, 0.90)
                };
                break;
            case "电光聚焦微晕":
                imageFrame.BorderBrush = SnapTheme.Brush(0x38bdf8u, 200);
                imageFrame.BorderThickness = new Thickness(1);
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = Color.FromRgb(0x38, 0xbd, 0xf8),
                    BlurRadius = 22 * spread,
                    ShadowDepth = 0,
                    Direction = 270,
                    Opacity = Math.Clamp(0.58 * intensity, 0.18, 0.92)
                };
                break;
            default: // 极光环境柔晕
                imageFrame.Effect = new DropShadowEffect
                {
                    Color = Color.FromRgb(0x63, 0x66, 0xf1),
                    BlurRadius = 22 * spread,
                    ShadowDepth = 3,
                    Direction = 270,
                    Opacity = Math.Clamp(0.36 * intensity, 0.12, 0.80)
                };
                break;
        }
    }

    private void Rotate(int direction)
    {
        StopZoomAnimation(restoreQuality: true);
        Info = Info with { QuarterTurns = (Info.QuarterTurns + direction + 4) % 4,
            Width = Height, Height = Width, FlipHorizontal = Info.FlipVertical, FlipVertical = Info.FlipHorizontal };
        (Width, Height) = (Info.Width, Info.Height);
        ApplyImageTransform();
        Changed?.Invoke();
    }

    private void Flip(bool horizontal)
    {
        StopZoomAnimation(restoreQuality: true);
        Info = horizontal ? Info with { FlipHorizontal = !Info.FlipHorizontal }
            : Info with { FlipVertical = !Info.FlipVertical };
        ApplyImageTransform();
        Changed?.Invoke();
    }

    private void SchedulePersist()
    {
        persistTimer.Stop();
        persistTimer.Start();
    }

    private void ZoomByWheel(int wheelDelta)
    {
        if (wheelDelta == 0) return;
        var hwnd = new WindowInteropHelper(this).Handle;
        var dpi = VisualTreeHelper.GetDpi(this);
        double dpiX = Math.Max(1.0, dpi.DpiScaleX);
        double dpiY = Math.Max(1.0, dpi.DpiScaleY);

        if (hwnd == IntPtr.Zero || !GetWindowRect(hwnd, out var rect))
        {
            double fallback = ZoomScaleFactor(wheelDelta, Width, Height, 32, 32, 2800, 1800);
            Width *= fallback;
            Height *= fallback;
            Info = Info with { Width = Width, Height = Height };
            SchedulePersist();
            return;
        }

        double currentW = Math.Max(1.0, rect.Right - rect.Left);
        double currentH = Math.Max(1.0, rect.Bottom - rect.Top);
        if (!zoomAnimating)
        {
            curPhysW = targetPhysW = currentW;
            curPhysH = targetPhysH = currentH;
        }

        var cursor = Desktop.Cursor;
        anchorScreenX = cursor.X;
        anchorScreenY = cursor.Y;
        anchorRatioX = Math.Clamp((cursor.X - rect.Left) / currentW, 0, 1);
        anchorRatioY = Math.Clamp((cursor.Y - rect.Top) / currentH, 0, 1);

        double applied = ZoomScaleFactor(wheelDelta, targetPhysW, targetPhysH, 32 * dpiX, 32 * dpiY, 2800 * dpiX, 1800 * dpiY);
        targetPhysW *= applied;
        targetPhysH *= applied;

        RenderOptions.SetBitmapScalingMode(imageView, BitmapScalingMode.Linear);
        zoomSettleTimer.Stop();
        if (!zoomAnimating)
        {
            zoomAnimating = true;
            lastZoomTick = Stopwatch.GetTimestamp();
            CompositionTarget.Rendering += OnZoomRendering;
        }
        SchedulePersist();
    }

    private void OnZoomRendering(object? sender, EventArgs e)
    {
        if (!zoomAnimating) return;
        long now = Stopwatch.GetTimestamp();
        double dt = Math.Clamp((now - lastZoomTick) / (double)Stopwatch.Frequency, 0.001, 0.05);
        lastZoomTick = now;

        double alpha = 1.0 - Math.Exp(-dt * 24.0);
        curPhysW += (targetPhysW - curPhysW) * alpha;
        curPhysH += (targetPhysH - curPhysH) * alpha;

        bool settled = Math.Abs(targetPhysW - curPhysW) < 0.75 && Math.Abs(targetPhysH - curPhysH) < 0.75;
        if (settled)
        {
            curPhysW = targetPhysW;
            curPhysH = targetPhysH;
        }

        ApplyAtomicZoomBounds(curPhysW, curPhysH);

        if (settled)
        {
            StopZoomAnimation(restoreQuality: false);
            zoomSettleTimer.Stop();
            zoomSettleTimer.Start();
            SchedulePersist();
        }
    }

    private void ApplyAtomicZoomBounds(double physW, double physH)
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd == IntPtr.Zero) return;
        var (x, y, w, h) = ComputeAnchoredBounds(physW, physH, anchorScreenX, anchorScreenY, anchorRatioX, anchorRatioY);
        // Single atomic Win32 move+resize prevents the 2-step aspect-ratio flicker caused by setting Width then Height.
        SetWindowPos(hwnd, IntPtr.Zero, x, y, w, h, 0x0014u);
        var dpi = VisualTreeHelper.GetDpi(this);
        Info = Info with
        {
            X = x,
            Y = y,
            Width = w / Math.Max(1.0, dpi.DpiScaleX),
            Height = h / Math.Max(1.0, dpi.DpiScaleY)
        };
    }

    private void StopZoomAnimation(bool restoreQuality)
    {
        if (zoomAnimating)
        {
            zoomAnimating = false;
            CompositionTarget.Rendering -= OnZoomRendering;
        }
        if (restoreQuality)
        {
            zoomSettleTimer.Stop();
            RenderOptions.SetBitmapScalingMode(imageView, BitmapScalingMode.HighQuality);
        }
    }

    internal static double ZoomScaleFactor(int wheelDelta, double width, double height,
        double minWidth, double minHeight, double maxWidth, double maxHeight)
    {
        double raw = Math.Pow(1.12, wheelDelta / 120.0);
        double lo = Math.Min(1.0, Math.Max(minWidth / Math.Max(1.0, width), minHeight / Math.Max(1.0, height)));
        double hi = Math.Max(1.0, Math.Min(maxWidth / Math.Max(1.0, width), maxHeight / Math.Max(1.0, height)));
        return Math.Clamp(raw, lo, hi);
    }

    internal static (int X, int Y, int Width, int Height) ComputeAnchoredBounds(
        double width, double height, double anchorScreenX, double anchorScreenY, double ratioX, double ratioY)
    {
        int w = Math.Max(32, (int)Math.Round(width));
        int h = Math.Max(32, (int)Math.Round(height));
        int x = (int)Math.Round(anchorScreenX - w * ratioX);
        int y = (int)Math.Round(anchorScreenY - h * ratioY);
        return (x, y, w, h);
    }

    private void ApplyImageTransform()
    {
        if (Info.QuarterTurns == 0 && !Info.FlipHorizontal && !Info.FlipVertical)
            Image = original;
        else
        {
            Transform transform = new RotateTransform(90 * Info.QuarterTurns);
            var transformed = new TransformedBitmap(original, transform);
            if (Info.FlipHorizontal || Info.FlipVertical)
                transformed = new TransformedBitmap(transformed,
                    new ScaleTransform(Info.FlipHorizontal ? -1 : 1, Info.FlipVertical ? -1 : 1));
            transformed.Freeze();
            Image = transformed;
        }
        imageView.Source = Image;
        ResetPinOcr();
    }

    private void ResetPinOcr()
    {
        ocrCts?.Cancel();
        ocrCts?.Dispose();
        ocrCts = null;
        ocrStarted = false;
        textOverlay.ClearAll();
    }

    private void EnsurePinOcr()
    {
        if (ocrStarted || !string.IsNullOrEmpty(Info.SourceText)) return;
        ocrStarted = true;
        var cts = new CancellationTokenSource();
        ocrCts = cts;
        var targetImage = Image;
        _ = RunPinOcrAsync(targetImage, cts.Token);
    }

    private async Task RunPinOcrAsync(BitmapSource snapshot, CancellationToken token)
    {
        try
        {
            var lines = await RecognitionService.ReadTextAsync(snapshot, RecognitionService.Settings.OcrLanguages, token);
            if (token.IsCancellationRequested || !ReferenceEquals(Image, snapshot)) return;
            textOverlay.SetLines(lines, snapshot.PixelWidth, snapshot.PixelHeight);
        }
        catch (OperationCanceledException) { }
        catch (Exception) { }
    }

    private void Add(string label, Action action)
    {
        var item = new MenuItem { Header = label };
        item.Click += (_, _) => action();
        ContextMenu.Items.Add(item);
    }

    [StructLayout(LayoutKind.Sequential)] private struct NativeRect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr window, out NativeRect rect);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr window, IntPtr relative, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")] private static extern int SetWindowLongW(IntPtr window, int index, int value);
}

/// <summary>贴图原位 OCR 划词选字层：免按修饰键直接悬停变 I-Beam、整行宽容命中、字符级拖选、双击选行与悬浮复制，空白处或按住 Alt 拖动贴图。</summary>
internal sealed class PinTextSelectionOverlay : FrameworkElement
{
    private readonly record struct CharBox(int LineIndex, string Text, Rect PixelBounds);
    private readonly record struct LineBox(int LineIndex, Rect PixelBounds, int CharStart, int CharEnd);

    private readonly Action<string> onCopySelection;
    private readonly Typeface pillTypeface = new(new FontFamily("Segoe UI, Microsoft YaHei UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal);
    private static readonly SolidColorBrush HoverFill = CreateFrozenBrush(Color.FromArgb(24, 10, 132, 255));
    private static readonly SolidColorBrush SelectFill = CreateFrozenBrush(Color.FromArgb(72, 10, 132, 255));
    private static readonly SolidColorBrush PillShadow = CreateFrozenBrush(Color.FromArgb(48, 0, 0, 0));
    private static readonly SolidColorBrush PillFill = CreateFrozenBrush(Color.FromArgb(236, 24, 28, 36));
    private static readonly SolidColorBrush PillHotFill = CreateFrozenBrush(Color.FromArgb(246, 38, 44, 56));
    private static readonly Pen PillBorder = CreateFrozenPen(Color.FromArgb(46, 255, 255, 255), 0.85);
    private List<CharBox> chars = [];
    private List<LineBox> lineBoxes = [];
    private int imagePixelWidth;
    private int imagePixelHeight;
    private int hoveredLineIndex = -1;
    private int anchorIndex = -1;
    private int currentIndex = -1;
    private int pendingAnchorIndex = -1;
    private Point dragOrigin;
    private bool isSelecting;
    private bool draggedPastThreshold;
    private bool hoveredCopyPill;
    private Rect copyPillRect = Rect.Empty;

    public PinTextSelectionOverlay(Action<string> onCopySelection)
    {
        this.onCopySelection = onCopySelection;
        IsHitTestVisible = true;
    }

    public bool HasSelection => anchorIndex >= 0 && currentIndex >= 0 && chars.Count > 0;

    public string? SelectedText
    {
        get
        {
            if (!HasSelection) return null;
            int lo = Math.Clamp(Math.Min(anchorIndex, currentIndex), 0, chars.Count - 1);
            int hi = Math.Clamp(Math.Max(anchorIndex, currentIndex), 0, chars.Count - 1);
            var sb = new StringBuilder();
            for (int i = lo; i <= hi; i++)
            {
                if (i > lo && chars[i].LineIndex != chars[i - 1].LineIndex)
                    sb.AppendLine();
                sb.Append(chars[i].Text);
            }
            string result = sb.ToString().Trim();
            return result.Length > 0 ? result : null;
        }
    }

    public void SetLines(IReadOnlyList<RecognizedLine> lines, int pixelW, int pixelH)
    {
        imagePixelWidth = Math.Max(1, pixelW);
        imagePixelHeight = Math.Max(1, pixelH);
        var charList = new List<CharBox>();
        var lineList = new List<LineBox>();
        int lineIdx = 0;
        foreach (var line in lines)
        {
            int charStart = charList.Count;
            Rect union = Rect.Empty;

            void AppendToken(string text, Rect bounds)
            {
                if (string.IsNullOrEmpty(text) || bounds.IsEmpty || bounds.Width <= 0 || bounds.Height <= 0) return;
                union = union.IsEmpty ? bounds : Rect.Union(union, bounds);
                int len = text.Length;
                if (len == 1)
                {
                    charList.Add(new CharBox(lineIdx, text, bounds));
                    return;
                }
                double step = bounds.Width / len;
                for (int k = 0; k < len; k++)
                {
                    var slice = new Rect(bounds.X + step * k, bounds.Y, Math.Max(1, step), bounds.Height);
                    charList.Add(new CharBox(lineIdx, text[k].ToString(), slice));
                }
            }

            if (line.Words.Count > 0)
            {
                string? prevWord = null;
                Rect prevRect = Rect.Empty;
                foreach (var w in line.Words)
                {
                    if (string.IsNullOrWhiteSpace(w.Text) || w.Bounds.IsEmpty) continue;
                    var rect = new Rect(w.Bounds.X, w.Bounds.Y, w.Bounds.Width, w.Bounds.Height);
                    if (prevWord is not null && NeedsSpace(prevWord, w.Text))
                    {
                        double gapLeft = Math.Min(prevRect.Right, rect.Left);
                        double gapWidth = Math.Max(1, Math.Abs(rect.Left - prevRect.Right));
                        var gapRect = new Rect(gapLeft, Math.Min(prevRect.Top, rect.Top), gapWidth, Math.Max(prevRect.Height, rect.Height));
                        charList.Add(new CharBox(lineIdx, " ", gapRect));
                    }
                    AppendToken(w.Text, rect);
                    prevWord = w.Text;
                    prevRect = rect;
                }
            }
            else if (!string.IsNullOrWhiteSpace(line.Text) && !line.Bounds.IsEmpty)
            {
                AppendToken(line.Text, new Rect(line.Bounds.X, line.Bounds.Y, line.Bounds.Width, line.Bounds.Height));
            }

            if (charList.Count > charStart && !union.IsEmpty)
            {
                lineList.Add(new LineBox(lineIdx, union, charStart, charList.Count - 1));
                lineIdx++;
            }
        }
        chars = charList;
        lineBoxes = lineList;
        hoveredLineIndex = -1;
        ClearSelection();
    }

    public void ClearAll()
    {
        chars = [];
        lineBoxes = [];
        hoveredLineIndex = -1;
        ClearSelection();
    }

    public void ClearHover()
    {
        if (hoveredLineIndex == -1 && !hoveredCopyPill) return;
        hoveredLineIndex = -1;
        hoveredCopyPill = false;
        if (!isSelecting) Cursor = Cursors.Arrow;
        InvalidateVisual();
    }

    public void ClearSelection()
    {
        anchorIndex = -1;
        currentIndex = -1;
        pendingAnchorIndex = -1;
        isSelecting = false;
        draggedPastThreshold = false;
        copyPillRect = Rect.Empty;
        hoveredCopyPill = false;
        InvalidateVisual();
    }

    public void UpdateHover(Point pos)
    {
        if (isSelecting) return;
        bool alt = Keyboard.Modifiers.HasFlag(ModifierKeys.Alt);
        bool pillHot = !alt && !copyPillRect.IsEmpty && copyPillRect.Contains(pos);
        int lineHit = (alt || pillHot) ? -1 : HitLineIndex(pos);
        Cursor = alt ? Cursors.SizeAll : (pillHot ? Cursors.Hand : (lineHit >= 0 ? Cursors.IBeam : Cursors.Arrow));
        if (lineHit != hoveredLineIndex || pillHot != hoveredCopyPill)
        {
            hoveredLineIndex = lineHit;
            hoveredCopyPill = pillHot;
            InvalidateVisual();
        }
    }

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters)
    {
        if (lineBoxes.Count == 0 || Keyboard.Modifiers.HasFlag(ModifierKeys.Alt)) return null;
        Point p = hitTestParameters.HitPoint;
        if (isSelecting || (!copyPillRect.IsEmpty && copyPillRect.Contains(p)) || HitLineIndex(p) >= 0)
            return new PointHitTestResult(this, p);
        return null;
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonDown(e);
        Point p = e.GetPosition(this);
        if (!copyPillRect.IsEmpty && copyPillRect.Contains(p))
        {
            e.Handled = true;
            if (SelectedText is { Length: > 0 } text) onCopySelection(text);
            ClearSelection();
            return;
        }
        int hit = HitCharIndex(p);
        if (hit < 0) return;
        e.Handled = true;
        if (Window.GetWindow(this) is { } owner)
        {
            owner.Activate();
            Keyboard.Focus(owner);
        }
        if (e.ClickCount >= 2)
        {
            int lineIdx = chars[hit].LineIndex;
            var line = lineBoxes[lineIdx];
            anchorIndex = line.CharStart;
            currentIndex = line.CharEnd;
            pendingAnchorIndex = -1;
            isSelecting = false;
            draggedPastThreshold = true;
            InvalidateVisual();
            return;
        }
        pendingAnchorIndex = hit;
        dragOrigin = p;
        anchorIndex = -1;
        currentIndex = -1;
        isSelecting = true;
        draggedPastThreshold = false;
        copyPillRect = Rect.Empty;
        CaptureMouse();
        InvalidateVisual();
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (!isSelecting || chars.Count == 0 || pendingAnchorIndex < 0) return;
        Point p = e.GetPosition(this);
        if (!draggedPastThreshold)
        {
            double dx = p.X - dragOrigin.X, dy = p.Y - dragOrigin.Y;
            if (dx * dx + dy * dy < 9) return;
            draggedPastThreshold = true;
            anchorIndex = pendingAnchorIndex;
        }
        int nearest = NearestCharIndex(p);
        if (nearest >= 0 && nearest != currentIndex)
        {
            currentIndex = nearest;
            InvalidateVisual();
        }
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonUp(e);
        if (!isSelecting) return;
        e.Handled = true;
        isSelecting = false;
        pendingAnchorIndex = -1;
        if (IsMouseCaptured) ReleaseMouseCapture();
        if (!draggedPastThreshold)
        {
            ClearSelection();
            return;
        }
        InvalidateVisual();
    }

    private Rect ImageContentRect()
    {
        if (ActualWidth <= 0 || ActualHeight <= 0 || imagePixelWidth <= 0 || imagePixelHeight <= 0)
            return Rect.Empty;
        double scale = Math.Min(ActualWidth / imagePixelWidth, ActualHeight / imagePixelHeight);
        double w = imagePixelWidth * scale;
        double h = imagePixelHeight * scale;
        return new Rect((ActualWidth - w) / 2, (ActualHeight - h) / 2, w, h);
    }

    private Rect ToViewRect(Rect pixelRect, Rect content)
    {
        double sx = content.Width / imagePixelWidth;
        double sy = content.Height / imagePixelHeight;
        return new Rect(content.X + pixelRect.X * sx, content.Y + pixelRect.Y * sy,
            pixelRect.Width * sx, pixelRect.Height * sy);
    }

    private int HitLineIndex(Point p)
    {
        var content = ImageContentRect();
        if (content.IsEmpty) return -1;
        int bestLine = -1;
        double bestDy = double.MaxValue;
        for (int i = 0; i < lineBoxes.Count; i++)
        {
            var r = ToViewRect(lineBoxes[i].PixelBounds, content);
            var inflated = r;
            inflated.Inflate(8, 4);
            if (!inflated.Contains(p)) continue;
            double dy = Math.Abs(p.Y - (r.Top + r.Height / 2));
            if (dy < bestDy) { bestDy = dy; bestLine = i; }
        }
        return bestLine;
    }

    private int HitCharIndex(Point p)
    {
        int lineIdx = HitLineIndex(p);
        if (lineIdx < 0) return -1;
        var content = ImageContentRect();
        var line = lineBoxes[lineIdx];
        int best = line.CharStart;
        double bestScore = double.MaxValue;
        for (int i = line.CharStart; i <= line.CharEnd; i++)
        {
            var r = ToViewRect(chars[i].PixelBounds, content);
            double dx = p.X < r.Left ? r.Left - p.X : (p.X > r.Right ? p.X - r.Right : 0);
            double score = dx == 0 ? Math.Abs(p.X - (r.Left + r.Width / 2)) * 0.1 : dx + 1;
            if (score < bestScore) { bestScore = score; best = i; }
        }
        return best;
    }

    private int NearestCharIndex(Point p)
    {
        var content = ImageContentRect();
        if (content.IsEmpty || lineBoxes.Count == 0) return -1;
        int bestLine = 0;
        double bestLineScore = double.MaxValue;
        for (int i = 0; i < lineBoxes.Count; i++)
        {
            var r = ToViewRect(lineBoxes[i].PixelBounds, content);
            double dx = p.X < r.Left ? r.Left - p.X : (p.X > r.Right ? p.X - r.Right : 0);
            double dy = p.Y < r.Top ? r.Top - p.Y : (p.Y > r.Bottom ? p.Y - r.Bottom : 0);
            double score = dy * dy * 16 + dx * dx * 0.25;
            if (score < bestLineScore) { bestLineScore = score; bestLine = i; }
        }
        var line = lineBoxes[bestLine];
        int best = line.CharStart;
        double bestDx = double.MaxValue;
        for (int i = line.CharStart; i <= line.CharEnd; i++)
        {
            var r = ToViewRect(chars[i].PixelBounds, content);
            double dx = Math.Abs(p.X - (r.Left + r.Width / 2));
            if (dx < bestDx) { bestDx = dx; best = i; }
        }
        return best;
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        var content = ImageContentRect();
        if (content.IsEmpty || chars.Count == 0) { copyPillRect = Rect.Empty; return; }

        if (hoveredLineIndex >= 0 && hoveredLineIndex < lineBoxes.Count && !HasSelection)
        {
            var r = ToViewRect(lineBoxes[hoveredLineIndex].PixelBounds, content);
            r.Inflate(3, 1.5);
            dc.DrawRoundedRectangle(HoverFill, null, r, 3.5, 3.5);
        }

        if (HasSelection)
        {
            int lo = Math.Clamp(Math.Min(anchorIndex, currentIndex), 0, chars.Count - 1);
            int hi = Math.Clamp(Math.Max(anchorIndex, currentIndex), 0, chars.Count - 1);
            // 按视觉行合并所有选中字符（即使 OCR 把同一行拆成多个逻辑行也不产生重叠气泡）。
            var mergedBands = new List<Rect>();
            Rect union = Rect.Empty;
            for (int i = lo; i <= hi; i++)
            {
                var r = ToViewRect(chars[i].PixelBounds, content);
                union = union.IsEmpty ? r : Rect.Union(union, r);
                int match = -1;
                for (int b = 0; b < mergedBands.Count; b++)
                {
                    var existing = mergedBands[b];
                    double overlapY = Math.Min(existing.Bottom, r.Bottom) - Math.Max(existing.Top, r.Top);
                    double minH = Math.Max(1, Math.Min(existing.Height, r.Height));
                    if (overlapY >= minH * 0.5) { match = b; break; }
                }
                if (match >= 0) mergedBands[match] = Rect.Union(mergedBands[match], r);
                else mergedBands.Add(r);
            }
            foreach (var rawBand in mergedBands)
            {
                var band = rawBand;
                band.Inflate(1.5, 0.5);
                dc.DrawRoundedRectangle(SelectFill, null, band, 3, 3);
            }

            if (!isSelecting && !union.IsEmpty)
            {
                double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
                var ft = new FormattedText("复制", CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
                    pillTypeface, 11, Brushes.White, dpi);
                double pw = ft.Width + 18;
                double ph = 22;
                double px = Math.Clamp(union.X + (union.Width - pw) / 2, 6, Math.Max(6, ActualWidth - pw - 6));
                double py = union.Bottom + 8 + ph <= ActualHeight - 4 ? union.Bottom + 8 : Math.Max(4, union.Top - ph - 8);
                copyPillRect = new Rect(px, py, pw, ph);
                dc.DrawRoundedRectangle(PillShadow, null, new Rect(px, py + 1.5, pw, ph), ph / 2, ph / 2);
                dc.DrawRoundedRectangle(hoveredCopyPill ? PillHotFill : PillFill, PillBorder, copyPillRect, ph / 2, ph / 2);
                dc.DrawText(ft, new Point(px + (pw - ft.Width) / 2, py + (ph - ft.Height) / 2));
            }
            else
            {
                copyPillRect = Rect.Empty;
            }
        }
        else
        {
            copyPillRect = Rect.Empty;
        }
    }

    private static SolidColorBrush CreateFrozenBrush(Color color)
    {
        var brush = new SolidColorBrush(color);
        brush.Freeze();
        return brush;
    }

    private static Pen CreateFrozenPen(Color color, double thickness)
    {
        var pen = new Pen(CreateFrozenBrush(color), thickness);
        pen.Freeze();
        return pen;
    }

    private static bool NeedsSpace(string left, string right)
    {
        if (left.Length == 0 || right.Length == 0) return false;
        char a = left[^1], b = right[0];
        return char.IsAscii(a) && char.IsAscii(b) && !char.IsWhiteSpace(a) && !char.IsWhiteSpace(b);
    }
}
