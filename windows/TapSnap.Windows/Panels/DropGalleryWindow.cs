using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using DrawingRect = System.Drawing.Rectangle;
using DrawingPoint = System.Drawing.Point;

namespace TapSnap.Windows;

internal static class DropGalleryCatalog
{
    public static readonly string[] Styles =
    [
        "扭绞天然麻绳",
        "徕卡编织伞绳",
        "双轨垂绳画廊",
        "相机编织宽挂带",
        "暗房电影胶片",
        "日光白胶片"
    ];

    public static readonly string[] Edges = ["屏幕右侧", "屏幕左侧"];
    public static readonly int[] MaxItemPresets = [4, 6, 8, 10, 12];

    public static string ResolveStyle(string? raw) =>
        raw is not null && Styles.Contains(raw) ? raw : Styles[0];

    public static string ResolveEdge(string? raw) =>
        string.Equals(raw, "left", StringComparison.OrdinalIgnoreCase) ? "left" : "right";

    public static int ResolveMaxItems(int raw) =>
        Math.Clamp(raw <= 0 ? 6 : raw, 3, 12);

    public static string EdgeToDisplay(string? edge) =>
        ResolveEdge(edge) == "left" ? "屏幕左侧" : "屏幕右侧";

    public static string DisplayToEdge(string? display) =>
        display == "屏幕左侧" ? "left" : "right";
}

internal sealed class DropGalleryWindow : Window
{
    private readonly ClipboardHistory history;
    private readonly Settings settings;
    private readonly DropGalleryCanvas canvas;
    private bool contextMenuOpen;

    public DropGalleryWindow(
        ClipboardHistory history,
        Settings settings,
        Action<BitmapSource> editImage,
        Action<BitmapSource, DrawingRect?> pinImageAt,
        Action<BitmapSource> recognizeImage,
        Action openHistory,
        Action startCapture,
        Action<string> notify,
        Action<BitmapSource>? addToDropZone = null)
    {
        this.history = history;
        this.settings = settings;

        Title = "侧边垂落画廊";
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        WindowStartupLocation = WindowStartupLocation.Manual;
        Width = 296;
        Height = 660;

        int initialMaxItems = DropGalleryCatalog.ResolveMaxItems(settings.GalleryMaxItems);
        canvas = new DropGalleryCanvas(
            history,
            DropGalleryCatalog.ResolveStyle(settings.GalleryStyle),
            DropGalleryCatalog.ResolveEdge(settings.GalleryEdge),
            initialMaxItems,
            settings.DarkTheme);

        canvas.OnCopy = entry =>
        {
            history.Activate(entry);
            notify("已复制到剪贴板");
            RetractAndClose();
        };
        canvas.OnDraggedCopy = () => notify("已拖动复制图片");
        canvas.OnAddToDropZone = image =>
        {
            addToDropZone?.Invoke(image);
        };
        canvas.OnToggleEntryPin = entry =>
        {
            bool willPin = !entry.Pinned;
            history.TogglePin(entry.Id);
            notify(willPin ? "已钉住此图（清空时保留）" : "已取消钉住");
        };
        bool confirmingDelete = false;
        canvas.ConfirmDeletePinned = () =>
        {
            confirmingDelete = true;
            try
            {
                return MessageBox.Show(this, "这张图片已钉住。确定从画廊和剪贴板历史中删除这张图片吗？",
                    "删除这张图片", MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) == MessageBoxResult.Yes;
            }
            finally { confirmingDelete = false; }
        };
        canvas.OnClearUnpinned = () =>
        {
            int removed = history.ClearUnpinnedImages();
            int kept = history.RecentImages().Count(e => e.Pinned);
            if (removed == 0 && kept > 0)
                notify($"全部 {kept} 张图片均已钉住，未清空");
            else if (kept > 0)
                notify($"已清空 {removed} 张未钉住图片，保留 {kept} 张已钉住图片");
            else if (removed > 0)
                notify($"已清空 {removed} 张图片");
        };
        canvas.OnPin = (image, screenPointPx) =>
        {
            DrawingRect? region = null;
            if (screenPointPx is { } pt)
            {
                double scale = Desktop.ScaleForMonitor(System.Windows.Forms.Screen.FromPoint(pt).Bounds);
                int w = Math.Max(64, image.PixelWidth);
                int h = Math.Max(64, image.PixelHeight);
                int maxW = (int)Math.Round(480 * scale);
                int maxH = (int)Math.Round(360 * scale);
                if (w > maxW || h > maxH)
                {
                    double ratio = Math.Min((double)maxW / w, (double)maxH / h);
                    w = Math.Max(64, (int)Math.Round(w * ratio));
                    h = Math.Max(64, (int)Math.Round(h * ratio));
                }
                region = new DrawingRect(pt.X - w / 2, pt.Y - h / 2, w, h);
            }
            pinImageAt(image, region);
            notify("已贴到桌面");
            if (screenPointPx is null) RetractAndClose();
            else if (Application.Current.Windows.OfType<PinWindow>().Any(pin => pin.IsActive)) Activate();
        };
        canvas.OnEdit = image =>
        {
            RetractAndClose();
            editImage(image);
        };
        canvas.OnRecognize = image =>
        {
            RetractAndClose();
            recognizeImage(image);
        };
        canvas.OnRetractRequest = RetractAndClose;
        canvas.OnRetractCompleted = () => Close();
        canvas.OnSelectStyle = chosen =>
        {
            settings.GalleryStyle = DropGalleryCatalog.ResolveStyle(chosen);
            settings.Save();
            canvas.UpdateStyle(settings.GalleryStyle, DropGalleryCatalog.ResolveEdge(settings.GalleryEdge), DropGalleryCatalog.ResolveMaxItems(settings.GalleryMaxItems));
            PlaceAtEdge(DropGalleryCatalog.ResolveEdge(settings.GalleryEdge));
        };
        canvas.OnPreviewMaxItems = count =>
        {
            PlaceAtEdge(DropGalleryCatalog.ResolveEdge(settings.GalleryEdge), count);
        };
        canvas.OnCommitMaxItems = count =>
        {
            int clamped = DropGalleryCatalog.ResolveMaxItems(count);
            settings.GalleryMaxItems = clamped;
            settings.Save();
            canvas.UpdateStyle(DropGalleryCatalog.ResolveStyle(settings.GalleryStyle), DropGalleryCatalog.ResolveEdge(settings.GalleryEdge), clamped);
            PlaceAtEdge(DropGalleryCatalog.ResolveEdge(settings.GalleryEdge), clamped);
            notify($"画廊已设为最多展示 {clamped} 张");
        };
        canvas.OnToggleEdge = () =>
        {
            string next = DropGalleryCatalog.ResolveEdge(settings.GalleryEdge) == "right" ? "left" : "right";
            settings.GalleryEdge = next;
            settings.Save();
            canvas.UpdateStyle(DropGalleryCatalog.ResolveStyle(settings.GalleryStyle), next, DropGalleryCatalog.ResolveMaxItems(settings.GalleryMaxItems));
            PlaceAtEdge(next);
        };
        canvas.OnOpenHistory = () =>
        {
            RetractAndClose();
            openHistory();
        };
        canvas.OnStartCapture = () =>
        {
            RetractAndClose();
            startCapture();
        };
        canvas.OnContextMenuStateChanged = open => contextMenuOpen = open;

        Content = canvas;

        PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.Escape || e.SystemKey == Key.Escape)
            {
                e.Handled = true;
                if (!canvas.CancelImageDrag()) RetractAndClose();
            }
        };
        // An OLE target can take focus during a drag. Do not reactivate over it.
        // In that case the next outside click will not raise Deactivated again.
        var outsideClick = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(40) };
        outsideClick.Tick += (_, _) =>
        {
            if (canvas.IsDraggingPin || canvas.IsDraggingHandle || contextMenuOpen || confirmingDelete) return;
            if (((GetAsyncKeyState(1) | GetAsyncKeyState(2)) & 0x8000) != 0 && !canvas.InsideGallery(Desktop.Cursor))
            {
                outsideClick.Stop();
                RetractAndClose();
            }
        };
        Activated += (_, _) => outsideClick.Stop();
        Deactivated += (_, _) =>
        {
            if (canvas.IsDraggingPin) outsideClick.Start();
            else if (!contextMenuOpen && !confirmingDelete && !canvas.IsDraggingHandle)
                RetractAndClose();
        };
        history.Changed += OnHistoryChanged;
        Closed += (_, _) =>
        {
            outsideClick.Stop();
            history.Changed -= OnHistoryChanged;
            canvas.Stop();
        };
        SourceInitialized += (_, _) =>
        {
            PlaceAtEdge(DropGalleryCatalog.ResolveEdge(settings.GalleryEdge));
            Desktop.Exclude(this);
            canvas.Expand();
        };
    }

    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int key);

    public bool IsRetracting => canvas.IsRetracting;

    public void Expand() => canvas.Expand();

    public void RetractAndClose() => canvas.Retract();

    public void SyncPreferences()
    {
        string style = DropGalleryCatalog.ResolveStyle(settings.GalleryStyle);
        string edge = DropGalleryCatalog.ResolveEdge(settings.GalleryEdge);
        int maxItems = DropGalleryCatalog.ResolveMaxItems(settings.GalleryMaxItems);
        canvas.UpdateStyle(style, edge, maxItems);
        PlaceAtEdge(edge, maxItems);
    }

    private void OnHistoryChanged() => canvas.RefreshEntries();

    private void PlaceAtEdge(string edge, int? overrideMaxItems = null)
    {
        var cursor = Desktop.Cursor;
        var monitor = Desktop.CursorMonitor;
        var area = System.Windows.Forms.Screen.FromPoint(cursor).WorkingArea;
        double scale = Desktop.ScaleForMonitor(monitor);
        int maxItems = DropGalleryCatalog.ResolveMaxItems(overrideMaxItems ?? settings.GalleryMaxItems);
        string style = DropGalleryCatalog.ResolveStyle(settings.GalleryStyle);
        bool isFilm = style is "暗房电影胶片" or "日光白胶片";
        double idealSpacing = isFilm ? 114.0 : 112.0;
        double desiredDip = 28.0 + maxItems * idealSpacing + 18.0 + 90.0;
        int widthPx = Math.Clamp((int)Math.Round(Width * scale), 200, Math.Max(200, area.Width));
        int heightPx = Math.Clamp((int)Math.Round(Math.Min(desiredDip * scale, area.Height - 12 * scale)), 300, Math.Max(300, area.Height));
        int x = edge == "left" ? area.Left : (area.Right - widthPx);
        int y = area.Top;
        Desktop.Place(this, new DrawingRect(x, y, widthPx, heightPx));
    }
}

