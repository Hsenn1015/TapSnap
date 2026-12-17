using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace TapSnap.Windows;

internal sealed record ClipboardEntry(Guid Id, string? Text, string? ImagePath, DateTime Date, bool Pinned = false);

internal sealed class ClipboardHistory : IDisposable
{
    public const int DefaultMaxItems = 50;
    public const int MinMaxItems = 20;
    public const int MaxMaxItems = 1000;
    private readonly HwndSource source = new(new HwndSourceParameters("TapSnapClipboard") { ParentWindow = new IntPtr(-3) });
    private readonly string folder = Path.Combine(Settings.DirectoryPath, "Clipboard");
    private readonly Dictionary<Guid, BitmapSource> thumbnailCache = new();
    private List<ClipboardEntry> entries;
    private uint lastSequence;
    private (uint Sequence, BitmapSource Image, byte[] Bytes)? preparedPng;
    private int maxItems;

    public ClipboardHistory(int maxItems = DefaultMaxItems)
    {
        this.maxItems = Math.Clamp(maxItems, MinMaxItems, MaxMaxItems);
        entries = Load();
        source.AddHook(Receive);
        AddClipboardFormatListener(source.Handle);
        lastSequence = GetClipboardSequenceNumber();
    }

    public event Action? Changed;
    public int MaxItems => maxItems;
    public IReadOnlyList<ClipboardEntry> Entries => entries;

    public void SetMaxItems(int value)
    {
        int clamped = Math.Clamp(value, MinMaxItems, MaxMaxItems);
        if (clamped == maxItems) return;
        maxItems = clamped;
        int before = entries.Count;
        EnforceLimits();
        if (entries.Count != before) Persist();
        Changed?.Invoke();
    }

    public IReadOnlyList<ClipboardEntry> RecentImages() =>
        entries.Where(e => e.ImagePath != null)
            .OrderByDescending(e => e.Pinned)
            .ToList();

    public void Activate(ClipboardEntry entry)
    {
        if (entry.ImagePath is { } image) Images.Copy(Images.Read(Path.Combine(folder, image)));
        else if (entry.Text is { } text) Clipboard.SetText(text);
        lastSequence = GetClipboardSequenceNumber();
    }

    public BitmapSource Image(ClipboardEntry entry) => Images.Read(Path.Combine(folder, entry.ImagePath!));

    public void ExportDragImage(ClipboardEntry entry, string destination) =>
        File.Copy(Path.Combine(folder, entry.ImagePath!), destination);

    public BitmapSource Thumbnail(ClipboardEntry entry, int decodeWidth = 220)
    {
        if (thumbnailCache.TryGetValue(entry.Id, out var cached)) return cached;
        string fullPath = Path.Combine(folder, entry.ImagePath!);
        var bitmap = new BitmapImage();
        bitmap.BeginInit();
        bitmap.CacheOption = BitmapCacheOption.OnLoad;
        bitmap.DecodePixelWidth = decodeWidth;
        bitmap.UriSource = new Uri(fullPath, UriKind.Absolute);
        bitmap.EndInit();
        bitmap.Freeze();
        thumbnailCache[entry.Id] = bitmap;
        return bitmap;
    }

    public void TogglePin(Guid id)
    {
        int index = entries.FindIndex(e => e.Id == id);
        if (index < 0) return;
        entries[index] = entries[index] with { Pinned = !entries[index].Pinned };
        Persist();
        Changed?.Invoke();
    }

    public void Remove(Guid id)
    {
        int index = entries.FindIndex(e => e.Id == id);
        if (index < 0) return;
        var removed = entries[index];
        entries.RemoveAt(index);
        thumbnailCache.Remove(id);
        DeleteImage(removed);
        Persist();
        Changed?.Invoke();
    }

    /// 清空历史记录。默认保留所有已钉住的条目，返回实际删除的条数。
    public int Clear(bool keepPinned = true)
    {
        var removedEntries = keepPinned ? entries.Where(e => !e.Pinned).ToList() : entries.ToList();
        if (removedEntries.Count == 0 && keepPinned) return 0;
        foreach (var entry in removedEntries)
        {
            thumbnailCache.Remove(entry.Id);
            DeleteImage(entry);
        }
        if (keepPinned)
            entries.RemoveAll(e => !e.Pinned);
        else
        {
            entries.Clear();
            thumbnailCache.Clear();
        }
        Persist();
        Changed?.Invoke();
        return removedEntries.Count;
    }

    /// 仅清空未钉住的图片记录，保留所有已钉住图片及文字记录（供侧边画廊「清空其他」使用）。
    public int ClearUnpinnedImages()
    {
        var removedEntries = entries.Where(e => e.ImagePath != null && !e.Pinned).ToList();
        if (removedEntries.Count == 0) return 0;
        foreach (var entry in removedEntries)
        {
            thumbnailCache.Remove(entry.Id);
            DeleteImage(entry);
        }
        entries.RemoveAll(e => e.ImagePath != null && !e.Pinned);
        Persist();
        Changed?.Invoke();
        return removedEntries.Count;
    }

    private List<ClipboardEntry> Load()
    {
        try
        {
            var list = JsonSerializer.Deserialize<List<ClipboardEntry>>(File.ReadAllText(Path.Combine(folder, "index.json"))) ?? [];
            return list.Where(e => e.ImagePath is null || e.ImagePath == Path.GetFileName(e.ImagePath) &&
                File.Exists(Path.Combine(folder, e.ImagePath))).Take(maxItems).ToList();
        }
        catch (IOException) { return []; }
        catch (JsonException) { return []; }
    }

    private void Persist()
    {
        Directory.CreateDirectory(folder);
        string index = Path.Combine(folder, "index.json");
        File.WriteAllText(index + ".tmp", JsonSerializer.Serialize(entries));
        File.Move(index + ".tmp", index, true);
    }

    private IntPtr Receive(IntPtr hwnd, int message, IntPtr w, IntPtr l, ref bool handled)
    {
        if (message == 0x031D) _ = source.Dispatcher.BeginInvoke(ReadClipboard);
        return IntPtr.Zero;
    }

    // Reuse our own encoded screenshot for the matching clipboard notification only.
    internal void RememberPng(BitmapSource image, byte[] png) => preparedPng = (GetClipboardSequenceNumber(), image, png);

    private void ReadClipboard()
    {
        uint sequence = GetClipboardSequenceNumber();
        var prepared = preparedPng?.Sequence == sequence ? preparedPng : null;
        preparedPng = null;
        if (lastSequence == sequence) return;
        try
        {
            // 遵从 Windows 密码管理器与系统隐私剪贴板标记（1Password / Bitwarden / KeePass / Windows Hello）。
            if (Clipboard.ContainsData("ExcludeClipboardContentFromMonitorProcessing"))
            {
                lastSequence = sequence;
                return;
            }
            if (Clipboard.ContainsData("CanIncludeInClipboardHistory") &&
                Clipboard.GetData("CanIncludeInClipboardHistory") is MemoryStream ms &&
                ms.Length >= 4)
            {
                byte[] flagBytes = ms.ToArray();
                if (BitConverter.ToInt32(flagBytes, 0) == 0)
                {
                    lastSequence = sequence;
                    return;
                }
            }

            var id = Guid.NewGuid();
            ClipboardEntry? entry = null;
            if ((prepared?.Image ?? Images.ClipboardImage()) is { } image && (long)image.PixelWidth * image.PixelHeight <= 32_000_000)
            {
                Directory.CreateDirectory(folder);
                string name = id + ".png";
                string path = Path.Combine(folder, name);
                if (prepared is { } cached) File.WriteAllBytes(path, cached.Bytes);
                else Images.Save(image, path);
                entry = new ClipboardEntry(id, null, name, DateTime.Now);
            }
            else if (Clipboard.ContainsText() && Clipboard.GetText() is { Length: > 0 and <= 524288 } text &&
                     entries.FirstOrDefault()?.Text != text)
            {
                bool wasPinned = false;
                int existingIdx = entries.FindIndex(e => e.Text == text);
                if (existingIdx >= 0)
                {
                    wasPinned = entries[existingIdx].Pinned;
                    entries.RemoveAt(existingIdx);
                }
                entry = new ClipboardEntry(id, text, null, DateTime.Now, wasPinned);
            }
            lastSequence = sequence;
            if (entry == null) return;
            entries.Insert(0, entry);
            EnforceLimits();
            Persist();
            Changed?.Invoke();
        }
        catch (ExternalException) { }
        catch (IOException) { }
    }

