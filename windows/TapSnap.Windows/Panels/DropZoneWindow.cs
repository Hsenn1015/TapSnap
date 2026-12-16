using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Media.Imaging;
using DrawingRect = System.Drawing.Rectangle;

namespace TapSnap.Windows;

internal static class DropZoneCatalog
{
    public const string ModeEdgeShelf = "edgeShelf";
    public const string ModeFloatingPod = "floatingPod";

    public static readonly string[] ModeLabels = ["贴边暂存架", "Dropover 悬浮舱"];

    public static string ResolveMode(string? raw) =>
        string.Equals(raw, ModeFloatingPod, StringComparison.OrdinalIgnoreCase) ? ModeFloatingPod : ModeEdgeShelf;

    public static string ModeToDisplay(string? raw) =>
        ResolveMode(raw) == ModeFloatingPod ? "Dropover 悬浮舱" : "贴边暂存架";

    public static string DisplayToMode(string? label) =>
        label == "Dropover 悬浮舱" ? ModeFloatingPod : ModeEdgeShelf;
}

internal sealed record DropZoneItem(
    Guid Id,
    string Kind, // "file" | "image" | "text"
    string Title,
    string Subtitle,
    DateTime Date,
    string? PathOrCacheName,
    int Width = 0,
    int Height = 0,
    string? Text = null)
{
    private static readonly HashSet<string> ImageExts = new(StringComparer.OrdinalIgnoreCase)
    {
        ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".heic"
    };

    public bool IsImage =>
        Kind == "image" || (Kind == "file" && !string.IsNullOrEmpty(PathOrCacheName) && ImageExts.Contains(Path.GetExtension(PathOrCacheName)));
}

/// TapSnap Drop Zone 临时暂存空间数据模型与本机存储。
internal sealed class DropZoneStore
{
    private const int MaxItems = 60;
    private readonly string folder = Path.Combine(Settings.DirectoryPath, "DropZone");
    private readonly string cacheFolder = Path.Combine(Settings.DirectoryPath, "DropZone", "Cache");
    private readonly string dragExportFolder = Path.Combine(Path.GetTempPath(), "TapSnap-DropZoneDrag");
    private readonly Dictionary<Guid, BitmapSource> thumbCache = new();
    private readonly List<DropZoneItem> items;

    public DropZoneStore()
    {
        items = Load();
    }

    public event Action? Changed;
    public IReadOnlyList<DropZoneItem> Items => items;

    public int AddFiles(IEnumerable<string> paths)
    {
        int added = 0;
        foreach (string raw in paths)
        {
            if (string.IsNullOrWhiteSpace(raw)) continue;
            string full;
            try { full = Path.GetFullPath(raw); } catch { continue; }
            bool isFile = File.Exists(full);
            bool isDir = !isFile && Directory.Exists(full);
            if (!isFile && !isDir) continue;

            int existing = items.FindIndex(i => i.Kind == "file" && string.Equals(i.PathOrCacheName, full, StringComparison.OrdinalIgnoreCase));
            if (existing >= 0)
            {
                var found = items[existing];
                items.RemoveAt(existing);
                items.Insert(0, found);
                continue;
            }

            string sub = isDir ? "文件夹 · 路径引用" : $"{FormatBytes(new FileInfo(full).Length)} · 路径引用";
            items.Insert(0, new DropZoneItem(Guid.NewGuid(), "file", Path.GetFileName(full), sub, DateTime.Now, full));
            added++;
        }
        TrimAndPersist();
        return added;
    }

    public DropZoneItem? AddImage(BitmapSource image, string? title = null)
    {
        try
        {
            Directory.CreateDirectory(cacheFolder);
            var id = Guid.NewGuid();
            string fileName = $"{id:N}.png";
            string fullPath = Path.Combine(cacheFolder, fileName);
            Images.Save(image, fullPath);
            long size = new FileInfo(fullPath).Length;
            string display = title ?? $"TapSnap_{DateTime.Now:yyyyMMdd_HHmmss}.png";
            var item = new DropZoneItem(id, "image", display, $"{image.PixelWidth} × {image.PixelHeight} · {FormatBytes(size)}",
                DateTime.Now, fileName, image.PixelWidth, image.PixelHeight);
            items.Insert(0, item);
            TrimAndPersist();
            return item;
        }
        catch (IOException)
        {
            return null;
        }
    }