internal sealed class DropGalleryCanvas : FrameworkElement
{
    private enum ActionKind { Copy, Pin, Edit, Ocr, Delete }
    private sealed record ActionHit(ActionKind Kind, ClipboardEntry Entry, Rect Rect);
    private sealed record SlotGeometry(
        int Index,
        ClipboardEntry Entry,
        Rect CardRect,
        Rect NailRect,
        Point Center,
        double RotationDeg,
        double Scale,
        List<ActionHit> ActionHits);

    private static readonly double[] OrganicTilts = [-2.5, 2.0, -1.7, 2.3, -1.6, 1.9];
    private static readonly double[] OrganicOffsetsX = [-3.0, 3.5, -2.5, 2.8, -2.0, 2.4];

    private readonly ClipboardHistory history;
    private readonly bool isDark;
    private readonly Typeface sansTypeface = new(new FontFamily("Segoe UI, Microsoft YaHei UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal);
    private readonly Typeface monoTypeface = new(new FontFamily("Consolas"), FontStyles.Normal, FontWeights.Bold, FontStretches.Normal);
    private readonly DispatcherTimer clearConfirmTimer = new() { Interval = TimeSpan.FromSeconds(3.0) };

    private string style;
    private string edge;
    private int maxItems;
    private List<ClipboardEntry> entries = [];
    private int scrollOffset;
    private int visibleCapacity = 6;
    private double lastCardSpacing = 112;

    // 垂直下落临界阻尼弹簧 + 卡片克制微晃动效
    private double dropProgress;
    private double dropVelocity;
    private double targetDrop;
    private bool isRetracting;

    private readonly double[] cardWobbleAngles = new double[16];
    private readonly double[] cardWobbleVels = new double[16];
    private readonly double[] hoverProgress = new double[16];
    private int? hoveredSlotIndex;
    private ActionKind? hoveredAction;
    private int? hoveredNailSlotIndex;
    private bool hoveredHandle;
    private bool hoveredToolbar;
    private double toolbarOpacity;
    private bool hoveredStylePill;
    private bool hoveredCountPill;
    private bool hoveredEdgePill;
    private bool hoveredClearPill;
    private bool hoveredEmptyButton;
    private bool confirmClearUnpinned;

    private readonly List<SlotGeometry> slots = [];
    private Rect handleRect;
    private Rect toolbarHoverRect;
    private Rect stylePillRect;
    private Rect countPillRect;
    private Rect edgePillRect;
    private Rect clearPillRect;
    private Rect emptyButtonRect;

    private bool isHandlePressed;
    private bool isDraggingHandle;
    private int handleDragStartScreenY;
    private int handleDragStartItems;

    private ClipboardEntry? dragEntry;
    private Guid? pressedDeleteId;
    private bool justDeleted;
    private Point dragStartPoint;
    private Point dragCurrentPoint;
    private bool isDraggingPin;

    private bool loopRunning;
    private long lastTick;

    public Action<ClipboardEntry>? OnCopy;
    public Action? OnDraggedCopy;
    public Action<BitmapSource>? OnAddToDropZone;
    public Action<ClipboardEntry>? OnToggleEntryPin;
    public Func<bool>? ConfirmDeletePinned;
    public Action? OnClearUnpinned;
    public Action<BitmapSource, System.Drawing.Point?>? OnPin;
    public Action<BitmapSource>? OnEdit;
    public Action<BitmapSource>? OnRecognize;
    public Action? OnRetractRequest;
    public Action? OnRetractCompleted;
    public Action<string>? OnSelectStyle;
    public Action<int>? OnPreviewMaxItems;
    public Action<int>? OnCommitMaxItems;
    public Action? OnToggleEdge;
    public Action? OnOpenHistory;
    public Action? OnStartCapture;
    public Action<bool>? OnContextMenuStateChanged;

    public bool IsRetracting => isRetracting;
    public bool IsDraggingPin => isDraggingPin;
    public bool IsDraggingHandle => isDraggingHandle;
    private bool ShowToolbar => !isRetracting && (hoveredHandle || hoveredToolbar || isHandlePressed || confirmClearUnpinned);

    public DropGalleryCanvas(ClipboardHistory history, string style, string edge, int maxItems, bool isDark)
    {
        this.history = history;
        this.style = style;
        this.edge = edge;
        this.maxItems = DropGalleryCatalog.ResolveMaxItems(maxItems);
        visibleCapacity = this.maxItems;
        this.isDark = isDark;
        Focusable = true;
        entries = history.RecentImages().ToList();
        clearConfirmTimer.Tick += (_, _) =>
        {
            ResetClearConfirm();
            EnsureLoop();
            InvalidateVisual();
        };
    }

    public void RefreshEntries()
    {
        if (pressedDeleteId != null) ReleaseMouseCapture();
        slots.Clear();
        entries = history.RecentImages().ToList();
        int maxOffset = Math.Max(0, entries.Count - visibleCapacity);
        scrollOffset = Math.Min(scrollOffset, maxOffset);
        if (entries.Count == 0)
            ResetClearConfirm();
        TriggerGentleSettle(5.5);
        EnsureLoop();
        InvalidateVisual();
    }

    public void UpdateStyle(string nextStyle, string nextEdge, int nextMaxItems)
    {
        int clamped = DropGalleryCatalog.ResolveMaxItems(nextMaxItems);
        bool changed = style != nextStyle || edge != nextEdge || maxItems != clamped;
        style = nextStyle;
        edge = nextEdge;
        maxItems = clamped;
        visibleCapacity = clamped;
        int maxOffset = Math.Max(0, entries.Count - visibleCapacity);
        scrollOffset = Math.Min(scrollOffset, maxOffset);
        if (changed)
        {
            TriggerGentleSettle(7.5);
            EnsureLoop();
            InvalidateVisual();
        }
    }

    private void ResetClearConfirm()
    {
        clearConfirmTimer.Stop();
        confirmClearUnpinned = false;
    }

    public void Expand()
    {
        isRetracting = false;
        targetDrop = 1.0;
        dropVelocity = Math.Max(dropVelocity, 2.8);
        TriggerGentleSettle(9.0);
        EnsureLoop();
    }

    public void Retract()
    {
        ResetClearConfirm();
        isRetracting = true;
        targetDrop = 0.0;
        dropVelocity = Math.Min(dropVelocity, -2.2);
        hoveredSlotIndex = null;
        hoveredAction = null;
        hoveredNailSlotIndex = null;
        EnsureLoop();
    }

    public void Stop()
    {
        ResetClearConfirm();
        StopLoop();
    }

    private void StopLoop()
    {
        if (!loopRunning) return;
        CompositionTarget.Rendering -= OnRendering;
        loopRunning = false;
    }

    private void EnsureLoop()
    {
        if (loopRunning) return;
        lastTick = Stopwatch.GetTimestamp();
        CompositionTarget.Rendering += OnRendering;
        loopRunning = true;
    }

    private void TriggerGentleSettle(double impulse)
    {
        for (int i = 0; i < cardWobbleVels.Length; i++)
        {
            double sign = i % 2 == 0 ? 1.0 : -1.0;
            double factor = 0.72 + (i % 6) * 0.09;
            cardWobbleVels[i] += sign * impulse * factor;
        }
    }

    private void OnRendering(object? sender, EventArgs e)
    {
        long now = Stopwatch.GetTimestamp();
        double dt = Math.Clamp((now - lastTick) / (double)Stopwatch.Frequency, 1.0 / 240.0, 1.0 / 24.0);
        lastTick = now;

        bool active = false;

        // 1. 纯垂直下落临界阻尼弹簧
        double kDrop = isRetracting ? 220.0 : 175.0;
        double dDrop = isRetracting ? 26.5 : 23.5;
        double fDrop = (targetDrop - dropProgress) * kDrop - dropVelocity * dDrop;
        dropVelocity += fDrop * dt;
        dropProgress += dropVelocity * dt;
        if (dropProgress < 0) { dropProgress = 0; dropVelocity = 0; }
        if (dropProgress > 1.025) { dropProgress = 1.025; dropVelocity *= 0.4; }

        if (Math.Abs(targetDrop - dropProgress) > 0.0015 || Math.Abs(dropVelocity) > 0.004)
        {
            active = true;
        }
        else
        {
            dropProgress = targetDrop;
            dropVelocity = 0;
            if (isRetracting && targetDrop == 0)
            {
                StopLoop();
                OnRetractCompleted?.Invoke();
                return;
            }
        }

        // 2. 照片轻柔克制的微晃动弹簧（上限 ±2.8°）
        const double kWobble = 34.0;
        const double dWobble = 5.6;
        for (int i = 0; i < cardWobbleAngles.Length; i++)
        {
            double f = -cardWobbleAngles[i] * kWobble - cardWobbleVels[i] * dWobble;
            cardWobbleVels[i] += f * dt;
            cardWobbleAngles[i] = Math.Clamp(cardWobbleAngles[i] + cardWobbleVels[i] * dt, -2.8, 2.8);
            if (Math.Abs(cardWobbleAngles[i]) > 0.015 || Math.Abs(cardWobbleVels[i]) > 0.04)
                active = true;
            else
            {
                cardWobbleAngles[i] = 0;
                cardWobbleVels[i] = 0;
            }
        }

        // 3. 悬停平滑探出插值
        for (int i = 0; i < hoverProgress.Length; i++)
        {
            double goal = (hoveredSlotIndex == i && !isDraggingPin) ? 1.0 : 0.0;
            double diff = goal - hoverProgress[i];
            if (Math.Abs(diff) > 0.004)
            {
                hoverProgress[i] += diff * Math.Min(1.0, dt * 15.0);
                active = true;
            }
            else hoverProgress[i] = goal;
        }

        double targetOpacity = ShowToolbar ? 1 : 0;
        toolbarOpacity += Math.Clamp(targetOpacity - toolbarOpacity, -dt * 7, dt * 7);
        if (toolbarOpacity != targetOpacity) active = true;

        InvalidateVisual();
        if (!active && !isDraggingPin)
            StopLoop();
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (isHandlePressed && e.LeftButton == MouseButtonState.Pressed)
        {
            double scale = Math.Max(1.0, Desktop.ScaleForMonitor(Desktop.CursorMonitor));
            double dyDip = (Desktop.Cursor.Y - handleDragStartScreenY) / scale;
            if (Math.Abs(dyDip) >= 6.0)
                isDraggingHandle = true;
            if (isDraggingHandle)
            {
                double step = Math.Max(46.0, lastCardSpacing * 0.72);
                int delta = (int)Math.Round(dyDip / step);
                int candidate = Math.Clamp(handleDragStartItems + delta, 3, 12);
                if (candidate != maxItems)
                {
                    maxItems = candidate;
                    visibleCapacity = candidate;
                    int maxOffset = Math.Max(0, entries.Count - visibleCapacity);
                    scrollOffset = Math.Min(scrollOffset, maxOffset);
                    OnPreviewMaxItems?.Invoke(candidate);
                    TriggerGentleSettle(delta > 0 ? 4.5 : -4.5);
                    EnsureLoop();
                }
                InvalidateVisual();
            }
            return;
        }
        var p = e.GetPosition(this);
        if (pressedDeleteId != null && (p - dragStartPoint).Length > SystemParameters.MinimumHorizontalDragDistance)
            ReleaseMouseCapture();
        if (dragEntry != null && e.LeftButton == MouseButtonState.Pressed)
        {
            dragCurrentPoint = p;
            double dx = p.X - dragStartPoint.X;
            double dy = p.Y - dragStartPoint.Y;
            double dist = Math.Sqrt(dx * dx + dy * dy);
            if (dist > 14)
            {
                // Once Alt starts a pin drag, releasing the key must not start a file transfer.
                if (isDraggingPin || Keyboard.Modifiers.HasFlag(ModifierKeys.Alt))
                {
                    isDraggingPin = true;
                    InvalidateVisual();
                    return;
                }

                var entry = dragEntry;
                dragEntry = null;
                isDraggingPin = true;
                if (IsMouseCaptured) ReleaseMouseCapture();
                InvalidateVisual();
                try { BeginNativeImageDrag(entry); }
                finally { isDraggingPin = false; InvalidateVisual(); }
            }
            return;
        }
        UpdateHover(p);
    }

    protected override void OnMouseLeave(MouseEventArgs e)
    {
        base.OnMouseLeave(e);
        if (isDraggingPin || isHandlePressed) return;
        hoveredSlotIndex = null;
        hoveredAction = null;
        hoveredNailSlotIndex = null;
        hoveredHandle = false;
        hoveredToolbar = false;
        hoveredStylePill = false;
        hoveredCountPill = false;
        hoveredEdgePill = false;
        hoveredClearPill = false;
        hoveredEmptyButton = false;
        ToolTip = null;
        EnsureLoop();
        InvalidateVisual();
    }

    private void UpdateHover(Point p)
    {
        int? prevSlot = hoveredSlotIndex;
        ActionKind? prevAction = hoveredAction;
        int? prevNail = hoveredNailSlotIndex;
        bool prevHandle = hoveredHandle;
        bool prevToolbar = hoveredToolbar;
        bool prevStyle = hoveredStylePill;
        bool prevCount = hoveredCountPill;
        bool prevEdge = hoveredEdgePill;
        bool prevClear = hoveredClearPill;
        bool prevEmpty = hoveredEmptyButton;

        hoveredSlotIndex = null;
        hoveredAction = null;
        hoveredNailSlotIndex = null;
        hoveredHandle = handleRect.Contains(p);
        hoveredToolbar = toolbarHoverRect.Contains(p);
        hoveredStylePill = stylePillRect.Contains(p);
        hoveredCountPill = countPillRect.Contains(p);
        hoveredEdgePill = edgePillRect.Contains(p);
        hoveredClearPill = clearPillRect.Contains(p);
        hoveredEmptyButton = emptyButtonRect.Contains(p);

        foreach (var slot in slots)
        {
            var expanded = slot.CardRect;
            expanded.Inflate(18, 8);
            if (expanded.Contains(p) || slot.ActionHits.Any(hit => hit.Rect.Contains(p)))
            {
                hoveredSlotIndex = slot.Index;
                if (slot.NailRect.Contains(p))
                {
                    hoveredNailSlotIndex = slot.Index;
                }
                else if (hoverProgress[slot.Index] >= 0.8 && dropProgress >= 0.99 && !isRetracting)
                {
                    foreach (var hit in slot.ActionHits)
                    {
                        if (hit.Rect.Contains(p))
                        {
                            hoveredAction = hit.Kind;
                            break;
                        }
                    }
                }
                break;
            }
        }

        Cursor = hoveredHandle
            ? Cursors.SizeNS
            : (hoveredSlotIndex != null || hoveredStylePill || hoveredCountPill || hoveredEdgePill || hoveredClearPill || hoveredEmptyButton)
                ? Cursors.Hand : Cursors.Arrow;

        if (prevSlot != hoveredSlotIndex)
        {
            if (hoveredSlotIndex is { } newly && newly < cardWobbleVels.Length)
                cardWobbleVels[newly] += (newly % 2 == 0 ? 3.2 : -3.2);
            EnsureLoop();
        }
        if (prevHandle != hoveredHandle || prevToolbar != hoveredToolbar) EnsureLoop();
        if (prevSlot != hoveredSlotIndex || prevAction != hoveredAction || prevNail != hoveredNailSlotIndex
            || prevHandle != hoveredHandle || prevToolbar != hoveredToolbar || prevStyle != hoveredStylePill || prevCount != hoveredCountPill
            || prevEdge != hoveredEdgePill || prevClear != hoveredClearPill || prevEmpty != hoveredEmptyButton)
        {
            ToolTip = hoveredStylePill ? (confirmClearUnpinned ? "取消" : $"切换样式 · 当前为{style}")
                : hoveredCountPill ? "切换展示张数，也可以上下拖动绳结"
                : hoveredEdgePill ? (edge == "right" ? "移到屏幕左侧" : "移到屏幕右侧")
                : hoveredClearPill ? "清空未钉住的图片，保留已钉住的图片"
                : hoveredHandle ? "上下拖动调整张数，单击收起"
                : hoveredAction == ActionKind.Delete ? "从画廊和剪贴板历史中删除这张图片"
                : hoveredSlotIndex != null && hoveredAction == null && hoveredNailSlotIndex == null
                    ? "拖到桌面贴图，拖到应用投放。按住 Alt 拖动可直接贴图" : null;
            InvalidateVisual();
        }
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonDown(e);
        if (isRetracting || (justDeleted && e.ClickCount > 1)) return;
        justDeleted = false;
        var p = e.GetPosition(this);
        UpdateHover(p);

        if (stylePillRect.Contains(p))
        {
            if (confirmClearUnpinned)
            {
                ResetClearConfirm();
                InvalidateVisual();
                return;
            }
            int idx = Array.IndexOf(DropGalleryCatalog.Styles, style);
            string next = DropGalleryCatalog.Styles[(idx + 1 + DropGalleryCatalog.Styles.Length) % DropGalleryCatalog.Styles.Length];
            OnSelectStyle?.Invoke(next);
            return;
        }
        if (countPillRect.Contains(p))
        {
            int next = DropGalleryCatalog.MaxItemPresets.FirstOrDefault(v => v > maxItems);
            if (next == 0) next = DropGalleryCatalog.MaxItemPresets[0];
            maxItems = next;
            visibleCapacity = next;
            OnCommitMaxItems?.Invoke(next);
            TriggerGentleSettle(6.0);
            EnsureLoop();
            InvalidateVisual();
            return;
        }
        if (edgePillRect.Contains(p))
        {
            OnToggleEdge?.Invoke();
            return;
        }
        if (clearPillRect.Contains(p) && entries.Count > 0)
        {
            if (e.ClickCount > 1) return;
            if (confirmClearUnpinned)
            {
                ResetClearConfirm();
                OnClearUnpinned?.Invoke();
            }
            else
            {
                confirmClearUnpinned = true;
                clearConfirmTimer.Stop();
                clearConfirmTimer.Start();
            }
            InvalidateVisual();
            return;
        }
        if (handleRect.Contains(p))
        {
            isHandlePressed = true;
            isDraggingHandle = false;
            handleDragStartScreenY = Desktop.Cursor.Y;
            handleDragStartItems = maxItems;
            CaptureMouse();
            return;
        }
        if (entries.Count == 0 && emptyButtonRect.Contains(p))
        {
            OnStartCapture?.Invoke();
            return;
        }

        foreach (var slot in slots)
        {
            if (slot.NailRect.Contains(p))
            {
                OnToggleEntryPin?.Invoke(slot.Entry);
                return;
            }
            foreach (var hit in slot.ActionHits)
            {
                if (hit.Rect.Contains(p))
                {
                    if (hoveredSlotIndex != slot.Index || hoveredAction != hit.Kind) return;
                    if (hit.Kind != ActionKind.Delete) PerformAction(hit.Kind, hit.Entry);
                    else if (e.ClickCount == 1 && CaptureMouse())
                    {
                        pressedDeleteId = hit.Entry.Id;
                        dragStartPoint = p;
                    }
                    return;
                }
            }
            if (slot.CardRect.Contains(p))
            {
                if (e.ClickCount >= 2)
                {
                    OnCopy?.Invoke(slot.Entry);
                    return;
                }
                dragEntry = slot.Entry;
                dragStartPoint = p;
                dragCurrentPoint = p;
                isDraggingPin = false;
                CaptureMouse();
                return;
            }
        }
    }

    internal bool CancelImageDrag()
    {
        if (dragEntry == null) return isDraggingPin;
        dragEntry = null;
        isDraggingPin = false;
        if (IsMouseCaptured) ReleaseMouseCapture();
        InvalidateVisual();
        return true;
    }

    protected override void OnLostMouseCapture(MouseEventArgs e)
    {
        base.OnLostMouseCapture(e);
        pressedDeleteId = null;
        if (isHandlePressed)
        {
            isHandlePressed = isDraggingHandle = false;
            UpdateHover(e.GetPosition(this));
            EnsureLoop();
        }
        if (dragEntry != null) CancelImageDrag();
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        base.OnMouseLeftButtonUp(e);
        if (pressedDeleteId is { } id)
        {
            UpdateHover(e.GetPosition(this));
            ReleaseMouseCapture();
            if (hoveredAction == ActionKind.Delete && slots.Any(s => s.Index == hoveredSlotIndex && s.Entry.Id == id))
                DeleteImage(id);
            return;
        }
        if (isHandlePressed)
        {
            bool dragged = isDraggingHandle;
            isHandlePressed = false;
            isDraggingHandle = false;
            if (IsMouseCaptured) ReleaseMouseCapture();
            InvalidateVisual();
            if (dragged)
            {
                OnCommitMaxItems?.Invoke(maxItems);
                UpdateHover(e.GetPosition(this));
                EnsureLoop();
            }
            else
                OnRetractRequest?.Invoke();
            return;
        }
        if (dragEntry == null) return;
        var entry = dragEntry;
        var cursor = Desktop.Cursor;
        dragEntry = null;
        if (IsMouseCaptured) ReleaseMouseCapture();
        try
        {
            if (isDraggingPin && !InsideGallery(cursor)) OnPin?.Invoke(history.Image(entry), cursor);
        }
        catch (IOException) { }
        finally { isDraggingPin = false; InvalidateVisual(); }
    }

    internal bool InsideGallery(DrawingPoint cursor)
    {
        if (IsRetracting || !IsVisible) return true;
        var local = PointFromScreen(new Point(cursor.X, cursor.Y));
        return local.X >= 0 && local.X < ActualWidth && local.Y >= 0 && local.Y <= toolbarHoverRect.Bottom;
    }

    internal static (DragAction Action, bool PinIfRejected) DropDecision(
        bool cancelled, bool insideGallery, bool alt, bool desktop) =>
        cancelled || insideGallery ? (DragAction.Cancel, false) :
        (alt || desktop ? DragAction.Cancel : DragAction.Drop, true);

    internal static bool IsDesktopRoot(string name) => name is "Progman" or "WorkerW";

    private static bool IsDesktopBackground(DrawingPoint cursor)
    {
        var root = GetAncestor(WindowFromPoint(cursor), 2); // GA_ROOT, not an Explorer folder's child list
        var name = new StringBuilder(64);
        if (root == IntPtr.Zero || GetClassName(root, name, name.Capacity) == 0 || !IsDesktopRoot(name.ToString()))
            return false;
        // Desktop shortcuts and folders share the desktop's list HWND.
        try
        {
            var item = AutomationElement.FromPoint(new Point(cursor.X, cursor.Y));
            var type = item?.Current.ControlType;
            return type == null || type == ControlType.Pane || type == ControlType.List || type == ControlType.Window;
        }
        catch (Exception error) when (error is ElementNotAvailableException or InvalidOperationException or ExternalException)
        {
            return true;
        }
    }

    [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(DrawingPoint point);
    [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr handle, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetClassName(IntPtr handle, StringBuilder name, int length);

    private void BeginNativeImageDrag(ClipboardEntry entry)
    {
        try
        {
            var image = history.Image(entry);
            string tempDir = Path.Combine(Path.GetTempPath(), "TapSnap-DragExports");
            Directory.CreateDirectory(tempDir);
            string fileName = $"TapSnap_{entry.Date:yyyyMMdd_HHmmss}_{Guid.NewGuid():N}.png";
            string tempPath = Path.Combine(tempDir, fileName);
            history.ExportDragImage(entry, tempPath);

            var data = new DataObject();
            var dropList = new StringCollection { tempPath };
            data.SetFileDropList(dropList);
            data.SetData(DataFormats.Bitmap, image);

            // Cancel before Explorer's Drop can materialize a file on the desktop.
            // Only an actual release outside the gallery allows fallback pinning.
            DrawingPoint? releasedAt = null;
            bool nativeDrop = false;
            void BeforeDrop(object sender, QueryContinueDragEventArgs e)
            {
                if (!e.EscapePressed && e.KeyStates.HasFlag(DragDropKeyStates.LeftMouseButton)) return;
                var cursor = Desktop.Cursor;
                bool cancelled = e.EscapePressed ||
                    (e.KeyStates & (DragDropKeyStates.RightMouseButton | DragDropKeyStates.MiddleMouseButton)) != 0;
                bool inside = InsideGallery(cursor);
                bool alt = e.KeyStates.HasFlag(DragDropKeyStates.AltKey);
                var decision = DropDecision(cancelled, inside, alt, !cancelled && !inside && !alt && IsDesktopBackground(cursor));
                releasedAt = decision.PinIfRejected ? cursor : null;
                nativeDrop = decision.Action == DragAction.Drop;
                e.Action = decision.Action;
                e.Handled = true;
            }
            QueryContinueDrag += BeforeDrop;
            DragDropEffects effect;
            try { effect = DragDrop.DoDragDrop(this, data, DragDropEffects.Copy); }
            finally
            {
                QueryContinueDrag -= BeforeDrop;
                // Some targets open the file after returning from Drop.
                _ = System.Threading.Tasks.Task.Delay(TimeSpan.FromSeconds(20)).ContinueWith(_ =>
                {
                    try { File.Delete(tempPath); }
                    catch (IOException) { }
                    catch (UnauthorizedAccessException) { }
                });
            }
            if (releasedAt is not { } pt) return;
            if (nativeDrop && effect != DragDropEffects.None) OnDraggedCopy?.Invoke();
            else OnPin?.Invoke(image, pt);
        }
        catch (IOException) { }
        catch (ExternalException) { }
    }

    protected override void OnMouseWheel(MouseWheelEventArgs e)
    {
        base.OnMouseWheel(e);
        if (entries.Count <= visibleCapacity) return;
        int maxOffset = Math.Max(0, entries.Count - visibleCapacity);
        int next = e.Delta < 0 ? Math.Min(maxOffset, scrollOffset + 1) : Math.Max(0, scrollOffset - 1);
        if (next != scrollOffset)
        {
            scrollOffset = next;
            TriggerGentleSettle(e.Delta < 0 ? 4.8 : -4.8);
            EnsureLoop();
            InvalidateVisual();
        }
    }

    protected override void OnMouseRightButtonUp(MouseButtonEventArgs e)
    {
        base.OnMouseRightButtonUp(e);
        var p = e.GetPosition(this);
        var menu = new ContextMenu();

        if (slots.FirstOrDefault(s => s.CardRect.Contains(p) || s.NailRect.Contains(p)) is { } hitSlot)
        {
            var targetEntry = hitSlot.Entry;
            var pinItem = new MenuItem { Header = targetEntry.Pinned ? "取消钉住此图" : "钉住此图（清空时保留）" };
            pinItem.Click += (_, _) => OnToggleEntryPin?.Invoke(targetEntry);
            menu.Items.Add(pinItem);
            var deleteItem = new MenuItem { Header = "删除这张图片" };
            deleteItem.Click += (_, _) => DeleteImage(targetEntry.Id);
            menu.Items.Add(deleteItem);
            menu.Items.Add(new Separator());
        }

        var header = new MenuItem { Header = "垂落画廊样式", IsEnabled = false };
        menu.Items.Add(header);
        foreach (string candidate in DropGalleryCatalog.Styles)
        {
            string chosen = candidate;
            var item = new MenuItem { Header = chosen, IsChecked = chosen == style };
            item.Click += (_, _) => OnSelectStyle?.Invoke(chosen);
            menu.Items.Add(item);
        }
        menu.Items.Add(new Separator());

        var countRoot = new MenuItem { Header = $"展示数量（当前 {maxItems} 张）" };
        foreach (int count in new[] { 3, 4, 6, 8, 10, 12 })
        {
            int chosenCount = count;
            var countItem = new MenuItem { Header = $"{chosenCount} 张", IsChecked = chosenCount == maxItems };
            countItem.Click += (_, _) =>
            {
                maxItems = chosenCount;
                visibleCapacity = chosenCount;
                OnCommitMaxItems?.Invoke(chosenCount);
            };
            countRoot.Items.Add(countItem);
        }
        menu.Items.Add(countRoot);

        var edgeItem = new MenuItem { Header = edge == "right" ? "切换到屏幕左侧" : "切换到屏幕右侧" };
        edgeItem.Click += (_, _) => OnToggleEdge?.Invoke();
        menu.Items.Add(edgeItem);

        if (entries.Count > 0)
        {
            var clearItem = new MenuItem { Header = "清空所有未钉住的图片" };
            clearItem.Click += (_, _) => { ResetClearConfirm(); OnClearUnpinned?.Invoke(); };
            menu.Items.Add(clearItem);
        }

        menu.Items.Add(new Separator());

        var historyItem = new MenuItem { Header = "打开完整剪贴板历史…" };
        historyItem.Click += (_, _) => OnOpenHistory?.Invoke();
        menu.Items.Add(historyItem);

        var closeItem = new MenuItem { Header = "收起画廊" };
        closeItem.Click += (_, _) => OnRetractRequest?.Invoke();
        menu.Items.Add(closeItem);

        menu.Opened += (_, _) => OnContextMenuStateChanged?.Invoke(true);
        menu.Closed += (_, _) => OnContextMenuStateChanged?.Invoke(false);
        menu.PlacementTarget = this;
        menu.IsOpen = true;
    }

    internal void DeleteImage(Guid id)
    {
        var entry = history.Entries.FirstOrDefault(e => e.Id == id && e.ImagePath != null);
        if (entry == null || (entry.Pinned && ConfirmDeletePinned?.Invoke() != true)) return;
        ResetClearConfirm();
        justDeleted = true;
        hoveredSlotIndex = hoveredNailSlotIndex = null;
        hoveredAction = null;
        Array.Clear(hoverProgress);
        history.Remove(id);
    }

    private void PerformAction(ActionKind kind, ClipboardEntry entry)
    {
        if (kind == ActionKind.Copy) { OnCopy?.Invoke(entry); return; }
        BitmapSource image;
        try { image = history.Image(entry); }
        catch (IOException) { return; }
        switch (kind)
        {
            case ActionKind.Pin: OnPin?.Invoke(image, null); break;
            case ActionKind.Edit: OnEdit?.Invoke(image); break;
            case ActionKind.Ocr: OnRecognize?.Invoke(image); break;
        }
    }

    // MARK: - WPF 矢量拟真绘制

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        if (dropProgress <= 0.005 || ActualWidth <= 0 || ActualHeight <= 0) return;

        double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
        // 高度不足时滚动查看剩余图片，末张卡片不能盖住绳结和工具栏。
        int fitting = Math.Max(1, (int)((ActualHeight - 28 - 18 - 90) / 54));
        visibleCapacity = Math.Min(maxItems, fitting);
        scrollOffset = Math.Min(scrollOffset, Math.Max(0, entries.Count - visibleCapacity));

        var visibleSlice = entries.Skip(scrollOffset).Take(visibleCapacity).ToList();
        int count = isDraggingHandle ? Math.Max(visibleCapacity, visibleSlice.Count) : Math.Max(1, visibleSlice.Count);
        bool isFilm = style is "暗房电影胶片" or "日光白胶片";
        double idealSpacing = isFilm ? 114.0 : 112.0;
        const double topPad = 28.0;
        const double bottomReserve = 90.0;
        double availableCardsH = Math.Max(140.0, ActualHeight - topPad - bottomReserve - 18.0);
        int layoutSlots = isDraggingHandle ? visibleCapacity : Math.Max(1, visibleSlice.Count);
        double spacing = Math.Min(idealSpacing, Math.Max(54.0, availableCardsH / layoutSlots));
        lastCardSpacing = spacing;
        double ratio = Math.Min(1.0, spacing / idealSpacing);
        double baseCardW = Math.Max(112.0, (isFilm ? 132.0 : 148.0) * (0.76 + 0.24 * ratio));
        double baseCardH = Math.Max(44.0, (isFilm ? 86.0 : 92.0) * ratio);
        double fullLength = Math.Min(ActualHeight - bottomReserve, topPad + count * spacing + 18.0);
        double currentLength = fullLength * dropProgress;
        double cx = edge == "right" ? (ActualWidth - 102) : 102;

        // 1. 顶部锚点槽口
        dc.DrawRoundedRectangle(
            new SolidColorBrush(Color.FromArgb(235, 42, 46, 54)),
            new Pen(new SolidColorBrush(Color.FromArgb(62, 255, 255, 255)), 0.8),
            new Rect(cx - 22, 0, 44, 6), 3, 3);

        // 2. 挂绳 / 宽挂带 / 胶片底材
        switch (style)
        {
            case "暗房电影胶片": DrawCinemaFilmStrip(dc, cx, currentLength, isLight: false); break;
            case "日光白胶片": DrawCinemaFilmStrip(dc, cx, currentLength, isLight: true); break;
            case "扭绞天然麻绳": DrawTwistedHempRope(dc, cx, currentLength); break;
            case "徕卡编织伞绳": DrawLeicaParacord(dc, cx, currentLength); break;
            case "双轨垂绳画廊": DrawTwinCords(dc, cx, currentLength); break;
            case "相机编织宽挂带": DrawWovenCameraStrap(dc, cx, currentLength); break;
        }

        // 3. 悬挂卡片或空态
        slots.Clear();
        emptyButtonRect = Rect.Empty;

        if (visibleSlice.Count == 0)
        {
            DrawEmptyCard(dc, cx, currentLength, dpi);
        }
        else
        {
            for (int idx = 0; idx < visibleSlice.Count; idx++)
            {
                var entry = visibleSlice[idx];
                double targetY = topPad + idx * spacing + spacing * 0.46;
                double cardY = targetY * dropProgress - (1.0 - dropProgress) * 32;
                double alpha = Math.Clamp((dropProgress - idx * 0.03) * 1.4, 0, 1);
                double hover = idx < hoverProgress.Length ? hoverProgress[idx] : 0;

                double baseTilt = style switch
                {
                    "暗房电影胶片" or "日光白胶片" => 0,
                    "双轨垂绳画廊" => OrganicTilts[idx % OrganicTilts.Length] * 0.45,
                    _ => OrganicTilts[idx % OrganicTilts.Length]
                };
                double baseOffsetX = isFilm || style == "双轨垂绳画廊" ? 0 : OrganicOffsetsX[idx % OrganicOffsetsX.Length];

                double rawWobble = idx < cardWobbleAngles.Length ? cardWobbleAngles[idx] : 0;
                double wobble = rawWobble * (isFilm ? 0.22 : 1.0);
                double rotation = (baseTilt + wobble) * (1.0 - hover);
                double peekDir = edge == "right" ? -1.0 : 1.0;
                double centerX = cx + baseOffsetX * (1.0 - hover) + peekDir * (16.0 * hover);
                double scale = 1.0 + 0.09 * hover;

                double cardW = baseCardW * scale;
                double cardH = baseCardH * scale;
                var cardRect = new Rect(centerX - cardW / 2, cardY - cardH / 2, cardW, cardH);
                var nailRect = new Rect(cardRect.Right - 24, cardRect.Top + 2, 22, Math.Min(22, cardH - 27));

                var actionHits = hover > 0.25 ? ComputeActionHits(entry, cardRect, ActualWidth) : [];
                var geom = new SlotGeometry(idx, entry, cardRect, nailRect, new Point(centerX, cardY), rotation, scale, actionHits);
                slots.Add(geom);

                DrawPhotoSlot(dc, geom, scrollOffset + idx + 1, alpha, hover, dpi);
            }
        }

        // 4. 底部尾扣 / 绳结与画廊工具栏
        DrawBottomHandleAndControls(dc, cx, currentLength, dpi);

        // 5. 拖出贴图预览
        if (isDraggingPin && dragEntry != null)
        {
            try
            {
                var thumb = history.Thumbnail(dragEntry, 200);
                DrawDragGhost(dc, thumb, dragCurrentPoint);
            }
            catch (IOException) { }
        }
    }

    private void DrawTwistedHempRope(DrawingContext dc, double cx, double length)
    {
        if (length <= 4) return;
        const double ropeW = 9.2;
        double half = ropeW / 2;
        var rect = new Rect(cx - half, 0, ropeW, length);

        // 投影
        dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(72, 0, 0, 0)), null, new Rect(cx - half + 2, 2, ropeW, length));

        // 3D 圆柱渐变
        var grad = new LinearGradientBrush(
            new GradientStopCollection
            {
                new(Color.FromRgb(86, 64, 38), 0.0),
                new(Color.FromRgb(184, 150, 107), 0.25),
                new(Color.FromRgb(222, 194, 153), 0.45),
                new(Color.FromRgb(161, 125, 84), 0.75),
                new(Color.FromRgb(71, 51, 31), 1.0)
            },
            new Point(0, 0), new Point(1, 0));
        dc.DrawRectangle(grad, null, rect);

        dc.PushClip(new RectangleGeometry(rect));
        var groovePen = new Pen(new SolidColorBrush(Color.FromArgb(184, 56, 38, 20)), 1.6);
        var fiberPen = new Pen(new SolidColorBrush(Color.FromArgb(124, 245, 230, 201)), 1.15);
        const double pitch = 9.0;
        for (double y = -pitch; y < length + pitch; y += pitch)
        {
            dc.DrawLine(groovePen, new Point(cx - half - 1, y), new Point(cx + half + 1, y + pitch * 0.72));
            dc.DrawLine(fiberPen, new Point(cx - half + 1.2, y + 2.8), new Point(cx + half - 1.2, y + pitch * 0.72 + 2.4));
        }
        dc.Pop();
    }

    private void DrawLeicaParacord(DrawingContext dc, double cx, double length)
    {
        if (length <= 4) return;
        const double ropeW = 8.4;
        double half = ropeW / 2;
        var rect = new Rect(cx - half, 0, ropeW, length);

        dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(88, 0, 0, 0)), null, new Rect(cx - half + 2, 2, ropeW, length));