    private long EntryBytes(ClipboardEntry row)
    {
        if (row.ImagePath is { } name)
        {
            var info = new FileInfo(Path.Combine(folder, name));
            return info.Exists ? info.Length : 0;
        }
        return (row.Text?.Length ?? 0) * 2L;
    }

    private void EnforceLimits()
    {
        int maxCount = maxItems;
        long maxBytes = Math.Min(512L * 1024 * 1024, Math.Max(128L * 1024 * 1024, (long)maxItems * 2L * 1024 * 1024));
        while (entries.Count > maxCount)
        {
            int victim = entries.FindLastIndex(e => !e.Pinned);
            if (victim < 0) victim = entries.Count - 1;
            var row = entries[victim];
            entries.RemoveAt(victim);
            thumbnailCache.Remove(row.Id);
            DeleteImage(row);
        }
        long bytes = entries.Sum(EntryBytes);
        while (bytes > maxBytes && entries.Count > 0)
        {
            int victim = entries.FindLastIndex(e => !e.Pinned);
            if (victim < 0) victim = entries.Count - 1;
            var row = entries[victim];
            bytes -= EntryBytes(row);
            entries.RemoveAt(victim);
            thumbnailCache.Remove(row.Id);
            DeleteImage(row);
        }
    }

    private void DeleteImage(ClipboardEntry entry)
    {
        if (entry.ImagePath is { } name)
        {
            try { File.Delete(Path.Combine(folder, name)); }
            catch (IOException) { }
        }
    }

    public void Dispose()
    {
        RemoveClipboardFormatListener(source.Handle);
        source.Dispose();
    }

    [DllImport("user32.dll")] private static extern bool AddClipboardFormatListener(IntPtr window);
    [DllImport("user32.dll")] private static extern bool RemoveClipboardFormatListener(IntPtr window);
    [DllImport("user32.dll")] internal static extern uint GetClipboardSequenceNumber();
}

internal sealed class ClipboardHistoryWindow : Window
{
    private const double SplitThreshold = 520;
    private const double ShadowMargin = 12;

    private readonly ClipboardHistory history;
    private readonly SnapPalette palette;
    private readonly Action<BitmapSource> editImage;
    private readonly Action<BitmapSource>? pinImage;
    private readonly Action<string>? pinText;
    private readonly Action<BitmapSource>? recognizeImage;
    private readonly Action<string>? notify;