    public DropZoneItem? AddText(string rawText)
    {
        string trimmed = rawText.Trim();
        if (trimmed.Length == 0) return null;
        string limited = trimmed.Length > 100_000 ? trimmed[..100_000] : trimmed;
        string firstLine = limited.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries).FirstOrDefault()?.Trim() ?? "文本片段";
        string title = firstLine.Length > 28 ? firstLine[..28] + "…" : firstLine;
        var item = new DropZoneItem(Guid.NewGuid(), "text", title, $"纯文本 · {limited.Length} 字", DateTime.Now, null, Text: limited);
        items.Insert(0, item);
        TrimAndPersist();
        return item;
    }

    public void Remove(Guid id)
    {
        int idx = items.FindIndex(i => i.Id == id);
        if (idx < 0) return;
        var removed = items[idx];
        items.RemoveAt(idx);
        thumbCache.Remove(id);
        CleanupCachedAsset(removed);
        Persist();
        Changed?.Invoke();
    }

    public void Clear()
    {
        foreach (var item in items) CleanupCachedAsset(item);
        items.Clear();
        thumbCache.Clear();
        Persist();
        Changed?.Invoke();
    }

    public BitmapSource? LoadImage(DropZoneItem item)
    {
        try
        {
            if (item.Kind == "image" && item.PathOrCacheName is { } name)
            {
                string full = Path.Combine(cacheFolder, name);
                return File.Exists(full) ? Images.Read(full) : null;
            }
            if (item.Kind == "file" && item.IsImage && item.PathOrCacheName is { } path && File.Exists(path))
            {
                return Images.Read(path);
            }
        }
        catch (IOException) { }
        catch (NotSupportedException) { }
        return null;
    }

    public BitmapSource? Thumbnail(DropZoneItem item, int decodeWidth = 180)
    {
        if (thumbCache.TryGetValue(item.Id, out var cached)) return cached;
        string? fullPath = item.Kind == "image" && item.PathOrCacheName is { } name
            ? Path.Combine(cacheFolder, name)
            : (item.Kind == "file" && item.IsImage ? item.PathOrCacheName : null);
        if (string.IsNullOrEmpty(fullPath) || !File.Exists(fullPath)) return null;
        try
        {
            var bmp = new BitmapImage();
            bmp.BeginInit();
            bmp.CacheOption = BitmapCacheOption.OnLoad;
            bmp.DecodePixelWidth = decodeWidth;
            bmp.UriSource = new Uri(fullPath, UriKind.Absolute);
            bmp.EndInit();
            bmp.Freeze();
            thumbCache[item.Id] = bmp;
            return bmp;
        }
        catch
        {
            return null;
        }
    }

    public List<string> PrepareDragFiles(IEnumerable<DropZoneItem> targets)
    {
        Directory.CreateDirectory(dragExportFolder);
        var result = new List<string>();
        var used = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        string UniqueName(string raw)
        {
            string clean = string.Concat(raw.Select(c => Path.GetInvalidFileNameChars().Contains(c) ? '_' : c));
            if (string.IsNullOrWhiteSpace(clean)) clean = "TapSnap_Item";
            if (used.Add(clean)) return clean;
            string stem = Path.GetFileNameWithoutExtension(clean);
            string ext = Path.GetExtension(clean);
            int n = 2;
            while (true)
            {
                string cand = $"{stem}_{n}{ext}";
                if (used.Add(cand)) return cand;
                n++;
            }
        }

        foreach (var item in targets)
        {
            try
            {
                if (item.Kind == "file" && item.PathOrCacheName is { } path && (File.Exists(path) || Directory.Exists(path)))
                {
                    result.Add(path);
                }
                else if (item.Kind == "image" && item.PathOrCacheName is { } name)
                {
                    string src = Path.Combine(cacheFolder, name);
                    if (!File.Exists(src)) continue;
                    string fileName = UniqueName(item.Title.EndsWith(".png", StringComparison.OrdinalIgnoreCase) ? item.Title : item.Title + ".png");
                    string dst = Path.Combine(dragExportFolder, fileName);
                    File.Copy(src, dst, overwrite: true);
                    result.Add(dst);
                }
                else if (item.Kind == "text" && item.Text is { } text)
                {
                    string fileName = UniqueName(item.Title + ".txt");
                    string dst = Path.Combine(dragExportFolder, fileName);
                    File.WriteAllText(dst, text);
                    result.Add(dst);
                }
            }
            catch (IOException) { }
        }
        return result;
    }

    public (DropZoneItem Item, BitmapSource Image)? StitchImages()
    {
        var imgs = items.Select(LoadImage).OfType<BitmapSource>().ToList();
        if (imgs.Count < 2) return null;

        int targetW = imgs.Max(i => i.PixelWidth);
        if (targetW <= 0) return null;

        var heights = new List<int>(imgs.Count);
        int totalH = 0;
        foreach (var img in imgs)
        {
            double ratio = (double)targetW / Math.Max(1, img.PixelWidth);
            int h = Math.Max(1, (int)Math.Round(img.PixelHeight * ratio));
            heights.Add(h);
            totalH += h;
        }
        if (totalH <= 0 || totalH > 24_000) return null;

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            double y = 0;
            for (int i = 0; i < imgs.Count; i++)
            {
                dc.DrawImage(imgs[i], new Rect(0, y, targetW, heights[i]));
                y += heights[i];
            }
        }
        var rtb = new RenderTargetBitmap(targetW, totalH, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();

        var item = AddImage(rtb, $"TapSnap_拼合长图_{imgs.Count}张_{DateTime.Now:yyyyMMdd_HHmmss}.png");
        return item is null ? null : (item, rtb);
    }

    public DropZoneItem? ArchiveAsZip()
    {
        if (items.Count == 0) return null;
        var files = PrepareDragFiles(items);
        if (files.Count == 0) return null;

        string staging = Path.Combine(Path.GetTempPath(), $"TapSnap-ZipStage-{Guid.NewGuid():N}");
        try
        {
            Directory.CreateDirectory(staging);
            Directory.CreateDirectory(cacheFolder);
            var used = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (string path in files)
            {
                if (!File.Exists(path)) continue;
                string name = Path.GetFileName(path);
                int idx = 2;
                while (!used.Add(name))
                {
                    name = $"{Path.GetFileNameWithoutExtension(path)}_{idx++}{Path.GetExtension(path)}";
                }
                File.Copy(path, Path.Combine(staging, name), overwrite: true);
            }
            string zipName = $"TapSnap_素材包_{items.Count}项_{DateTime.Now:yyyyMMdd_HHmmss}.zip";
            string zipPath = Path.Combine(cacheFolder, zipName);
            if (File.Exists(zipPath)) File.Delete(zipPath);
            ZipFile.CreateFromDirectory(staging, zipPath, CompressionLevel.Optimal, includeBaseDirectory: false);

            var item = new DropZoneItem(Guid.NewGuid(), "file", zipName, $"ZIP 压缩包 · {FormatBytes(new FileInfo(zipPath).Length)}",
                DateTime.Now, zipPath);
            items.Insert(0, item);
            TrimAndPersist();
            return item;
        }
        catch (IOException)
        {
            return null;
        }
        finally
        {
            try { if (Directory.Exists(staging)) Directory.Delete(staging, true); } catch { }
        }
    }

    public bool CopyAllToClipboard()
    {
        if (items.Count == 0) return false;
        try
        {
            if (items.Count == 1)
            {
                var only = items[0];
                if (only.Kind == "text" && only.Text is { } text) { Clipboard.SetText(text); return true; }
                if (only.Kind == "image" && LoadImage(only) is { } img) { Images.Copy(img); return true; }
            }
            var files = PrepareDragFiles(items);
            if (files.Count == 0) return false;
            var sc = new StringCollection();
            foreach (string f in files) sc.Add(f);
            Clipboard.SetFileDropList(sc);
            return true;
        }
        catch (ExternalException) { return false; }
    }

    private void TrimAndPersist()
    {
        while (items.Count > MaxItems)
        {
            var victim = items[^1];
            items.RemoveAt(items.Count - 1);
            thumbCache.Remove(victim.Id);
            CleanupCachedAsset(victim);
        }
        Persist();
        Changed?.Invoke();
    }

    private void CleanupCachedAsset(DropZoneItem item)
    {
        try
        {
            if (item.Kind == "image" && item.PathOrCacheName is { } name)
            {
                string full = Path.Combine(cacheFolder, name);
                if (File.Exists(full)) File.Delete(full);
            }
            else if (item.Kind == "file" && item.PathOrCacheName is { } path &&
                     path.StartsWith(cacheFolder, StringComparison.OrdinalIgnoreCase) && File.Exists(path))
            {
                File.Delete(path);
            }
        }
        catch (IOException) { }
    }

    private void Persist()
    {
        try
        {
            Directory.CreateDirectory(folder);
            string index = Path.Combine(folder, "index.json");
            File.WriteAllText(index + ".tmp", JsonSerializer.Serialize(items));
            File.Move(index + ".tmp", index, overwrite: true);
        }
        catch (IOException) { }
    }

    private List<DropZoneItem> Load()
    {
        try
        {
            string index = Path.Combine(folder, "index.json");
            if (!File.Exists(index)) return [];
            var loaded = JsonSerializer.Deserialize<List<DropZoneItem>>(File.ReadAllText(index)) ?? [];
            return loaded.Where(i =>
                i.Kind == "text" && !string.IsNullOrEmpty(i.Text) ||
                i.Kind == "image" && !string.IsNullOrEmpty(i.PathOrCacheName) && File.Exists(Path.Combine(cacheFolder, i.PathOrCacheName)) ||
                i.Kind == "file" && !string.IsNullOrEmpty(i.PathOrCacheName) && (File.Exists(i.PathOrCacheName) || Directory.Exists(i.PathOrCacheName))
            ).Take(MaxItems).ToList();
        }
        catch { return []; }
    }

    private static string FormatBytes(long bytes)
    {
        if (bytes < 1024) return $"{Math.Max(0, bytes)} B";
        double kb = bytes / 1024.0;
        if (kb < 1024) return $"{kb:0} KB";
        return $"{kb / 1024.0:0.0} MB";
    }
}