        var grad = new LinearGradientBrush(
            new GradientStopCollection
            {
                new(Color.FromRgb(20, 23, 28), 0.0),
                new(Color.FromRgb(56, 61, 74), 0.32),
                new(Color.FromRgb(77, 84, 97), 0.5),
                new(Color.FromRgb(28, 33, 41), 1.0)
            },
            new Point(0, 0), new Point(1, 0));
        dc.DrawRectangle(grad, null, rect);

        dc.PushClip(new RectangleGeometry(rect));
        var lightV = new Pen(new SolidColorBrush(Color.FromArgb(42, 255, 255, 255)), 1.1);
        var darkV = new Pen(new SolidColorBrush(Color.FromArgb(115, 0, 0, 0)), 0.9);
        var redFleck = new Pen(new SolidColorBrush(Color.FromArgb(224, 224, 56, 46)), 1.35);
        const double step = 5.4;
        int row = 0;
        for (double y = 0; y < length + step; y += step, row++)
        {
            dc.DrawLine(lightV, new Point(cx - half, y), new Point(cx, y + 3.0));
            dc.DrawLine(lightV, new Point(cx, y + 3.0), new Point(cx + half, y));
            dc.DrawLine(darkV, new Point(cx - half, y + 2.6), new Point(cx, y + 5.2));
            dc.DrawLine(darkV, new Point(cx, y + 5.2), new Point(cx + half, y + 2.6));
            if (row % 4 == 1)
                dc.DrawLine(redFleck, new Point(cx - 2.3, y + 1.2), new Point(cx + 1.6, y + 3.4));
        }
        dc.Pop();
    }

    private void DrawTwinCords(DrawingContext dc, double cx, double length)
    {
        if (length <= 4) return;
        const double span = 62;
        var shadowPen = new Pen(new SolidColorBrush(Color.FromArgb(72, 0, 0, 0)), 2.4);
        var cordPen = new Pen(new SolidColorBrush(isDark ? Color.FromArgb(224, 160, 166, 178) : Color.FromArgb(224, 88, 94, 106)), 2.1);
        var sheenPen = new Pen(new SolidColorBrush(Color.FromArgb(98, 255, 255, 255)), 0.7);
        foreach (double dx in new[] { -span, span })
        {
            double x = cx + dx;
            dc.DrawLine(shadowPen, new Point(x + 1.5, 2), new Point(x + 1.5, length));
            dc.DrawLine(cordPen, new Point(x, 0), new Point(x, length));
            dc.DrawLine(sheenPen, new Point(x - 0.5, 0), new Point(x - 0.5, length));
        }
    }

    private void DrawWovenCameraStrap(DrawingContext dc, double cx, double length)
    {
        if (length <= 4) return;
        const double strapW = 42;
        var rect = new Rect(cx - strapW / 2, 0, strapW, length);

        dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(80, 0, 0, 0)), null, new Rect(rect.X + 2, 3, strapW, length));
        dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(245, 36, 38, 46)),
            new Pen(new SolidColorBrush(Color.FromArgb(36, 255, 255, 255)), 0.8), rect);

        dc.PushClip(new RectangleGeometry(rect));
        var weavePen = new Pen(new SolidColorBrush(Color.FromArgb(16, 255, 255, 255)), 1.0);
        for (double y = -strapW; y < length + strapW; y += 5.5)
            dc.DrawLine(weavePen, new Point(rect.Left, y), new Point(rect.Right, y + 18));

        var stitchPen = new Pen(new SolidColorBrush(Color.FromArgb(160, 224, 56, 62)), 1.1)
        {
            DashStyle = new DashStyle([3.5, 3.0], 0)
        };
        dc.DrawLine(stitchPen, new Point(rect.Left + 5.5, 0), new Point(rect.Left + 5.5, length));
        dc.DrawLine(stitchPen, new Point(rect.Right - 5.5, 0), new Point(rect.Right - 5.5, length));
        dc.Pop();
    }

    private void DrawCinemaFilmStrip(DrawingContext dc, double cx, double length, bool isLight)
    {
        if (length <= 4) return;
        const double filmW = 166;
        var rect = new Rect(cx - filmW / 2, 0, filmW, length);

        dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb(isLight ? (byte)52 : (byte)95, 0, 0, 0)), null,
            new Rect(rect.X + 2, 4, filmW, length), 10, 10);
        dc.DrawRoundedRectangle(
            new SolidColorBrush(isLight ? Color.FromArgb(236, 250, 251, 253) : Color.FromArgb(228, 20, 23, 28)),
            new Pen(new SolidColorBrush(isLight ? Color.FromArgb(36, 15, 23, 42) : Color.FromArgb(36, 255, 255, 255)), 1.0),
            rect, 10, 10);

        dc.PushClip(new RectangleGeometry(rect, 10, 10));
        var holeBrush = new SolidColorBrush(isLight ? Color.FromArgb(52, 24, 24, 27) : Color.FromArgb(42, 255, 255, 255));
        for (double y = 10; y < length - 8; y += 18)
        {
            dc.DrawRoundedRectangle(holeBrush, null, new Rect(rect.Left + 5.5, y, 7, 10), 2, 2);
            dc.DrawRoundedRectangle(holeBrush, null, new Rect(rect.Right - 12.5, y, 7, 10), 2, 2);
        }
        dc.Pop();
    }

    private void DrawPhotoSlot(DrawingContext dc, SlotGeometry geom, int slotNumber, double alpha, double hover, double dpi)
    {
        BitmapSource thumb;
        try { thumb = history.Thumbnail(geom.Entry, 280); }
        catch (Exception error) when (error is IOException or NotSupportedException)
        {
            geom.ActionHits.Clear();
            return;
        }

        dc.PushOpacity(alpha);
        dc.PushTransform(new TranslateTransform(geom.Center.X, geom.Center.Y));
        dc.PushTransform(new RotateTransform(geom.RotationDeg));

        double w = geom.CardRect.Width;
        double h = geom.CardRect.Height;
        var localRect = new Rect(-w / 2, -h / 2, w, h);
        bool isFilm = style is "暗房电影胶片" or "日光白胶片";
        double corner = isFilm ? 4 : 9;

        // 卡片软投影
        dc.DrawRoundedRectangle(
            new SolidColorBrush(Color.FromArgb((byte)((style == "日光白胶片" ? 42 : 86) + hover * 34), 0, 0, 0)),
            null,
            new Rect(localRect.X + 2, localRect.Y + 5 + hover * 3, w, h),
            corner, corner);

        Brush frameFill = style switch
        {
            "扭绞天然麻绳" => new SolidColorBrush(Color.FromRgb(245, 240, 230)),
            "徕卡编织伞绳" => new SolidColorBrush(Color.FromArgb(245, 36, 38, 46)),
            "暗房电影胶片" => new SolidColorBrush(Color.FromArgb(242, 16, 17, 20)),
            "日光白胶片" => new SolidColorBrush(Color.FromArgb(250, 255, 255, 255)),
            _ => new SolidColorBrush(isDark ? Color.FromArgb(245, 36, 38, 44) : Color.FromArgb(245, 248, 249, 252))
        };
        var borderPen = new Pen(
            hover > 0.3
                ? new SolidColorBrush(Color.FromArgb(220, 142, 163, 255))
                : geom.Entry.Pinned
                    ? new SolidColorBrush(Color.FromArgb(225, 245, 165, 36))
                    : style == "日光白胶片"
                        ? new SolidColorBrush(Color.FromArgb(36, 15, 23, 42))
                        : new SolidColorBrush(Color.FromArgb((byte)(style == "扭绞天然麻绳" ? 140 : 56), 255, 255, 255)),
            hover > 0.3 ? 1.4 : (geom.Entry.Pinned ? 1.5 : 0.9));
        dc.DrawRoundedRectangle(frameFill, borderPen, localRect, corner, corner);

        double pad = style == "扭绞天然麻绳" ? 4.0 : (isFilm ? 2.0 : 2.5);
        var imgRect = new Rect(localRect.X + pad, localRect.Y + pad, Math.Max(1, w - pad * 2), Math.Max(1, h - pad * 2));
        double imgCorner = Math.Max(2, corner - 2);

        dc.PushClip(new RectangleGeometry(imgRect, imgCorner, imgCorner));
        dc.DrawRectangle(new SolidColorBrush(isDark ? Color.FromRgb(44, 47, 54) : Color.FromRgb(236, 238, 242)), null, imgRect);

        double aspect = Math.Max(imgRect.Width / Math.Max(1, thumb.PixelWidth), imgRect.Height / Math.Max(1, thumb.PixelHeight));
        double drawW = thumb.PixelWidth * aspect;
        double drawH = thumb.PixelHeight * aspect;
        var drawRect = new Rect(imgRect.X + (imgRect.Width - drawW) / 2, imgRect.Y + (imgRect.Height - drawH) / 2, drawW, drawH);
        dc.DrawImage(thumb, drawRect);

        if (isFilm)
        {
            bool isLight = style == "日光白胶片";
            dc.DrawRectangle(
                new SolidColorBrush(isLight ? Color.FromArgb(200, 255, 255, 255) : Color.FromArgb(120, 0, 0, 0)),
                null, new Rect(imgRect.X, imgRect.Y, imgRect.Width, 16));
            var ft = MakeText($"{slotNumber:00}A · SNAP", monoTypeface, 8.5,
                new SolidColorBrush(isLight ? Color.FromArgb(235, 63, 69, 86) : Color.FromArgb(228, 250, 184, 71)), dpi);
            dc.DrawText(ft, new Point(imgRect.X + 5, imgRect.Y + 2.5));
        }
        dc.Pop();

        DrawCardFastener(dc, localRect);

        if (geom.Entry.Pinned || hover > 0.2)
        {
            double nailAlpha = geom.Entry.Pinned ? 1.0 : Math.Clamp((hover - 0.2) / 0.5, 0, 1);
            bool nailHot = hoveredNailSlotIndex == geom.Index;
            DrawPinNailBadge(dc, new Point(localRect.Right - 13, localRect.Top + 13), geom.Entry.Pinned, nailHot, nailAlpha);
        }

        dc.Pop();
        dc.Pop();

        if (hover > 0.25)
            DrawHoverActionBar(dc, geom, Math.Clamp((hover - 0.25) / 0.55, 0, 1), dpi);

        dc.Pop();
    }

    private static void DrawPinNailBadge(DrawingContext dc, Point center, bool pinned, bool hot, double alpha)
    {
        dc.PushOpacity(alpha);
        double r = hot ? 10.5 : 9.5;
        dc.DrawEllipse(new SolidColorBrush(Color.FromArgb(95, 0, 0, 0)), null, new Point(center.X, center.Y + 2), r, r);
        Brush bg = pinned
            ? new SolidColorBrush(Color.FromArgb(250, 245, 158, 11))
            : new SolidColorBrush(Color.FromArgb((byte)(hot ? 230 : 185), (byte)(hot ? 52 : 20), (byte)(hot ? 54 : 22), (byte)(hot ? 62 : 28)));
        var ring = new Pen(new SolidColorBrush(Color.FromArgb((byte)(pinned ? 225 : (hot ? 170 : 85)), 255, 255, 255)), 1.0);
        dc.DrawEllipse(bg, ring, center, r, r);

        dc.PushTransform(new TranslateTransform(center.X, center.Y));
        dc.PushTransform(new RotateTransform(24));

        var headGeo = new StreamGeometry();
        using (var g = headGeo.Open())
        {
            g.BeginFigure(new Point(-3.2, -4.2), true, true);
            g.LineTo(new Point(3.2, -4.2), true, false);
            g.LineTo(new Point(2.3, -0.6), true, false);
            g.LineTo(new Point(4.0, 1.4), true, false);
            g.LineTo(new Point(-4.0, 1.4), true, false);
            g.LineTo(new Point(-2.3, -0.6), true, false);
        }
        headGeo.Freeze();

        var strokePen = new Pen(new SolidColorBrush(Color.FromArgb((byte)(pinned || hot ? 255 : 210), 255, 255, 255)), 1.25)
        {
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
            LineJoin = PenLineJoin.Round
        };
        dc.DrawGeometry(pinned ? Brushes.White : null, pinned ? null : strokePen, headGeo);
        dc.DrawLine(strokePen, new Point(0, 1.4), new Point(0, 5.2));

        dc.Pop();
        dc.Pop();
        dc.Pop();
    }

    private void DrawCardFastener(DrawingContext dc, Rect localRect)
    {
        switch (style)
        {
            case "扭绞天然麻绳":
                dc.DrawRoundedRectangle(
                    new SolidColorBrush(Color.FromArgb(245, 41, 41, 45)),
                    new Pen(new SolidColorBrush(Color.FromArgb(68, 255, 255, 255)), 0.7),
                    new Rect(-9, localRect.Top - 7, 18, 11), 2.5, 2.5);
                break;
            case "徕卡编织伞绳":
                dc.DrawRoundedRectangle(
                    new SolidColorBrush(Color.FromArgb(250, 26, 28, 33)),
                    null,
                    new Rect(-10, localRect.Top - 7, 20, 11), 2.5, 2.5);
                dc.DrawRectangle(
                    new SolidColorBrush(Color.FromArgb(242, 224, 56, 48)),
                    null,
                    new Rect(-6, localRect.Top - 2.2, 12, 1.5));
                break;
            case "双轨垂绳画廊":
                foreach (double sx in new[] { localRect.Left + 8, localRect.Right - 15 })
                    dc.DrawRoundedRectangle(
                        new SolidColorBrush(Color.FromArgb(235, 210, 214, 220)),
                        new Pen(new SolidColorBrush(Color.FromArgb(90, 0, 0, 0)), 0.6),
                        new Rect(sx, localRect.Top - 4, 7, 8), 2, 2);
                break;
            case "相机编织宽挂带":
                dc.DrawRoundedRectangle(
                    new SolidColorBrush(Color.FromArgb(245, 56, 58, 64)),
                    new Pen(new SolidColorBrush(Color.FromArgb(56, 255, 255, 255)), 0.7),
                    new Rect(-14, localRect.Top - 5, 28, 7), 2, 2);
                break;
        }
    }

    private static List<ActionHit> ComputeActionHits(ClipboardEntry entry, Rect cardRect, double canvasWidth)
    {
        var kinds = new[] { ActionKind.Copy, ActionKind.Pin, ActionKind.Edit, ActionKind.Ocr, ActionKind.Delete };
        const double itemW = 31;
        const double gap = 3;
        double totalW = kinds.Length * itemW + (kinds.Length - 1) * gap;
        double idealX = cardRect.X + (cardRect.Width - totalW) / 2;
        double x = Math.Clamp(idealX, 10, Math.Max(10, canvasWidth - totalW - 10));
        double y = cardRect.Bottom - 25;
        var list = new List<ActionHit>(kinds.Length);
        foreach (var kind in kinds)
        {
            list.Add(new ActionHit(kind, entry, new Rect(x, y, itemW, 22)));
            x += itemW + gap;
        }
        return list;
    }

    private void DrawHoverActionBar(DrawingContext dc, SlotGeometry geom, double alpha, double dpi)
    {
        if (geom.ActionHits.Count == 0) return;
        dc.PushOpacity(alpha);
        var first = geom.ActionHits[0].Rect;
        var last = geom.ActionHits[^1].Rect;
        var pill = new Rect(first.Left - 4, first.Top - 3, last.Right - first.Left + 8, 28);

        dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb(96, 0, 0, 0)), null, new Rect(pill.X + 1, pill.Y + 3, pill.Width, pill.Height), 9, 9);
        dc.DrawRoundedRectangle(
            new SolidColorBrush(Color.FromArgb(228, 22, 24, 30)),
            new Pen(new SolidColorBrush(Color.FromArgb(54, 255, 255, 255)), 0.8),
            pill, 9, 9);

        foreach (var hit in geom.ActionHits)
        {
            bool hot = hoveredSlotIndex == geom.Index && hoveredAction == hit.Kind;
            bool delete = hit.Kind == ActionKind.Delete;
            if (hot)
            {
                Brush fill = delete
                    ? new SolidColorBrush(Color.FromRgb(196, 47, 57))
                    : new SolidColorBrush(Color.FromArgb(225, 107, 128, 255));
                dc.DrawRoundedRectangle(fill, null, hit.Rect, 6, 6);
            }

            string title = hit.Kind switch
            {
                ActionKind.Copy => "复制",
                ActionKind.Pin => "贴图",
                ActionKind.Edit => "编辑",
                ActionKind.Ocr => "取字",
                _ => "删除"
            };
            var ft = MakeText(title, sansTypeface, 10.2, delete && !hot ? new SolidColorBrush(Color.FromRgb(255, 157, 153)) : Brushes.White, dpi);
            dc.DrawText(ft, new Point(hit.Rect.X + (hit.Rect.Width - ft.Width) / 2, hit.Rect.Y + (hit.Rect.Height - ft.Height) / 2));
        }
        dc.Pop();
    }

    private void DrawEmptyCard(DrawingContext dc, double cx, double currentLength, double dpi)
    {
        double y = Math.Min(currentLength - 122, 36);
        if (y <= 20) return;
        var rect = new Rect(cx - 78, y, 156, 106);
        dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb(84, 0, 0, 0)), null, new Rect(rect.X + 2, rect.Y + 4, rect.Width, rect.Height), 11, 11);
        dc.DrawRoundedRectangle(
            new SolidColorBrush(isDark ? Color.FromArgb(242, 32, 34, 40) : Color.FromArgb(245, 246, 247, 250)),
            new Pen(new SolidColorBrush(Color.FromArgb(46, 255, 255, 255)), 1.0),
            rect, 11, 11);

        var t = MakeText("暂无最近截图", sansTypeface, 12, isDark ? Brushes.White : Brushes.Black, dpi);
        dc.DrawText(t, new Point(rect.X + (rect.Width - t.Width) / 2, rect.Top + 18));

        var sub = MakeText("截图后自动挂在绳上", sansTypeface, 10.5, new SolidColorBrush(Color.FromRgb(148, 154, 166)), dpi);
        dc.DrawText(sub, new Point(rect.X + (rect.Width - sub.Width) / 2, rect.Top + 38));

        emptyButtonRect = new Rect(rect.X + (rect.Width - 84) / 2, rect.Bottom - 36, 84, 24);
        dc.DrawRoundedRectangle(
            new SolidColorBrush(hoveredEmptyButton ? Color.FromRgb(108, 126, 252) : Color.FromRgb(94, 114, 244)),
            null, emptyButtonRect, 7, 7);
        var bt = MakeText("立即截图", sansTypeface, 11, Brushes.White, dpi);
        dc.DrawText(bt, new Point(emptyButtonRect.X + (emptyButtonRect.Width - bt.Width) / 2, emptyButtonRect.Y + (emptyButtonRect.Height - bt.Height) / 2));
    }

    private void DrawBottomHandleAndControls(DrawingContext dc, double cx, double bottomY, double dpi)
    {
        switch (style)
        {
            case "扭绞天然麻绳":
            {
                var knot = new Rect(cx - 10, bottomY - 4, 20, 15);
                handleRect = new Rect(knot.X - 8, knot.Y - 4, knot.Width + 16, knot.Height + 8);
                dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromRgb(184, 148, 102)),
                    new Pen(new SolidColorBrush(Color.FromArgb(190, 86, 61, 36)), 1.2), knot, 7, 7);
                dc.DrawLine(new Pen(new SolidColorBrush(Color.FromArgb(200, 86, 61, 36)), 1.4),
                    new Point(cx - 7, bottomY + 1), new Point(cx + 7, bottomY + 6));
                var tasselPen = new Pen(new SolidColorBrush(Color.FromArgb(215, 199, 166, 120)), 1.2);
                for (int i = -3; i <= 3; i++)
                    dc.DrawLine(tasselPen, new Point(cx + i * 0.9, bottomY + 10), new Point(cx + i * 2.5, bottomY + 23 + (Math.Abs(i) % 2) * 3));
                break;
            }
            case "徕卡编织伞绳":
            {
                var ferrule = new Rect(cx - 8, bottomY - 2, 16, 22);
                handleRect = new Rect(ferrule.X - 8, ferrule.Y - 4, ferrule.Width + 16, ferrule.Height + 8);
                dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromRgb(43, 48, 56)), null, ferrule, 5, 5);
                dc.DrawRectangle(new SolidColorBrush(Color.FromRgb(224, 56, 46)), null, new Rect(cx - 8, bottomY + 5, 16, 2.4));
                break;
            }
            case "双轨垂绳画廊":
            {
                var bar = new Rect(cx - 68, bottomY - 2, 136, 8);
                handleRect = new Rect(bar.X - 4, bar.Y - 6, bar.Width + 8, bar.Height + 12);
                dc.DrawRoundedRectangle(new SolidColorBrush(isDark ? Color.FromRgb(92, 98, 110) : Color.FromRgb(198, 204, 214)), null, bar, 4, 4);
                break;
            }
            case "相机编织宽挂带":
            {
                var center = new Point(cx, bottomY + 10);
                handleRect = new Rect(cx - 20, bottomY - 8, 40, 36);
                dc.DrawEllipse(new SolidColorBrush(Color.FromRgb(34, 36, 42)),
                    new Pen(new SolidColorBrush(Color.FromRgb(230, 56, 62)), 2.4), center, 13, 13);
                break;
            }
            case "暗房电影胶片":
            case "日光白胶片":
            {
                bool isLight = style == "日光白胶片";
                var pill = new Rect(cx - 32, bottomY - 4, 64, 20);
                handleRect = new Rect(pill.X - 4, pill.Y - 4, pill.Width + 8, pill.Height + 8);
                dc.DrawRoundedRectangle(
                    new SolidColorBrush(isLight ? Color.FromArgb(245, 253, 253, 255) : Color.FromArgb(240, 28, 30, 36)),
                    new Pen(new SolidColorBrush(isLight ? Color.FromArgb(42, 15, 23, 42) : Color.FromArgb(170, 250, 184, 71)), 1.0),
                    pill, 10, 10);
                var ft = MakeText("35MM", monoTypeface, 9.5,
                    new SolidColorBrush(isLight ? Color.FromRgb(60, 68, 86) : Color.FromRgb(250, 184, 71)), dpi);
                dc.DrawText(ft, new Point(pill.X + (pill.Width - ft.Width) / 2, pill.Y + (pill.Height - ft.Height) / 2));
                break;
            }
        }

        stylePillRect = countPillRect = edgePillRect = clearPillRect = Rect.Empty;
        double width = isDraggingHandle ? 126 : 176;
        var tray = new Rect(cx - width / 2, Math.Min(ActualHeight - 54, bottomY + 33), width, 44);
        // Fully transparent pixels in a layered window pass mouse events through to the desktop.
        double top = Math.Min(handleRect.Bottom, tray.Top);
        toolbarHoverRect = new Rect(tray.X, top, width, tray.Bottom - top);
        var hitSurface = new SolidColorBrush(Color.FromArgb(1, 0, 0, 0));
        dc.DrawRectangle(hitSurface, null, handleRect);
        dc.DrawRectangle(hitSurface, null, toolbarHoverRect);
        if (toolbarOpacity <= 0) return;
        dc.PushOpacity(toolbarOpacity);
        var ink = new SolidColorBrush(isDark ? Color.FromRgb(240, 242, 246) : Color.FromRgb(45, 49, 58));
        var accent = new SolidColorBrush(isDark ? Color.FromRgb(184, 199, 255) : Color.FromRgb(61, 84, 199));
        var danger = new SolidColorBrush(isDark ? Color.FromRgb(255, 157, 153) : Color.FromRgb(187, 39, 47));
        dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb(38, 0, 0, 0)), null,
            new Rect(tray.X - 1, tray.Y + 2, width + 2, 46), 16, 16);
        dc.DrawRoundedRectangle(new SolidColorBrush(isDark ? Color.FromArgb(248, 34, 36, 42) : Color.FromArgb(248, 253, 253, 255)),
            new Pen(new SolidColorBrush(isDark ? Color.FromArgb(44, 255, 255, 255) : Color.FromArgb(35, 0, 0, 0)), 1), tray, 15, 15);

        Rect Button(double x, double w, bool hot, Brush? tint = null)
        {
            var rect = new Rect(tray.X + x, tray.Y + 6, w, 32);
            if (hot || tint != null)
            {
                dc.PushOpacity(hot ? 0.17 : 0.10);
                dc.DrawRoundedRectangle(tint ?? ink, null, rect, 9, 9);
                dc.Pop();
            }
            return rect;
        }
        void Label(string text, Rect rect, Brush color)
        {
            var ft = MakeText(text, sansTypeface, 12, color, dpi);
            dc.DrawText(ft, new Point(rect.X + (rect.Width - ft.Width) / 2, rect.Y + (rect.Height - ft.Height) / 2));
        }
        void Icon(Geometry geometry, Rect rect, Brush color)
        {
            dc.PushTransform(new TranslateTransform(rect.X + rect.Width / 2 - 10, rect.Y + 6));
            var pen = new Pen(color, 1.6) { StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round, LineJoin = PenLineJoin.Round };
            dc.DrawGeometry(null, pen, geometry);
            dc.Pop();
        }

        if (isDraggingHandle)
        {
            Label($"最多展示 {maxItems} 张", tray, accent);
        }
        else if (confirmClearUnpinned)
        {
            stylePillRect = Button(6, 48, hoveredStylePill);
            clearPillRect = Button(58, 112, hoveredClearPill, danger);
            Label("取消", stylePillRect, ink);
            Label("清空未钉住的图片", clearPillRect, danger);
        }
        else
        {
            stylePillRect = Button(6, 34, hoveredStylePill);
            countPillRect = Button(42, 52, hoveredCountPill, accent);
            edgePillRect = Button(96, 34, hoveredEdgePill);
            Icon(PaletteIcon, stylePillRect, ink);
            Label($"{maxItems} 张", countPillRect, accent);
            Icon(edge == "right" ? LeftEdgeIcon : RightEdgeIcon, edgePillRect, ink);
            dc.PushOpacity(0.16);
            dc.DrawRectangle(ink, null, new Rect(tray.X + 133, tray.Y + 13, 1, 18));
            dc.Pop();
            var clear = Button(136, 34, hoveredClearPill, hoveredClearPill ? danger : null);
            if (entries.Count > 0) clearPillRect = clear;
            dc.PushOpacity(entries.Count > 0 ? 1 : 0.28);
            Icon(TrashIcon, clear, hoveredClearPill ? danger : ink);
            dc.Pop();
        }
        dc.Pop();
        if (toolbarOpacity < 1 || !ShowToolbar || dropProgress < 0.99)
            stylePillRect = countPillRect = edgePillRect = clearPillRect = Rect.Empty;
    }

    private static readonly Geometry PaletteIcon = Geometry.Parse(
        "M10,2 A8,8 0 0 0 10,18 C14,18 10,13 14,13 H16 C20,13 18,2 10,2 Z M6,10 h0.5 M8,6.5 h0.5 M12.5,6.5 h0.5 M15,10 h0.5");
    private static readonly Geometry LeftEdgeIcon = Geometry.Parse("M3,3 V17 M17,10 H7 M12,5 L7,10 L12,15");
    private static readonly Geometry RightEdgeIcon = Geometry.Parse("M17,3 V17 M3,10 H13 M8,5 L13,10 L8,15");
    private static readonly Geometry TrashIcon = Geometry.Parse("M3,5 H17 M7,5 V3 H13 V5 M5,5 L6,17 H14 L15,5 M8.5,8 V14 M11.5,8 V14");

    private static void DrawDragGhost(DrawingContext dc, BitmapSource image, Point point)
    {
        var rect = new Rect(point.X - 56, point.Y - 38, 112, 76);
        dc.PushOpacity(0.86);
        dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb(110, 0, 0, 0)), null, new Rect(rect.X + 2, rect.Y + 6, rect.Width, rect.Height), 8, 8);
        dc.PushClip(new RectangleGeometry(rect, 8, 8));
        dc.DrawImage(image, rect);
        dc.Pop();
        dc.DrawRoundedRectangle(null, new Pen(new SolidColorBrush(Color.FromArgb(240, 138, 163, 255)), 1.5), rect, 8, 8);
        dc.Pop();
    }

    private static FormattedText MakeText(string content, Typeface typeface, double size, Brush brush, double dpi) =>
        new(content, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, size, brush, dpi);
}