    private readonly StackPanel rows = new();
    private readonly Border detailHost = new();
    private readonly Border verticalDivider;
    private readonly ColumnDefinition listColumn = new();
    private readonly ColumnDefinition dividerColumn = new();
    private readonly ColumnDefinition detailColumn = new();
    private readonly TextBlock count = new() { FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock footerHint = new() { FontSize = 10.5, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBox searchBox = new();
    private readonly TextBlock searchPlaceholder = new();
    private readonly Button clearSearchButton;
    private readonly Button pinnedFilterButton;
    private readonly Button autoHideButton;
    private readonly Button clearButton;
    private readonly DispatcherTimer clearResetTimer = new() { Interval = TimeSpan.FromSeconds(3) };

    private string filter = "全部";
    private bool pinnedOnly;
    private bool autoHideOnDeactivate;
    private bool confirmClear;
    private Guid? previewEntryId;
    private double previewZoom = 1.0;
    private double previewPanX;
    private double previewPanY;
    private string searchQuery = "";
    private Guid? selectedId;
    private List<ClipboardEntry> currentVisible = [];

    private readonly SolidColorBrush accentBrush;
    private readonly SolidColorBrush accentSoftBrush;
    private readonly SolidColorBrush accentBorderBrush;
    private readonly SolidColorBrush starBrush = SnapTheme.Brush(0xf59e0b);
    private readonly DrawingBrush checkerboardBrush;

    public ClipboardHistoryWindow(
        ClipboardHistory history,
        Action<BitmapSource> editImage,
        bool dark = false,
        Action<BitmapSource>? pinImage = null,
        Action<string>? pinText = null,
        Action<BitmapSource>? recognizeImage = null,
        Action? openGallery = null,
        Action<string>? notify = null,
        double initialWidth = 690,
        double initialHeight = 480,
        Action<double, double>? onSizeSaved = null)
    {
        this.history = history;
        this.editImage = editImage;
        this.pinImage = pinImage;
        this.pinText = pinText;
        this.recognizeImage = recognizeImage;
        this.notify = notify;
        palette = SnapPalette.For(dark);

        accentBrush = new SolidColorBrush(dark ? Color.FromRgb(124, 142, 255) : Color.FromRgb(76, 94, 217));
        accentSoftBrush = new SolidColorBrush(dark ? Color.FromArgb(44, 124, 142, 255) : Color.FromArgb(26, 76, 94, 217));
        accentBorderBrush = new SolidColorBrush(dark ? Color.FromArgb(140, 124, 142, 255) : Color.FromArgb(110, 76, 94, 217));
        checkerboardBrush = CreateCheckerboardBrush(dark);

        Foreground = palette.Foreground;
        Title = "剪贴板历史";
        Width = Math.Clamp(initialWidth, 360, 1280) + ShadowMargin * 2;
        Height = Math.Clamp(initialHeight, 400, 1000) + ShadowMargin * 2;
        MinWidth = 360 + ShadowMargin * 2;
        MinHeight = 400 + ShadowMargin * 2;
        WindowStyle = WindowStyle.None;
        ShowInTaskbar = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        AllowsTransparency = true;
        Background = Brushes.Transparent;

        var layout = new DockPanel { LastChildFill = true };

        // 1. 顶部标题栏
        var headerShell = new Border
        {
            Height = 46,
            Background = palette.Panel,
            CornerRadius = new CornerRadius(14, 14, 0, 0),
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(0, 0, 0, 1)
        };
        var header = new DockPanel { LastChildFill = true };

        var closeBtn = HeaderIconButton("×", "关闭", Close);
        clearButton = HeaderIconButton("delete", "清空未钉住记录（已钉住的内容会保留）", OnClearClick);
        autoHideButton = HeaderIconButton("pin", "切换失焦自动收起", ToggleAutoHide);

        DockPanel.SetDock(closeBtn, Dock.Right);
        DockPanel.SetDock(clearButton, Dock.Right);
        DockPanel.SetDock(autoHideButton, Dock.Right);
        header.Children.Add(closeBtn);
        header.Children.Add(clearButton);
        header.Children.Add(autoHideButton);

        if (openGallery != null)
        {
            var galleryContent = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            galleryContent.Children.Add(IconCarrier("film", palette.Foreground, 11.5));
            galleryContent.Children.Add(new TextBlock
            {
                Text = "侧边画廊",
                FontSize = 11,
                FontWeight = FontWeights.Medium,
                Foreground = palette.Foreground,
                Margin = new Thickness(5, 0, 0, 0),
                VerticalAlignment = VerticalAlignment.Center
            });
            var galleryBtn = new Button
            {
                Height = 26,
                Padding = new Thickness(8, 0, 8, 0),
                Margin = new Thickness(0, 0, 6, 0),
                VerticalAlignment = VerticalAlignment.Center,
                Cursor = Cursors.Hand,
                Background = palette.SettingsCard,
                BorderBrush = palette.Border,
                BorderThickness = new Thickness(1),
                Content = galleryContent,
                ToolTip = "呼出屏幕侧边垂落图片画廊",
                Template = RoundedButton(HorizontalAlignment.Center, 7)
            };
            AutomationProperties.SetName(galleryBtn, "侧边画廊");
            galleryBtn.Click += (_, _) => { Close(); openGallery(); };
            DockPanel.SetDock(galleryBtn, Dock.Right);
            header.Children.Add(galleryBtn);
        }

        var grip = new Border
        {
            Background = Brushes.Transparent,
            Cursor = Cursors.SizeAll,
            ToolTip = "拖动标题栏移动窗口 · 拖曳边缘调整窗口大小",
            Padding = new Thickness(12, 0, 4, 0)
        };
        var title = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        title.Children.Add(GlyphTile("clipboard", accentBrush, 24, 12.5));
        title.Children.Add(new TextBlock
        {
            Text = "剪贴板历史",
            FontSize = 13.5,
            FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(8, 0, 7, 0)
        });
        count.Foreground = palette.Muted;
        title.Children.Add(new Border
        {
            Background = palette.Hover,
            CornerRadius = new CornerRadius(9),
            Padding = new Thickness(6, 1.5, 6, 1.5),
            Child = count,
            VerticalAlignment = VerticalAlignment.Center
        });
        grip.Child = title;
        grip.MouseLeftButtonDown += (_, e) => { if (e.ChangedButton == MouseButton.Left) DragMove(); };
        header.Children.Add(grip);
        headerShell.Child = header;
        DockPanel.SetDock(headerShell, Dock.Top);
        layout.Children.Add(headerShell);

        // 2. 工具栏（搜索框 + 3 个原生 SnapSegment 分类单选 + 收藏切换按钮）
        var toolbarShell = new Border
        {
            Background = palette.Sidebar,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(0, 0, 0, 1),
            Padding = new Thickness(12, 7, 12, 7)
        };
        var toolbar = new DockPanel { LastChildFill = true };

        pinnedFilterButton = new Button
        {
            Width = 28,
            Height = 28,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(0),
            Margin = new Thickness(6, 0, 0, 0),
            Cursor = Cursors.Hand,
            Background = palette.Panel,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Foreground = palette.Muted,
            Content = ToolbarGlyph.Make("pin", 12),
            ToolTip = "仅看已钉住记录（清空时保留）",
            Template = RoundedButton(HorizontalAlignment.Center, 7)
        };
        AutomationProperties.SetName(pinnedFilterButton, "仅看已钉住记录");
        pinnedFilterButton.Click += (_, _) =>
        {
            pinnedOnly = !pinnedOnly;
            UpdatePinnedFilterVisual();
            Refresh();
        };
        DockPanel.SetDock(pinnedFilterButton, Dock.Right);
        toolbar.Children.Add(pinnedFilterButton);

        var segments = new UniformGrid { Rows = 1 };
        var filters = new Border
        {
            Child = segments,
            CornerRadius = new CornerRadius(7),
            Background = palette.Input,
            Padding = new Thickness(2),
            Margin = new Thickness(8, 0, 0, 0),
            Width = 154,
            Height = 28
        };
        AutomationProperties.SetName(filters, "剪贴板分类");
        foreach (string kind in new[] { "全部", "图片", "文字" })
        {
            var segment = new RadioButton { Content = kind, IsChecked = kind == filter };
            segment.SetResourceReference(StyleProperty, "SnapSegment");
            segment.Checked += (_, _) =>
            {
                filter = kind;
                Refresh();
            };
            segments.Children.Add(segment);
        }
        DockPanel.SetDock(filters, Dock.Right);
        toolbar.Children.Add(filters);

        // 搜索输入容器
        var searchBorder = new Border
        {
            Height = 28,
            CornerRadius = new CornerRadius(8),
            Background = palette.Panel,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Padding = new Thickness(8, 0, 4, 0)
        };
        var searchDock = new DockPanel { LastChildFill = true };
        var searchIcon = IconCarrier("⌕", palette.Muted, 12);
        searchIcon.Margin = new Thickness(0, 0, 6, 0);
        DockPanel.SetDock(searchIcon, Dock.Left);
        searchDock.Children.Add(searchIcon);

        clearSearchButton = new Button
        {
            Width = 20,
            Height = 20,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(0),
            Visibility = Visibility.Collapsed,
            Cursor = Cursors.Hand,
            Background = Brushes.Transparent,
            BorderThickness = new Thickness(0),
            Foreground = palette.Muted,
            Content = ToolbarGlyph.Make("×", 10),
            ToolTip = "清除搜索",
            Template = RoundedButton(HorizontalAlignment.Center, 5)
        };
        clearSearchButton.Click += (_, _) => { searchBox.Text = ""; searchBox.Focus(); };
        DockPanel.SetDock(clearSearchButton, Dock.Right);
        searchDock.Children.Add(clearSearchButton);

        var searchOverlay = new Grid();
        searchPlaceholder.Text = "搜索文字、图片尺寸…";
        searchPlaceholder.FontSize = 12;
        searchPlaceholder.Foreground = palette.Muted;
        searchPlaceholder.VerticalAlignment = VerticalAlignment.Center;
        searchPlaceholder.IsHitTestVisible = false;

        searchBox.FontSize = 12;
        searchBox.Foreground = palette.Foreground;
        searchBox.CaretBrush = palette.Foreground;
        searchBox.Background = Brushes.Transparent;
        searchBox.BorderThickness = new Thickness(0);
        searchBox.Padding = new Thickness(0);
        searchBox.MinHeight = 0;
        searchBox.VerticalAlignment = VerticalAlignment.Center;
        searchBox.VerticalContentAlignment = VerticalAlignment.Center;
        searchBox.Template = BareTextBoxTemplate(VerticalAlignment.Center);
        AutomationProperties.SetName(searchBox, "搜索剪贴板历史");
        searchBox.GotKeyboardFocus += (_, _) => searchBorder.BorderBrush = accentBrush;
        searchBox.LostKeyboardFocus += (_, _) => searchBorder.BorderBrush = palette.Border;
        searchBox.TextChanged += (_, _) =>
        {
            searchQuery = searchBox.Text ?? "";
            bool hasText = searchQuery.Length > 0;
            searchPlaceholder.Visibility = hasText ? Visibility.Collapsed : Visibility.Visible;
            clearSearchButton.Visibility = hasText ? Visibility.Visible : Visibility.Collapsed;
            Refresh();
        };

        searchOverlay.Children.Add(searchPlaceholder);
        searchOverlay.Children.Add(searchBox);
        searchDock.Children.Add(searchOverlay);
        searchBorder.Child = searchDock;
        toolbar.Children.Add(searchBorder);

        toolbarShell.Child = toolbar;
        DockPanel.SetDock(toolbarShell, Dock.Top);
        layout.Children.Add(toolbarShell);

        // 3. 底栏
        var footerBorder = new Border
        {
            Height = 29,
            Background = palette.Panel,
            CornerRadius = new CornerRadius(0, 0, 14, 14),
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(0, 1, 0, 0),
            Padding = new Thickness(12, 0, 12, 0)
        };
        var footer = new DockPanel { LastChildFill = true };
        footerHint.Foreground = palette.Muted;
        DockPanel.SetDock(footerHint, Dock.Right);
        footer.Children.Add(footerHint);

        var lockIcon = IconCarrier("lock", palette.Muted, 10.5);
        lockIcon.Margin = new Thickness(0, 0, 5, 0);
        DockPanel.SetDock(lockIcon, Dock.Left);
        footer.Children.Add(lockIcon);
        footer.Children.Add(new TextBlock
        {
            Text = $"仅保存在本机 · 最多 {history.MaxItems} 条",
            FontSize = 10.5,
            Foreground = palette.Muted,
            VerticalAlignment = VerticalAlignment.Center
        });
        footerBorder.Child = footer;
        DockPanel.SetDock(footerBorder, Dock.Bottom);
        layout.Children.Add(footerBorder);

        // 4. 主体左右分栏（左列表 + 右预览）
        var bodyGrid = new Grid { Background = palette.Panel };
        bodyGrid.ColumnDefinitions.Add(listColumn);
        bodyGrid.ColumnDefinitions.Add(dividerColumn);
        bodyGrid.ColumnDefinitions.Add(detailColumn);

        var listScroller = new ScrollViewer
        {
            Content = rows,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Background = palette.Sidebar,
            Padding = new Thickness(6, 6, 6, 8)
        };
        Grid.SetColumn(listScroller, 0);
        bodyGrid.Children.Add(listScroller);

        verticalDivider = new Border { Width = 1, Background = palette.Border };
        Grid.SetColumn(verticalDivider, 1);
        bodyGrid.Children.Add(verticalDivider);

        detailHost.Background = palette.Panel;
        Grid.SetColumn(detailHost, 2);
        bodyGrid.Children.Add(detailHost);

        layout.Children.Add(bodyGrid);

        // 外框圆角容器 + 柔和窗口阴影 + 8 向缩放边缘热区
        var shell = new Border
        {
            Margin = new Thickness(ShadowMargin),
            CornerRadius = new CornerRadius(15),
            BorderThickness = new Thickness(1),
            BorderBrush = palette.Border,
            Background = palette.Panel,
            Child = layout,
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = 22,
                ShadowDepth = 6,
                Direction = 270,
                Opacity = dark ? 0.50 : 0.22
            }
        };

        var root = new Grid();
        root.Children.Add(shell);
        AttachResizeThumbs(root);
        Content = root;

        clearResetTimer.Tick += (_, _) =>
        {
            clearResetTimer.Stop();
            confirmClear = false;
            UpdateClearButtonVisual();
        };

        SizeChanged += (_, _) => UpdateResponsiveLayout();
        PreviewKeyDown += OnWindowPreviewKeyDown;
        Deactivated += (_, _) => { if (autoHideOnDeactivate) Close(); };
        Closed += (_, _) =>
        {
            clearResetTimer.Stop();
            history.Changed -= Refresh;
            onSizeSaved?.Invoke(Math.Max(360, Width - ShadowMargin * 2), Math.Max(400, Height - ShadowMargin * 2));
        };
        history.Changed += Refresh;

        WindowStartupLocation = WindowStartupLocation.Manual;
        SourceInitialized += (_, _) =>
        {
            var cursor = Desktop.Cursor;
            var monitor = Desktop.CursorMonitor;
            var area = System.Windows.Forms.Screen.FromPoint(cursor).WorkingArea;
            double scale = Desktop.ScaleForMonitor(monitor);
            int inset = (int)Math.Round(6 * scale);
            int width = Math.Clamp((int)Math.Round(Width * scale), 1, Math.Max(1, area.Width - inset * 2));
            int height = Math.Clamp((int)Math.Round(Height * scale), 1, Math.Max(1, area.Height - inset * 2));
            int x = Math.Clamp(cursor.X - width / 2, area.Left + inset, Math.Max(area.Left + inset, area.Right - width - inset));
            int y = Math.Clamp(cursor.Y - height / 3, area.Top + inset, Math.Max(area.Top + inset, area.Bottom - height - inset));
            Desktop.Place(this, new System.Drawing.Rectangle(x, y, width, height));
            Desktop.Exclude(this);
        };

        Loaded += (_, _) =>
        {
            UpdateResponsiveLayout();
            searchBox.Focus();
        };

        UpdateAutoHideVisual();
        UpdateResponsiveLayout();
        Refresh();
    }

    private bool IsSplitLayout => Math.Max(0, (ActualWidth > 0 ? ActualWidth : Width) - ShadowMargin * 2) >= SplitThreshold;

    private void UpdateResponsiveLayout()
    {
        double innerWidth = Math.Max(0, (ActualWidth > 0 ? ActualWidth : Width) - ShadowMargin * 2);
        bool split = innerWidth >= SplitThreshold;
        if (split)
        {
            double listWidth = Math.Clamp(innerWidth * 0.42, 236, 292);
            listColumn.Width = new GridLength(listWidth);
            dividerColumn.Width = new GridLength(1);
            detailColumn.Width = new GridLength(1, GridUnitType.Star);
            verticalDivider.Visibility = Visibility.Visible;
            detailHost.Visibility = Visibility.Visible;
            footerHint.Text = "↑↓ 选择 · Enter 复制 · Ctrl+1-9 速贴 · Esc 关闭";
        }
        else
        {
            listColumn.Width = new GridLength(1, GridUnitType.Star);
            dividerColumn.Width = new GridLength(0);
            detailColumn.Width = new GridLength(0);
            verticalDivider.Visibility = Visibility.Collapsed;
            detailHost.Visibility = Visibility.Collapsed;
            footerHint.Text = "拖宽窗口可开启右侧预览";
        }
    }

    private void OnClearClick()
    {
        if (history.Entries.Count == 0) return;
        if (!confirmClear)
        {
            confirmClear = true;
            UpdateClearButtonVisual();
            clearResetTimer.Stop();
            clearResetTimer.Start();
            return;
        }
        clearResetTimer.Stop();
        confirmClear = false;
        UpdateClearButtonVisual();
        int removed = history.Clear(keepPinned: true);
        int kept = history.Entries.Count(e => e.Pinned);
        if (removed == 0 && kept > 0)
            notify?.Invoke($"全部 {kept} 条记录均已钉住，未清空");
        else if (kept > 0)
            notify?.Invoke($"已清空 {removed} 条记录，保留 {kept} 条已钉住内容");
        else if (removed > 0)
            notify?.Invoke($"已清空 {removed} 条记录");
    }

    private void UpdateClearButtonVisual()
    {
        if (confirmClear)
        {
            clearButton.Width = double.NaN;
            clearButton.Padding = new Thickness(8, 0, 8, 0);
            clearButton.Background = SnapTheme.Brush(0xdc2626);
            clearButton.BorderBrush = SnapTheme.Brush(0xdc2626);
            clearButton.Foreground = Brushes.White;
            clearButton.Content = new TextBlock { Text = "确认清空?", FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White };
        }
        else
        {
            clearButton.Width = 26;
            clearButton.Padding = new Thickness(0);
            clearButton.Background = palette.SettingsCard;
            clearButton.BorderBrush = palette.Border;
            clearButton.Foreground = palette.Muted;
            clearButton.Content = ToolbarGlyph.Make("delete", 12.5);
        }
    }

    private void ToggleAutoHide()
    {
        autoHideOnDeactivate = !autoHideOnDeactivate;
        UpdateAutoHideVisual();
    }

    private void UpdateAutoHideVisual()
    {
        bool pinned = !autoHideOnDeactivate;
        autoHideButton.Foreground = pinned ? accentBrush : palette.Muted;
        autoHideButton.Background = pinned ? accentSoftBrush : palette.SettingsCard;
        autoHideButton.BorderBrush = pinned ? accentBorderBrush : palette.Border;
        autoHideButton.ToolTip = pinned ? "窗口已固定（点击改为失焦自动收起）" : "失焦自动收起（点击固定窗口）";
    }

    private void UpdatePinnedFilterVisual()
    {
        pinnedFilterButton.Foreground = pinnedOnly ? starBrush : palette.Muted;
        pinnedFilterButton.Background = pinnedOnly ? new SolidColorBrush(Color.FromArgb(36, 245, 158, 11)) : palette.Panel;
        pinnedFilterButton.BorderBrush = pinnedOnly ? new SolidColorBrush(Color.FromArgb(120, 245, 158, 11)) : palette.Border;
        pinnedFilterButton.Content = ToolbarGlyph.Make(pinnedOnly ? "pin-filled" : "pin", 12);
        pinnedFilterButton.ToolTip = pinnedOnly ? "显示全部记录" : "仅看已钉住记录（清空时保留）";
    }

    private void OnWindowPreviewKeyDown(object sender, KeyEventArgs e)
    {
        if (Keyboard.Modifiers == ModifierKeys.Control)
        {
            int digit = e.Key switch
            {
                >= Key.D1 and <= Key.D9 => (int)(e.Key - Key.D1),
                >= Key.NumPad1 and <= Key.NumPad9 => (int)(e.Key - Key.NumPad1),
                _ => -1
            };
            if (digit >= 0 && digit < currentVisible.Count)
            {
                e.Handled = true;
                CopyEntry(currentVisible[digit]);
                return;
            }
        }

        switch (e.Key)
        {
            case Key.Escape:
                e.Handled = true;
                if (!string.IsNullOrEmpty(searchBox.Text)) searchBox.Text = "";
                else Close();
                break;

            case Key.Up:
                e.Handled = true;
                MoveSelection(-1);
                break;

            case Key.Down:
                e.Handled = true;
                MoveSelection(1);
                break;

            case Key.Enter:
                if (SelectedEntry() is { } chosen)
                {
                    e.Handled = true;
                    CopyEntry(chosen);
                }
                break;

            case Key.Delete:
                if (!searchBox.IsKeyboardFocusWithin && SelectedEntry() is { } victim)
                {
                    e.Handled = true;
                    DeleteEntry(victim);
                }
                break;
        }
    }

    private void MoveSelection(int delta)
    {
        if (currentVisible.Count == 0) return;
        int currentIndex = currentVisible.FindIndex(e => e.Id == selectedId);
        int nextIndex = currentIndex < 0 ? 0 : Math.Clamp(currentIndex + delta, 0, currentVisible.Count - 1);
        selectedId = currentVisible[nextIndex].Id;
        Refresh();
    }

    private ClipboardEntry? SelectedEntry() =>
        currentVisible.FirstOrDefault(e => e.Id == selectedId) ?? currentVisible.FirstOrDefault();

    private void CopyEntry(ClipboardEntry entry)
    {
        history.Activate(entry);
        notify?.Invoke("已复制到剪贴板");
        Close();
    }

    private void DeleteEntry(ClipboardEntry entry)
    {
        int idx = currentVisible.FindIndex(e => e.Id == entry.Id);
        history.Remove(entry.Id);
        if (currentVisible.Count > 0)
            selectedId = currentVisible[Math.Clamp(idx, 0, currentVisible.Count - 1)].Id;
    }

    private bool MatchesSearch(ClipboardEntry entry, string query)
    {
        if (string.IsNullOrWhiteSpace(query)) return true;
        if (entry.Text is { } text) return text.Contains(query, StringComparison.OrdinalIgnoreCase);
        if (entry.ImagePath != null)
        {
            string desc = "图片 image png";
            try
            {
                var thumb = history.Thumbnail(entry);
                desc += $" {thumb.PixelWidth}x{thumb.PixelHeight} {thumb.PixelWidth}×{thumb.PixelHeight}";
            }
            catch (IOException) { }
            return desc.Contains(query, StringComparison.OrdinalIgnoreCase);
        }
        return false;
    }

    private void Refresh()
    {
        string trimmedQuery = searchQuery.Trim();
        var filtered = history.Entries
            .Where(e => filter switch
            {
                "图片" => e.ImagePath != null,
                "文字" => e.ImagePath == null,
                _ => true
            })
            .Where(e => !pinnedOnly || e.Pinned)
            .Where(e => MatchesSearch(e, trimmedQuery))
            .ToList();

        currentVisible = filtered.Where(e => e.Pinned).Concat(filtered.Where(e => !e.Pinned)).ToList();

        if (selectedId is null || !currentVisible.Any(e => e.Id == selectedId))
            selectedId = currentVisible.FirstOrDefault()?.Id;

        count.Text = currentVisible.Count.ToString();
        AutomationProperties.SetName(count, $"{count.Text} 条记录");
        clearButton.IsEnabled = history.Entries.Count > 0;
        if (history.Entries.Count == 0 && confirmClear)
        {
            confirmClear = false;
            clearResetTimer.Stop();
            UpdateClearButtonVisual();
        }

        rows.Children.Clear();
        if (currentVisible.Count == 0)
        {
            var empty = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(12, 108, 12, 0) };
            var badge = GlyphTile(pinnedOnly ? "pin" : "clipboard", palette.Muted, 40, 18);
            badge.HorizontalAlignment = HorizontalAlignment.Center;
            empty.Children.Add(badge);
            string emptyTitle = !string.IsNullOrEmpty(trimmedQuery)
                ? "没有匹配的记录"
                : pinnedOnly ? "还没有钉住的记录" : (filter == "全部" ? "还没有记录" : $"还没有{filter}记录");
            string emptySub = !string.IsNullOrEmpty(trimmedQuery)
                ? "试试更换搜索关键词"
                : pinnedOnly ? "点击图钉可钉住常用内容，清空时自动保留" : "复制的文字和图片会出现在这里";
            empty.Children.Add(new TextBlock
            {
                Text = emptyTitle,
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 10, 0, 0)
            });
            empty.Children.Add(new TextBlock
            {
                Text = emptySub,
                FontSize = 11.5,
                Foreground = palette.Muted,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 5, 0, 0)
            });
            rows.Children.Add(empty);
        }
        else
        {
            for (int idx = 0; idx < currentVisible.Count; idx++)
            {
                var entry = currentVisible[idx];
                rows.Children.Add(BuildListRow(entry, idx, entry.Id == selectedId));
            }
        }

        RenderDetailPane(SelectedEntry());
    }

    private UIElement BuildListRow(ClipboardEntry entry, int index, bool isSelected)
    {
        var card = new Border
        {
            CornerRadius = new CornerRadius(9),
            Margin = new Thickness(2, 2, 2, 2),
            Padding = new Thickness(8, 7, 8, 7),
            Background = isSelected ? accentSoftBrush : Brushes.Transparent,
            BorderBrush = isSelected ? accentBorderBrush : Brushes.Transparent,
            BorderThickness = new Thickness(1),
            Cursor = Cursors.Hand
        };

        var row = new DockPanel { LastChildFill = true };

        // 悬停/选中时的快捷操作按钮（收藏 / 删除）
        var quickActions = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(6, 0, 0, 0),
            Visibility = Visibility.Collapsed
        };
        var starBtn = MiniIconButton(entry.Pinned ? "pin-filled" : "pin", entry.Pinned ? starBrush : palette.Muted,
            entry.Pinned ? "取消钉住" : "钉住（清空时保留）", () => history.TogglePin(entry.Id));
        var delBtn = MiniIconButton("delete", palette.Muted, "删除此条记录", () => DeleteEntry(entry));
        quickActions.Children.Add(starBtn);
        quickActions.Children.Add(delBtn);
        DockPanel.SetDock(quickActions, Dock.Right);
        row.Children.Add(quickActions);

        if (entry.ImagePath != null)
        {
            BitmapSource? thumb = null;
            try { thumb = history.Thumbnail(entry, 200); }
            catch (IOException) { }
            catch (NotSupportedException) { }

            if (thumb != null)
            {
                var thumbFrame = new Border
                {
                    Width = 74,
                    Height = 46,
                    CornerRadius = new CornerRadius(6),
                    Background = checkerboardBrush,
                    BorderBrush = palette.Border,
                    BorderThickness = new Thickness(1),
                    Margin = new Thickness(0, 0, 9, 0),
                    ClipToBounds = true,
                    Child = new Image { Source = thumb, Stretch = Stretch.Uniform }
                };
                DockPanel.SetDock(thumbFrame, Dock.Left);
                row.Children.Add(thumbFrame);
            }

            var meta = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var titleLine = new StackPanel { Orientation = Orientation.Horizontal };
            if (entry.Pinned)
            {
                var starIcon = IconCarrier("pin-filled", starBrush, 9.5);
                starIcon.Margin = new Thickness(0, 0, 4, 0);
                titleLine.Children.Add(starIcon);
            }
            string dimText = thumb is not null ? $"图片 · {thumb.PixelWidth}×{thumb.PixelHeight}" : "图片";
            titleLine.Children.Add(new TextBlock
            {
                Text = dimText,
                FontSize = 11.5,
                FontWeight = FontWeights.Medium,
                Foreground = palette.Foreground,
                TextTrimming = TextTrimming.CharacterEllipsis
            });
            meta.Children.Add(titleLine);
            meta.Children.Add(BuildSubMetaLine(entry.Date.ToString("HH:mm:ss"), index));
            row.Children.Add(meta);
        }
        else
        {
            string rawText = entry.Text ?? "";
            string collapsed = Regex.Replace(rawText, @"\s+", " ").Trim();
            var contentStack = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            var firstLine = new DockPanel { LastChildFill = true };
            if (entry.Pinned)
            {
                var starIcon = IconCarrier("pin-filled", starBrush, 9.5);
                starIcon.Margin = new Thickness(0, 2, 4, 0);
                starIcon.VerticalAlignment = VerticalAlignment.Top;
                DockPanel.SetDock(starIcon, Dock.Left);
                firstLine.Children.Add(starIcon);
            }
            firstLine.Children.Add(new TextBlock
            {
                Text = collapsed.Length > 0 ? collapsed : rawText,
                FontSize = 12,
                Foreground = palette.Foreground,
                TextWrapping = TextWrapping.Wrap,
                TextTrimming = TextTrimming.CharacterEllipsis,
                MaxHeight = 34
            });
            contentStack.Children.Add(firstLine);
            contentStack.Children.Add(BuildSubMetaLine($"{rawText.Length} 字 · {entry.Date:HH:mm:ss}", index));
            row.Children.Add(contentStack);
        }

        card.Child = row;
        card.MouseEnter += (_, _) =>
        {
            if (!isSelected) card.Background = palette.Hover;
            quickActions.Visibility = Visibility.Visible;
        };
        card.MouseLeave += (_, _) =>
        {
            if (!isSelected) card.Background = Brushes.Transparent;
            quickActions.Visibility = Visibility.Collapsed;
        };
        card.MouseLeftButtonDown += (_, e) =>
        {
            if (e.ClickCount >= 2 || !IsSplitLayout)
            {
                CopyEntry(entry);
                return;
            }
            if (selectedId != entry.Id)
            {
                selectedId = entry.Id;
                Refresh();
            }
        };

        return card;
    }

    private UIElement BuildSubMetaLine(string primary, int index)
    {
        var line = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 3, 0, 0) };
        line.Children.Add(new TextBlock
        {
            Text = primary,
            FontSize = 10,
            Foreground = palette.Muted,
            FontFamily = new FontFamily("Consolas"),
            VerticalAlignment = VerticalAlignment.Center
        });
        if (index < 9)
        {
            line.Children.Add(new Border
            {
                Background = palette.Hover,
                CornerRadius = new CornerRadius(4),
                Padding = new Thickness(4, 0.5, 4, 0.5),
                Margin = new Thickness(6, 0, 0, 0),
                Child = new TextBlock
                {
                    Text = $"Ctrl+{index + 1}",
                    FontSize = 9.5,
                    Foreground = palette.Muted,
                    FontFamily = new FontFamily("Consolas")
                }
            });
        }
        return line;
    }

    private void RenderDetailPane(ClipboardEntry? entry)
    {
        if (entry is null)
        {
            var placeholder = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            placeholder.Children.Add(IconCarrier("clipboard", palette.Muted, 24));
            placeholder.Children.Add(new TextBlock
            {
                Text = "选择左侧记录查看完整内容",
                FontSize = 12,
                Foreground = palette.Muted,
                Margin = new Thickness(0, 8, 0, 0),
                HorizontalAlignment = HorizontalAlignment.Center
            });
            detailHost.Child = placeholder;
            return;
        }

        var container = new DockPanel { LastChildFill = true, Margin = new Thickness(14, 10, 14, 12) };

        // 顶部元信息条
        var metaBar = new DockPanel { LastChildFill = true, Margin = new Thickness(0, 0, 0, 10) };
        var delBtn = MiniIconButton("delete", palette.Muted, "删除此条记录", () => DeleteEntry(entry));
        var starBtn = MiniIconButton(entry.Pinned ? "pin-filled" : "pin", entry.Pinned ? starBrush : palette.Muted,
            entry.Pinned ? "取消钉住" : "钉住（清空时保留）", () => history.TogglePin(entry.Id));
        var stamp = new TextBlock
        {
            Text = entry.Date.ToString("MM-dd HH:mm:ss"),
            FontSize = 10.5,
            Foreground = palette.Muted,
            FontFamily = new FontFamily("Consolas"),
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 8, 0)
        };
        DockPanel.SetDock(delBtn, Dock.Right);
        DockPanel.SetDock(starBtn, Dock.Right);
        DockPanel.SetDock(stamp, Dock.Right);
        metaBar.Children.Add(delBtn);
        metaBar.Children.Add(starBtn);
        metaBar.Children.Add(stamp);

        BitmapSource? fullImage = null;
        if (entry.ImagePath != null)
        {
            try { fullImage = history.Image(entry); }
            catch (IOException) { }
            catch (NotSupportedException) { }
        }

        var badgeStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var pill = new Border
        {
            Background = accentSoftBrush,
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(8, 2.5, 8, 2.5),
            Child = new TextBlock
            {
                Text = entry.ImagePath != null ? "图片" : "纯文本",
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                Foreground = accentBrush
            }
        };
        badgeStack.Children.Add(pill);
        if (fullImage != null)
        {
            badgeStack.Children.Add(new TextBlock
            {
                Text = $"{fullImage.PixelWidth} × {fullImage.PixelHeight}",
                FontSize = 11,
                Foreground = palette.Muted,
                FontFamily = new FontFamily("Consolas"),
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(8, 0, 0, 0)
            });
        }
        else if (entry.Text is { } text)
        {
            int lines = text.Split('\n').Length;
            badgeStack.Children.Add(new TextBlock
            {
                Text = $"{text.Length} 字 · {lines} 行",
                FontSize = 11,
                Foreground = palette.Muted,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(8, 0, 0, 0)
            });
        }
        metaBar.Children.Add(badgeStack);
        DockPanel.SetDock(metaBar, Dock.Top);
        container.Children.Add(metaBar);

        // 底部动作条
        var actionBar = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 12, 0, 0) };
        var copyBtn = PrimaryActionButton("复制", () => CopyEntry(entry));
        actionBar.Children.Add(copyBtn);

        if (fullImage != null)
        {
            var captured = fullImage;
            if (pinImage != null)
                actionBar.Children.Add(SecondaryActionButton("贴图", () => { Close(); pinImage(captured); }));
            // 保留纯字符串 Content = "编辑" 以兼容自动化测试契约，并使用现代圆角按钮样式
            var editBtn = SecondaryActionButton("编辑", () => { Close(); editImage(captured); });
            actionBar.Children.Add(editBtn);
            if (recognizeImage != null)
                actionBar.Children.Add(SecondaryActionButton("取字", () => { Close(); recognizeImage(captured); }));
        }
        else if (entry.Text is { } text && pinText != null)
        {
            actionBar.Children.Add(SecondaryActionButton("贴出文字", () => { Close(); pinText(text); }));
        }

        DockPanel.SetDock(actionBar, Dock.Bottom);
        container.Children.Add(actionBar);

        // 中间预览区
        if (fullImage != null)
        {
            if (previewEntryId != entry.Id)
            {
                previewEntryId = entry.Id;
                previewZoom = 1.0;
                previewPanX = 0;
                previewPanY = 0;
            }
            container.Children.Add(BuildZoomableImagePreview(fullImage));
        }
        else
        {
            var textView = new TextBox
            {
                Text = entry.Text ?? "",
                IsReadOnly = true,
                BorderThickness = new Thickness(0),
                Background = Brushes.Transparent,
                Foreground = palette.Foreground,
                FontSize = 12.5,
                TextWrapping = TextWrapping.Wrap,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                Padding = new Thickness(10),
                AcceptsReturn = true,
                Template = BareTextBoxTemplate(VerticalAlignment.Stretch)
            };
            container.Children.Add(new Border
            {
                CornerRadius = new CornerRadius(10),
                Background = palette.SettingsCard,
                BorderBrush = palette.Border,
                BorderThickness = new Thickness(1),
                Child = textView
            });
        }

        detailHost.Child = container;
    }

    private Border BuildZoomableImagePreview(BitmapSource fullImage)
    {
        const double minZoom = 0.5;
        const double maxZoom = 10.0;

        var scaleTransform = new ScaleTransform(previewZoom, previewZoom);
        var translateTransform = new TranslateTransform(previewPanX, previewPanY);
        var transforms = new TransformGroup();
        transforms.Children.Add(scaleTransform);
        transforms.Children.Add(translateTransform);

        var image = new Image
        {
            Source = fullImage,
            Stretch = Stretch.Uniform,
            Margin = new Thickness(10),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            RenderTransformOrigin = new Point(0.5, 0.5),
            RenderTransform = transforms
        };
        RenderOptions.SetBitmapScalingMode(image, previewZoom > 4.0 ? BitmapScalingMode.NearestNeighbor : BitmapScalingMode.HighQuality);

        var viewport = new Grid
        {
            Background = Brushes.Transparent,
            ClipToBounds = true
        };
        viewport.Children.Add(image);

        var percentText = new TextBlock
        {
            Text = $"{Math.Round(previewZoom * 100):0}%",
            FontSize = 10.5,
            FontWeight = FontWeights.SemiBold,
            FontFamily = new FontFamily("Consolas"),
            Foreground = Math.Abs(previewZoom - 1.0) > 0.01 ? accentBrush : palette.Foreground,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center
        };

        Button ZoomHudButton(string glyph, string tip, Action click)
        {
            var btn = new Button
            {
                Width = 22,
                Height = 22,
                MinWidth = 0,
                MinHeight = 0,
                Padding = new Thickness(0),
                Cursor = Cursors.Hand,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                Foreground = palette.Foreground,
                Content = new TextBlock
                {
                    Text = glyph,
                    FontSize = 13,
                    FontWeight = FontWeights.SemiBold,
                    Foreground = palette.Foreground,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(0, -1, 0, 0)
                },
                ToolTip = tip,
                Template = RoundedButton(HorizontalAlignment.Center, 5)
            };
            btn.Click += (_, e) => { e.Handled = true; click(); };
            return btn;
        }

        void ClampPan()
        {
            double availW = Math.Max(1, viewport.ActualWidth - 20);
            double availH = Math.Max(1, viewport.ActualHeight - 20);
            double fit = Math.Min(availW / Math.Max(1, fullImage.PixelWidth), availH / Math.Max(1, fullImage.PixelHeight));
            double scaledW = fullImage.PixelWidth * fit * previewZoom;
            double scaledH = fullImage.PixelHeight * fit * previewZoom;
            double maxX = Math.Max(0, (scaledW - viewport.ActualWidth + 20) / 2);
            double maxY = Math.Max(0, (scaledH - viewport.ActualHeight + 20) / 2);
            previewPanX = Math.Clamp(previewPanX, -maxX, maxX);
            previewPanY = Math.Clamp(previewPanY, -maxY, maxY);
        }

        void SyncVisual()
        {
            ClampPan();
            scaleTransform.ScaleX = previewZoom;
            scaleTransform.ScaleY = previewZoom;
            translateTransform.X = previewPanX;
            translateTransform.Y = previewPanY;
            RenderOptions.SetBitmapScalingMode(image, previewZoom > 4.0 ? BitmapScalingMode.NearestNeighbor : BitmapScalingMode.HighQuality);
            percentText.Text = $"{Math.Round(previewZoom * 100):0}%";
            percentText.Foreground = Math.Abs(previewZoom - 1.0) > 0.01 ? accentBrush : palette.Foreground;
            viewport.Cursor = previewZoom > 1.01 ? Cursors.Hand : Cursors.Arrow;
        }

        void ApplyZoom(double candidate, Point anchor)
        {
            double oldZoom = previewZoom;
            double nextZoom = Math.Clamp(candidate, minZoom, maxZoom);
            if (Math.Abs(nextZoom - oldZoom) <= 0.0005) return;
            double ratio = nextZoom / oldZoom;
            double cx = viewport.ActualWidth / 2;
            double cy = viewport.ActualHeight / 2;
            previewPanX = (anchor.X - cx) * (1 - ratio) + previewPanX * ratio;
            previewPanY = (anchor.Y - cy) * (1 - ratio) + previewPanY * ratio;
            previewZoom = nextZoom;
            SyncVisual();
        }

        void StepZoom(double factor)
        {
            double next = Math.Clamp(previewZoom * factor, minZoom, maxZoom);
            if (Math.Abs(next - 1.0) < 0.06)
            {
                previewZoom = 1.0;
                previewPanX = 0;
                previewPanY = 0;
                SyncVisual();
            }
            else
            {
                ApplyZoom(next, new Point(viewport.ActualWidth / 2, viewport.ActualHeight / 2));
            }
        }

        var resetBtn = new Button
        {
            MinWidth = 42,
            Height = 22,
            MinHeight = 0,
            Padding = new Thickness(4, 0, 4, 0),
            Cursor = Cursors.Hand,
            Background = Brushes.Transparent,
            BorderThickness = new Thickness(0),
            Content = percentText,
            ToolTip = "点击复位为适配大小 · 滚轮缩放 · 拖动平移 · 双击放大/复位",
            Template = RoundedButton(HorizontalAlignment.Center, 5)
        };
        resetBtn.Click += (_, e) =>
        {
            e.Handled = true;
            previewZoom = 1.0;
            previewPanX = 0;
            previewPanY = 0;
            SyncVisual();
        };

        var hudStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        hudStack.Children.Add(ZoomHudButton("−", "缩小", () => StepZoom(1.0 / 1.25)));
        hudStack.Children.Add(resetBtn);
        hudStack.Children.Add(ZoomHudButton("+", "放大", () => StepZoom(1.25)));

        var hudBg = palette.Panel is SolidColorBrush panelSolid
            ? new SolidColorBrush(Color.FromArgb(232, panelSolid.Color.R, panelSolid.Color.G, panelSolid.Color.B))
            : palette.Panel;
        var hud = new Border
        {
            HorizontalAlignment = HorizontalAlignment.Right,
            VerticalAlignment = VerticalAlignment.Bottom,
            Margin = new Thickness(0, 0, 8, 8),
            Padding = new Thickness(3, 2, 3, 2),
            CornerRadius = new CornerRadius(8),
            Background = hudBg,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Child = hudStack,
            Effect = new DropShadowEffect { Color = Colors.Black, BlurRadius = 8, ShadowDepth = 2, Opacity = 0.24 }
        };

        bool isPanning = false;
        Point dragStart = default;
        double startPanX = 0;
        double startPanY = 0;

        viewport.PreviewMouseWheel += (_, e) =>
        {
            double steps = e.Delta / 120.0;
            double factor = Math.Pow(1.18, steps);
            ApplyZoom(previewZoom * factor, e.GetPosition(viewport));
            e.Handled = true;
        };

        viewport.MouseLeftButtonDown += (_, e) =>
        {
            var p = e.GetPosition(viewport);
            if (e.ClickCount >= 2)
            {
                if (previewZoom <= 1.05)
                    ApplyZoom(2.0, p);
                else
                {
                    previewZoom = 1.0;
                    previewPanX = 0;
                    previewPanY = 0;
                    SyncVisual();
                }
                e.Handled = true;
                return;
            }
            if (previewZoom > 1.01)
            {
                isPanning = true;
                dragStart = p;
                startPanX = previewPanX;
                startPanY = previewPanY;
                viewport.CaptureMouse();
                viewport.Cursor = Cursors.SizeAll;
                e.Handled = true;
            }
        };

        viewport.MouseMove += (_, e) =>
        {
            if (!isPanning) return;
            var p = e.GetPosition(viewport);
            previewPanX = startPanX + (p.X - dragStart.X);
            previewPanY = startPanY + (p.Y - dragStart.Y);
            SyncVisual();
        };

        viewport.MouseLeftButtonUp += (_, _) =>
        {
            if (!isPanning) return;
            isPanning = false;
            if (viewport.IsMouseCaptured) viewport.ReleaseMouseCapture();
            viewport.Cursor = previewZoom > 1.01 ? Cursors.Hand : Cursors.Arrow;
        };

        viewport.SizeChanged += (_, _) => SyncVisual();

        var wrapper = new Grid();
        wrapper.Children.Add(viewport);
        wrapper.Children.Add(hud);

        return new Border
        {
            CornerRadius = new CornerRadius(10),
            Background = checkerboardBrush,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            ClipToBounds = true,
            Child = wrapper
        };
    }

    private void AttachResizeThumbs(Grid root)
    {
        const double edge = 6;
        void AddThumb(HorizontalAlignment h, VerticalAlignment v, double w, double hSize, Cursor cursor, int dx, int dy, int dw, int dh)
        {
            var thumb = new Thumb
            {
                HorizontalAlignment = h,
                VerticalAlignment = v,
                Width = w,
                Height = hSize,
                Opacity = 0,
                Cursor = cursor,
                Margin = new Thickness(ShadowMargin - 2)
            };
            thumb.DragDelta += (_, e) =>
            {
                if (dw != 0)
                {
                    double nextW = Math.Clamp(Width + e.HorizontalChange * dw, MinWidth, 1280 + ShadowMargin * 2);
                    double applied = nextW - Width;
                    if (dx != 0) Left -= applied;
                    Width = nextW;
                }
                if (dh != 0)
                {
                    double nextH = Math.Clamp(Height + e.VerticalChange * dh, MinHeight, 1000 + ShadowMargin * 2);
                    double applied = nextH - Height;
                    if (dy != 0) Top -= applied;
                    Height = nextH;
                }
            };
            root.Children.Add(thumb);
        }

        AddThumb(HorizontalAlignment.Left, VerticalAlignment.Stretch, edge, double.NaN, Cursors.SizeWE, 1, 0, -1, 0);
        AddThumb(HorizontalAlignment.Right, VerticalAlignment.Stretch, edge, double.NaN, Cursors.SizeWE, 0, 0, 1, 0);
        AddThumb(HorizontalAlignment.Stretch, VerticalAlignment.Top, double.NaN, edge, Cursors.SizeNS, 0, 1, 0, -1);
        AddThumb(HorizontalAlignment.Stretch, VerticalAlignment.Bottom, double.NaN, edge, Cursors.SizeNS, 0, 0, 0, 1);
        AddThumb(HorizontalAlignment.Left, VerticalAlignment.Top, 10, 10, Cursors.SizeNWSE, 1, 1, -1, -1);
        AddThumb(HorizontalAlignment.Right, VerticalAlignment.Top, 10, 10, Cursors.SizeNESW, 0, 1, 1, -1);
        AddThumb(HorizontalAlignment.Left, VerticalAlignment.Bottom, 10, 10, Cursors.SizeNESW, 1, 0, -1, 1);
        AddThumb(HorizontalAlignment.Right, VerticalAlignment.Bottom, 10, 10, Cursors.SizeNWSE, 0, 0, 1, 1);
    }

    private Button HeaderIconButton(string glyph, string label, Action invoke)
    {
        var button = new Button
        {
            Width = 26,
            Height = 26,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(0),
            Margin = new Thickness(0, 0, 6, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Foreground = palette.Muted,
            Cursor = Cursors.Hand,
            Background = palette.SettingsCard,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Content = ToolbarGlyph.Make(glyph, 12.5),
            ToolTip = label,
            Template = RoundedButton(HorizontalAlignment.Center, 7)
        };
        AutomationProperties.SetName(button, label);
        button.Click += (_, _) => invoke();
        return button;
    }

    private Button MiniIconButton(string glyph, Brush foreground, string label, Action invoke)
    {
        var button = new Button
        {
            Width = 24,
            Height = 24,
            MinWidth = 0,
            MinHeight = 0,
            Padding = new Thickness(0),
            Margin = new Thickness(3, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Foreground = foreground,
            Cursor = Cursors.Hand,
            Background = palette.Panel,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Content = ToolbarGlyph.Make(glyph, 11),
            ToolTip = label,
            Template = RoundedButton(HorizontalAlignment.Center, 6)
        };
        AutomationProperties.SetName(button, label);
        button.Click += (_, e) => { e.Handled = true; invoke(); };
        return button;
    }

    private static ControlTemplate BareTextBoxTemplate(VerticalAlignment hostAlignment)
    {
        var host = new FrameworkElementFactory(typeof(ScrollViewer)) { Name = "PART_ContentHost" };
        host.SetValue(FrameworkElement.VerticalAlignmentProperty, hostAlignment);
        host.SetValue(Control.BackgroundProperty, Brushes.Transparent);
        host.SetValue(Control.BorderThicknessProperty, new Thickness(0));
        host.SetValue(Control.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
        host.SetValue(UIElement.FocusableProperty, false);
        return new ControlTemplate(typeof(TextBox)) { VisualTree = host };
    }

    private Button PrimaryActionButton(string label, Action invoke)
    {
        var button = new Button
        {
            Height = 30,
            Padding = new Thickness(14, 0, 14, 0),
            Margin = new Thickness(0, 0, 8, 0),
            Cursor = Cursors.Hand,
            Background = accentBrush,
            BorderBrush = accentBrush,
            BorderThickness = new Thickness(1),
            Foreground = Brushes.White,
            FontSize = 12,
            FontWeight = FontWeights.SemiBold,
            Content = label,
            Template = RoundedButton(HorizontalAlignment.Center, 8, hoverOverride: new SolidColorBrush(Color.FromRgb(99, 118, 245)))
        };
        AutomationProperties.SetName(button, label);
        button.Click += (_, _) => invoke();
        return button;
    }

    private Button SecondaryActionButton(string label, Action invoke)
    {
        var button = new Button
        {
            Height = 30,
            Padding = new Thickness(11, 0, 11, 0),
            Margin = new Thickness(0, 0, 7, 0),
            Cursor = Cursors.Hand,
            Background = palette.SettingsCard,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Foreground = palette.Foreground,
            FontSize = 12,
            FontWeight = FontWeights.Medium,
            Content = label,
            Template = RoundedButton(HorizontalAlignment.Center, 8)
        };
        AutomationProperties.SetName(button, label);
        button.Click += (_, _) => invoke();
        return button;
    }

    private ControlTemplate RoundedButton(HorizontalAlignment horizontal, int radius, Brush? hoverOverride = null)
    {
        var shell = new FrameworkElementFactory(typeof(Border)) { Name = "Shell" };
        shell.SetValue(Border.CornerRadiusProperty, new CornerRadius(radius));
        shell.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
        shell.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
        shell.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));
        shell.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Control.PaddingProperty));
        var content = new FrameworkElementFactory(typeof(ContentPresenter));
        content.SetValue(HorizontalAlignmentProperty, horizontal);
        content.SetValue(VerticalAlignmentProperty, VerticalAlignment.Center);
        shell.AppendChild(content);
        var template = new ControlTemplate(typeof(Button)) { VisualTree = shell };
        var hovered = new Trigger { Property = IsMouseOverProperty, Value = true };
        hovered.Setters.Add(new Setter(Border.BackgroundProperty, hoverOverride ?? palette.Hover, "Shell"));
        template.Triggers.Add(hovered);
        var pressed = new Trigger { Property = ButtonBase.IsPressedProperty, Value = true };
        pressed.Setters.Add(new Setter(OpacityProperty, 0.78, "Shell"));
        template.Triggers.Add(pressed);
        var disabled = new Trigger { Property = IsEnabledProperty, Value = false };
        disabled.Setters.Add(new Setter(OpacityProperty, 0.35, "Shell"));
        template.Triggers.Add(disabled);
        return template;
    }

    private static ContentControl IconCarrier(string name, Brush tint, double size) => new()
    {
        Foreground = tint,
        Content = ToolbarGlyph.Make(name, size),
        Focusable = false,
        VerticalAlignment = VerticalAlignment.Center,
        HorizontalAlignment = HorizontalAlignment.Center,
        IsHitTestVisible = false
    };

    private static Border GlyphTile(string name, Brush tint, double boxSize = 29, double iconSize = 13)
    {
        Brush fill = tint.Clone();
        fill.Opacity = 0.14;
        return new Border
        {
            Width = boxSize,
            Height = boxSize,
            CornerRadius = new CornerRadius(7),
            Background = fill,
            Child = IconCarrier(name, tint, iconSize),
            VerticalAlignment = VerticalAlignment.Center
        };
    }

    private static DrawingBrush CreateCheckerboardBrush(bool dark)
    {
        var light = new SolidColorBrush(dark ? Color.FromRgb(38, 41, 48) : Color.FromRgb(245, 246, 248));
        var dim = new SolidColorBrush(dark ? Color.FromRgb(49, 53, 62) : Color.FromRgb(228, 231, 236));
        var group = new DrawingGroup();
        group.Children.Add(new GeometryDrawing(light, null, new RectangleGeometry(new Rect(0, 0, 16, 16))));
        group.Children.Add(new GeometryDrawing(dim, null, new RectangleGeometry(new Rect(0, 0, 8, 8))));
        group.Children.Add(new GeometryDrawing(dim, null, new RectangleGeometry(new Rect(8, 8, 8, 8))));
        var brush = new DrawingBrush(group)
        {
            Viewport = new Rect(0, 0, 16, 16),
            ViewportUnits = BrushMappingMode.Absolute,
            TileMode = TileMode.Tile
        };
        brush.Freeze();
        return brush;
    }
}