/// 屏幕边缘常驻感应窗：拖文件靠近边缘自动滑出 Drop Zone。
internal sealed class DropZoneEdgeSensorWindow : Window
{
    private readonly Border bar;
    private readonly Action onReveal;
    private string edge;

    public DropZoneEdgeSensorWindow(string edge, bool dark, int itemCount, Action onReveal)
    {
        this.edge = DropGalleryCatalog.ResolveEdge(edge);
        this.onReveal = onReveal;

        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        AllowDrop = true;
        Width = 12;
        Height = 148;

        bar = new Border
        {
            Width = 5,
            Height = 52,
            CornerRadius = new CornerRadius(3),
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = this.edge == "right" ? HorizontalAlignment.Right : HorizontalAlignment.Left,
            Margin = new Thickness(2, 0, 2, 0),
            Cursor = Cursors.Hand
        };
        Content = new Grid { Background = new SolidColorBrush(Color.FromArgb(1, 0, 0, 0)), Children = { bar } };

        MouseLeftButtonDown += (_, _) => onReveal();
        DragEnter += (_, e) => { e.Effects = DragDropEffects.Copy; onReveal(); };
        SourceInitialized += (_, _) =>
        {
            Desktop.Exclude(this);
            Reposition();
        };
        UpdateAppearance(this.edge, dark, itemCount);
    }

    public void UpdateAppearance(string nextEdge, bool dark, int itemCount)
    {
        edge = DropGalleryCatalog.ResolveEdge(nextEdge);
        bar.HorizontalAlignment = edge == "right" ? HorizontalAlignment.Right : HorizontalAlignment.Left;
        bar.Height = itemCount > 0 ? 64 : 44;
        bar.Background = itemCount > 0
            ? SnapTheme.Brush(0x0a84ff)
            : new SolidColorBrush(dark ? Color.FromArgb(75, 255, 255, 255) : Color.FromArgb(55, 15, 23, 42));
        if (IsLoaded) Reposition();
    }

    public void Reposition()
    {
        var area = System.Windows.Forms.Screen.PrimaryScreen?.WorkingArea ?? Desktop.CursorMonitor;
        double scale = Math.Max(1.0, Desktop.ScaleForMonitor(area));
        int wPx = (int)Math.Round(Width * scale);
        int hPx = (int)Math.Round(Height * scale);
        int x = edge == "right" ? area.Right - wPx : area.Left;
        int y = area.Top + (area.Height - hPx) / 2;
        Desktop.Place(this, new DrawingRect(x, y, wPx, hPx));
    }
}

/// TapSnap Drop Zone 临时暂存空间窗口（贴边暂存架液态磁吸滑出 + Dropover 悬浮舱水滴膨胀与扇形展开）。
internal sealed class DropZoneWindow : Window
{
    private readonly DropZoneStore store;
    private readonly Settings settings;
    private readonly SnapPalette palette;
    private readonly Action<BitmapSource, DrawingRect?> pinImageAt;
    private readonly Action<BitmapSource> copyImageSilently;
    private readonly Action<string> notify;

    private readonly Border shell;
    private readonly TextBlock titleText = new() { FontSize = 13, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock countText = new() { FontSize = 11, FontWeight = FontWeights.SemiBold, VerticalAlignment = VerticalAlignment.Center };
    private readonly Button expandPodBtn;
    private readonly Button modeBtn;
    private readonly Grid bodyHost = new();
    private readonly Border footerBar;
    private readonly TextBlock dragAllLabel = new() { FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White };
    private readonly Border dragAllPill;
    private readonly ContextMenu actionsMenu = new();

    private bool podExpanded;
    private Point dragDownPoint;
    private bool dragStarted;

    public DropZoneWindow(
        DropZoneStore store,
        Settings settings,
        Action<BitmapSource, DrawingRect?> pinImageAt,
        Action<BitmapSource> copyImageSilently,
        Action<string> notify)
    {
        this.store = store;
        this.settings = settings;
        this.pinImageAt = pinImageAt;
        this.copyImageSilently = copyImageSilently;
        this.notify = notify;
        palette = SnapPalette.For(settings.DarkTheme);

        Title = "Drop Zone 暂存空间";
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        AllowDrop = true;
        WindowStartupLocation = WindowStartupLocation.Manual;
        Foreground = palette.Foreground;

        // 顶部栏
        var header = new DockPanel { LastChildFill = true, Margin = new Thickness(14, 11, 12, 10) };

        var closeBtn = CircleIconButton("›", "贴边收起 (Esc)", CloseAnimated);
        modeBtn = CircleIconButton("◫", "切换形态（贴边暂存架 / Dropover 悬浮舱）", ToggleMode);
        expandPodBtn = CircleIconButton("≡", "展开 / 收起叠放列表", () => { podExpanded = !podExpanded; RebuildBody(); });

        DockPanel.SetDock(closeBtn, Dock.Right);
        DockPanel.SetDock(modeBtn, Dock.Right);
        DockPanel.SetDock(expandPodBtn, Dock.Right);
        header.Children.Add(closeBtn);
        header.Children.Add(modeBtn);
        header.Children.Add(expandPodBtn);

        var titleGroup = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        titleGroup.Children.Add(titleText);
        countText.Foreground = palette.Accent;
        titleGroup.Children.Add(new Border
        {
            Margin = new Thickness(7, 0, 0, 0),
            Padding = new Thickness(7, 1.5, 7, 1.5),
            CornerRadius = new CornerRadius(9),
            Background = new SolidColorBrush(Color.FromArgb(36, 10, 132, 255)),
            Child = countText
        });
        titleGroup.MouseLeftButtonDown += (_, e) =>
        {
            if (e.ChangedButton == MouseButton.Left && DropZoneCatalog.ResolveMode(settings.DropZoneMode) == DropZoneCatalog.ModeFloatingPod)
                DragMove();
        };
        header.Children.Add(titleGroup);

        // 底部紧凑操作栏（空态自动隐藏）
        var stitchItem = new MenuItem { Header = "合并为长图" };
        stitchItem.Click += (_, _) => PerformStitch();
        var zipItem = new MenuItem { Header = "打包成 ZIP" };
        zipItem.Click += (_, _) => PerformZip();
        var copyAllItem = new MenuItem { Header = "复制全部文件" };
        copyAllItem.Click += (_, _) => PerformCopyAll();
        actionsMenu.Items.Add(stitchItem);
        actionsMenu.Items.Add(zipItem);
        actionsMenu.Items.Add(new Separator());
        actionsMenu.Items.Add(copyAllItem);

        var footerDock = new DockPanel { LastChildFill = true };
        var clearBtn = CircleIconButton("🗑", "清空暂存空间", () => { store.Clear(); podExpanded = false; notify("已清空暂存空间"); }, 32);
        var moreBtn = CircleIconButton("✦", "快捷处理（合并长图 / 打包 ZIP / 复制全部）", () =>
        {
            actionsMenu.PlacementTarget = footerBar;
            actionsMenu.IsOpen = true;
        }, 32);
        DockPanel.SetDock(clearBtn, Dock.Right);
        DockPanel.SetDock(moreBtn, Dock.Right);
        footerDock.Children.Add(clearBtn);
        footerDock.Children.Add(moreBtn);

        dragAllPill = new Border
        {
            Height = 32,
            CornerRadius = new CornerRadius(16),
            Background = palette.Accent,
            Margin = new Thickness(0, 0, 8, 0),
            Cursor = Cursors.Hand,
            Child = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                Children = { dragAllLabel }
            }
        };
        AttachDragSource(dragAllPill, () => store.Items.ToList(), onClick: PerformCopyAll);
        footerDock.Children.Add(dragAllPill);

        footerBar = new Border
        {
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(0, 1, 0, 0),
            Padding = new Thickness(12, 9, 12, 11),
            Child = footerDock
        };

        var rootDock = new DockPanel { LastChildFill = true };
        var topBorder = new Border { BorderBrush = palette.Border, BorderThickness = new Thickness(0, 0, 0, 1), Child = header };
        DockPanel.SetDock(topBorder, Dock.Top);
        DockPanel.SetDock(footerBar, Dock.Bottom);
        rootDock.Children.Add(topBorder);
        rootDock.Children.Add(footerBar);
        rootDock.Children.Add(bodyHost);

        shell = new Border
        {
            Margin = new Thickness(10),
            CornerRadius = new CornerRadius(22),
            Background = palette.Panel,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            RenderTransformOrigin = new Point(0.5, 0.5),
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = 26,
                ShadowDepth = 8,
                Direction = 270,
                Opacity = settings.DarkTheme ? 0.55 : 0.22
            },
            Child = rootDock
        };
        Content = shell;

        DragEnter += OnExternalDragEnter;
        DragOver += (_, e) => { e.Effects = DragDropEffects.Copy; e.Handled = true; };
        DragLeave += (_, _) => shell.BorderBrush = palette.Border;
        Drop += OnExternalDrop;
        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape || (e.Key == Key.W && Keyboard.Modifiers == ModifierKeys.Control))
            {
                e.Handled = true;
                CloseAnimated();
            }
        };

        store.Changed += OnStoreChanged;
        Closed += (_, _) => store.Changed -= OnStoreChanged;
        SourceInitialized += (_, _) =>
        {
            Desktop.Exclude(this);
            ApplyModeLayout();
        };
        Loaded += (_, _) => PlayEntranceAnimation();

        ApplyModeLayout();
        RebuildBody();
    }

    public void SyncPreferences()
    {
        ApplyModeLayout();
        RebuildBody();
        PlayEntranceAnimation();
    }

    private void OnStoreChanged() => Dispatcher.BeginInvoke(RebuildBody);

    private void ToggleMode()
    {
        string next = DropZoneCatalog.ResolveMode(settings.DropZoneMode) == DropZoneCatalog.ModeEdgeShelf
            ? DropZoneCatalog.ModeFloatingPod
            : DropZoneCatalog.ModeEdgeShelf;
        settings.DropZoneMode = next;
        settings.Save();
        podExpanded = false;
        ApplyModeLayout();
        RebuildBody();
        PlayEntranceAnimation();
    }

    private void ApplyModeLayout()
    {
        bool isPod = DropZoneCatalog.ResolveMode(settings.DropZoneMode) == DropZoneCatalog.ModeFloatingPod;
        Width = isPod ? 298 : 308;
        Height = isPod ? 416 : 488;
        shell.CornerRadius = new CornerRadius(isPod ? 24 : 20);
        titleText.Text = isPod ? "Dropover 悬浮舱" : "Drop Zone 暂存架";

        string edge = DropGalleryCatalog.ResolveEdge(settings.DropZoneEdge);
        var area = System.Windows.Forms.Screen.FromPoint(Desktop.Cursor).WorkingArea;
        double scale = Math.Max(1.0, Desktop.ScaleForMonitor(area));
        int wPx = (int)Math.Round(Width * scale);
        int hPx = (int)Math.Round(Height * scale);
        int margin = (int)Math.Round((isPod ? 26 : 8) * scale);
        int x = edge == "right" ? area.Right - wPx - margin : area.Left + margin;
        int y = area.Top + (area.Height - hPx) / 2;
        Desktop.Place(this, new DrawingRect(x, y, wPx, hPx));
    }

    /// 方案 1（贴边暂存架：液态磁吸滑出）与 方案 2（Dropover 悬浮舱：灵动岛水滴膨胀）。
    private void PlayEntranceAnimation()
    {
        bool isPod = DropZoneCatalog.ResolveMode(settings.DropZoneMode) == DropZoneCatalog.ModeFloatingPod;
        string edge = DropGalleryCatalog.ResolveEdge(settings.DropZoneEdge);

        var fade = new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(180));
        shell.BeginAnimation(OpacityProperty, fade);

        if (isPod)
        {
            var scaleTf = new ScaleTransform(0.42, 0.42);
            shell.RenderTransformOrigin = new Point(0.5, 0.5);
            shell.RenderTransform = scaleTf;
            var ease = new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.28 };
            var anim = new DoubleAnimation(0.42, 1.0, TimeSpan.FromMilliseconds(400)) { EasingFunction = ease };
            scaleTf.BeginAnimation(ScaleTransform.ScaleXProperty, anim);
            scaleTf.BeginAnimation(ScaleTransform.ScaleYProperty, anim);
        }
        else
        {
            double startX = edge == "right" ? 76 : -76;
            var translate = new TranslateTransform(startX, 0);
            shell.RenderTransformOrigin = new Point(edge == "right" ? 1 : 0, 0.5);
            shell.RenderTransform = translate;
            var ease = new BackEase { EasingMode = EasingMode.EaseOut, Amplitude = 0.22 };
            var anim = new DoubleAnimation(startX, 0, TimeSpan.FromMilliseconds(360)) { EasingFunction = ease };
            translate.BeginAnimation(TranslateTransform.XProperty, anim);
        }
    }

    private void CloseAnimated()
    {
        var fade = new DoubleAnimation(1, 0, TimeSpan.FromMilliseconds(160));
        fade.Completed += (_, _) => Close();
        shell.BeginAnimation(OpacityProperty, fade);
    }

    private void RebuildBody()
    {
        bodyHost.Children.Clear();
        int count = store.Items.Count;
        bool isPod = DropZoneCatalog.ResolveMode(settings.DropZoneMode) == DropZoneCatalog.ModeFloatingPod;

        countText.Text = count.ToString();
        dragAllLabel.Text = $"整叠拖出 ({count}) ↗";
        footerBar.Visibility = count > 0 ? Visibility.Visible : Visibility.Collapsed;
        expandPodBtn.Visibility = (isPod && count > 0) ? Visibility.Visible : Visibility.Collapsed;

        if (count == 0)
        {
            podExpanded = false;
            var empty = new Border
            {
                Margin = new Thickness(12),
                CornerRadius = new CornerRadius(14),
                Background = palette.Sidebar,
                BorderBrush = palette.Border,
                BorderThickness = new Thickness(1),
                Child = new StackPanel
                {
                    VerticalAlignment = VerticalAlignment.Center,
                    HorizontalAlignment = HorizontalAlignment.Center,
                    Children =
                    {
                        new TextBlock { Text = "↓", FontSize = 24, HorizontalAlignment = HorizontalAlignment.Center, Foreground = palette.Muted },
                        new TextBlock { Text = "拖文件、图片或文字到这里", FontSize = 12.5, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 6, 0, 2), HorizontalAlignment = HorizontalAlignment.Center },
                        new TextBlock { Text = "本地文件仅存路径引用，不占磁盘空间", FontSize = 11, Foreground = palette.Muted, HorizontalAlignment = HorizontalAlignment.Center }
                    }
                }
            };
            bodyHost.Children.Add(empty);
            return;
        }

        if (isPod && !podExpanded)
        {
            var stackWrap = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
            var fan = new Grid { Width = 160, Height = 112, Cursor = Cursors.Hand };
            var top3 = store.Items.Take(3).ToList();
            for (int i = top3.Count - 1; i >= 0; i--)
            {
                double angle = i == 0 ? 0 : (i == 1 ? 8 : -9);
                double dx = i == 0 ? 0 : (i == 1 ? 10 : -10);
                double dy = i * 3;
                var card = new Border
                {
                    Width = 132,
                    Height = 88,
                    CornerRadius = new CornerRadius(12),
                    Background = palette.SettingsCard,
                    BorderBrush = Brushes.White,
                    BorderThickness = new Thickness(2),
                    ClipToBounds = true,
                    RenderTransformOrigin = new Point(0.5, 0.5),
                    RenderTransform = new TransformGroup
                    {
                        Children = { new RotateTransform(angle), new TranslateTransform(dx, dy) }
                    },
                    Child = store.Thumbnail(top3[i], 220) is { } bmp
                        ? new Image { Source = bmp, Stretch = Stretch.UniformToFill }
                        : new TextBlock { Text = top3[i].Title, FontSize = 11, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(8) }
                };
                fan.Children.Add(card);
            }
            AttachDragSource(fan, () => store.Items.ToList(), onClick: () => { podExpanded = true; RebuildBody(); });
            stackWrap.Children.Add(fan);

            var expandBtn = new Button
            {
                Content = $"展开查看全部 {count} 项 ▾",
                Margin = new Thickness(0, 12, 0, 0),
                Padding = new Thickness(12, 5, 12, 5),
                FontSize = 11.5,
                Cursor = Cursors.Hand,
                Foreground = palette.Foreground,
                Background = palette.Sidebar,
                BorderBrush = palette.Border,
                BorderThickness = new Thickness(1)
            };
            expandBtn.Click += (_, _) => { podExpanded = true; RebuildBody(); };
            stackWrap.Children.Add(expandBtn);
            bodyHost.Children.Add(stackWrap);
            return;
        }

        var rows = new StackPanel { Margin = new Thickness(10, 8, 10, 8) };
        if (isPod)
        {
            var topRow = new DockPanel { Margin = new Thickness(2, 0, 2, 6) };
            var foldBtn = new Button
            {
                Content = "收起叠放 ▴",
                FontSize = 11,
                Foreground = palette.Accent,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                Cursor = Cursors.Hand
            };
            foldBtn.Click += (_, _) => { podExpanded = false; RebuildBody(); };
            DockPanel.SetDock(foldBtn, Dock.Right);
            topRow.Children.Add(foldBtn);
            topRow.Children.Add(new TextBlock { Text = "点击预览 · 按住可单项拖出", FontSize = 10.5, Foreground = palette.Muted, VerticalAlignment = VerticalAlignment.Center });
            rows.Children.Add(topRow);
        }

        foreach (var item in store.Items)
        {
            rows.Children.Add(BuildItemRow(item));
        }

        bodyHost.Children.Add(new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = rows
        });
    }

    private Border BuildItemRow(DropZoneItem item)
    {
        var dock = new DockPanel { LastChildFill = true };
        var removeBtn = new Button
        {
            Content = "×",
            Width = 22,
            Height = 22,
            FontSize = 12,
            Foreground = palette.Muted,
            Background = Brushes.Transparent,
            BorderThickness = new Thickness(0),
            Cursor = Cursors.Hand,
            VerticalAlignment = VerticalAlignment.Center
        };
        removeBtn.Click += (_, e) => { e.Handled = true; store.Remove(item.Id); };
        DockPanel.SetDock(removeBtn, Dock.Right);
        dock.Children.Add(removeBtn);

        UIElement thumb = store.Thumbnail(item, 120) is { } bmp
            ? new Border
            {
                Width = 46,
                Height = 34,
                CornerRadius = new CornerRadius(7),
                ClipToBounds = true,
                Margin = new Thickness(0, 0, 9, 0),
                Child = new Image { Source = bmp, Stretch = Stretch.UniformToFill }
            }
            : new Border
            {
                Width = 46,
                Height = 34,
                CornerRadius = new CornerRadius(7),
                Background = palette.Sidebar,
                Margin = new Thickness(0, 0, 9, 0),
                Child = new TextBlock { Text = item.Kind == "text" ? "TXT" : "FILE", FontSize = 10, FontWeight = FontWeights.SemiBold, Foreground = palette.Muted, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center }
            };
        DockPanel.SetDock(thumb, Dock.Left);
        dock.Children.Add(thumb);

        var texts = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        texts.Children.Add(new TextBlock { Text = item.Title, FontSize = 12, FontWeight = FontWeights.Medium, TextTrimming = TextTrimming.CharacterEllipsis });
        texts.Children.Add(new TextBlock { Text = item.Subtitle, FontSize = 10.5, Foreground = palette.Muted, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 1, 0, 0) });
        dock.Children.Add(texts);

        var card = new Border
        {
            Margin = new Thickness(0, 0, 0, 7),
            Padding = new Thickness(8),
            CornerRadius = new CornerRadius(11),
            Background = palette.SettingsCard,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Cursor = Cursors.Hand,
            Child = dock
        };
        AttachDragSource(card, () => [item], onClick: () => ShowPreview(item));
        return card;
    }

    private void ShowPreview(DropZoneItem item)
    {
        var dialog = new Window
        {
            Title = item.Title,
            Width = 460,
            Height = 360,
            WindowStartupLocation = WindowStartupLocation.CenterScreen,
            Topmost = true
        };
        SnapTheme.StyleWindow(dialog);
        var dock = new DockPanel { Margin = new Thickness(14) };
        var bar = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 10, 0, 0) };
        if (item.Kind == "file" && item.PathOrCacheName is { } path && File.Exists(path))
        {
            bar.Children.Add(RecordingWindow.Button("在资源管理器中显示", () =>
            {
                try { Process.Start("explorer.exe", $"/select,\"{path}\""); } catch { }
            }));
        }
        else if (store.LoadImage(item) is { } img)
        {
            bar.Children.Add(RecordingWindow.Button("贴到桌面", () =>
            {
                dialog.Close();
                pinImageAt(img, null);
                copyImageSilently(img);
                notify("已贴图并复制到剪贴板");
            }));
        }
        DockPanel.SetDock(bar, Dock.Bottom);
        dock.Children.Add(bar);

        if (item.Kind == "text")
        {
            dock.Children.Add(new TextBox { Text = item.Text ?? "", IsReadOnly = true, TextWrapping = TextWrapping.Wrap, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });
        }
        else if (store.LoadImage(item) is { } previewImg)
        {
            dock.Children.Add(new Image { Source = previewImg, Stretch = Stretch.Uniform });
        }
        else
        {
            dock.Children.Add(new TextBlock { Text = $"{item.Title}\n{item.Subtitle}", VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center, TextAlignment = TextAlignment.Center });
        }
        dialog.Content = dock;
        dialog.Show();
    }

    private void AttachDragSource(UIElement element, Func<List<DropZoneItem>> itemsProvider, Action? onClick = null)
    {
        element.PreviewMouseLeftButtonDown += (_, e) =>
        {
            dragDownPoint = e.GetPosition(this);
            dragStarted = false;
        };
        element.PreviewMouseMove += (_, e) =>
        {
            if (e.LeftButton != MouseButtonState.Pressed || dragStarted) return;
            var cur = e.GetPosition(this);
            if (Math.Sqrt(Math.Pow(cur.X - dragDownPoint.X, 2) + Math.Pow(cur.Y - dragDownPoint.Y, 2)) < 6) return;
            var targets = itemsProvider();
            if (targets.Count == 0) return;
            var files = store.PrepareDragFiles(targets);
            if (files.Count == 0) return;

            dragStarted = true;
            try
            {
                var data = new DataObject();
                var sc = new StringCollection();
                foreach (string f in files) sc.Add(f);
                data.SetFileDropList(sc);
                if (targets.Count == 1 && store.LoadImage(targets[0]) is { } bmp)
                    data.SetData(DataFormats.Bitmap, bmp);

                var effect = DragDrop.DoDragDrop(element, data, DragDropEffects.Copy);
                if (effect != DragDropEffects.None)
                {
                    notify($"已拖出 {targets.Count} 项素材");
                }
                else if (targets.Count == 1 && store.LoadImage(targets[0]) is { } fallbackImg)
                {
                    var cursor = Desktop.Cursor;
                    double scale = Math.Max(1.0, Desktop.ScaleForMonitor(Desktop.CursorMonitor));
                    var selfRect = new DrawingRect((int)(Left * scale), (int)(Top * scale), (int)(ActualWidth * scale), (int)(ActualHeight * scale));
                    if (!selfRect.Contains(cursor))
                    {
                        pinImageAt(fallbackImg, null);
                        copyImageSilently(fallbackImg);
                        notify("已贴图并复制到剪贴板");
                    }
                }
            }
            catch (ExternalException) { }
            finally { dragStarted = false; }
        };
        element.PreviewMouseLeftButtonUp += (_, _) =>
        {
            if (!dragStarted) onClick?.Invoke();
            dragStarted = false;
        };
    }

    private void OnExternalDragEnter(object sender, DragEventArgs e)
    {
        if (e.Data.GetDataPresent(DataFormats.FileDrop) || e.Data.GetDataPresent(DataFormats.Bitmap) || e.Data.GetDataPresent(DataFormats.UnicodeText))
        {
            shell.BorderBrush = palette.Accent;
            e.Effects = DragDropEffects.Copy;
        }
        else
        {
            e.Effects = DragDropEffects.None;
        }
        e.Handled = true;
    }

    private void OnExternalDrop(object sender, DragEventArgs e)
    {
        shell.BorderBrush = palette.Border;
        if (e.Data.GetDataPresent(DataFormats.FileDrop) && e.Data.GetData(DataFormats.FileDrop) is string[] files && files.Length > 0)
        {
            int added = store.AddFiles(files);
            if (added > 0) notify($"已暂存 {added} 个文件");
        }
        else if (e.Data.GetDataPresent(DataFormats.Bitmap) && e.Data.GetData(DataFormats.Bitmap) is BitmapSource bmp)
        {
            if (store.AddImage(bmp) != null) notify("已暂存图片");
        }
        else if (e.Data.GetDataPresent(DataFormats.UnicodeText) && e.Data.GetData(DataFormats.UnicodeText) is string text)
        {
            if (store.AddText(text) != null) notify("已暂存文本");
        }
        e.Handled = true;
    }

    private void PerformStitch()
    {
        var result = store.StitchImages();
        if (result == null)
        {
            notify("合并长图需要暂存区里至少有 2 张图片");
            return;
        }
        copyImageSilently(result.Value.Image);
        notify("已合并长图并复制到剪贴板");
    }

    private void PerformZip()
    {
        if (store.ArchiveAsZip() == null)
        {
            notify("打包 ZIP 失败或暂存区为空");
            return;
        }
        notify("已打包为 ZIP，可直接拖走");
    }

    private void PerformCopyAll()
    {
        if (store.CopyAllToClipboard())
            notify($"已复制全部 {store.Items.Count} 项到剪贴板");
    }

    private Button CircleIconButton(string glyph, string tooltip, Action onClick, double size = 26)
    {
        var btn = new Button
        {
            Content = glyph,
            Width = size,
            Height = size,
            Margin = new Thickness(4, 0, 0, 0),
            FontSize = 12,
            Foreground = palette.Foreground,
            Background = palette.Sidebar,
            BorderBrush = palette.Border,
            BorderThickness = new Thickness(1),
            Cursor = Cursors.Hand,
            ToolTip = tooltip
        };
        btn.Click += (_, _) => onClick();
        return btn;
    }
}
