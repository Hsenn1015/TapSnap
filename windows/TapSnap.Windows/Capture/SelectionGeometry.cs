using System;
using System.Collections.Generic;
using System.Drawing;

namespace TapSnap.Windows;

internal static class SelectionGeometry
{
    public static bool IsOnDesktop(Rectangle selection, IEnumerable<Rectangle> monitors)
    {
        Rectangle covered = Rectangle.Empty;
        foreach (var monitor in monitors)
        {
            if (!monitor.IntersectsWith(selection)) continue;
            var part = Rectangle.Intersect(monitor, selection);
            covered = covered.IsEmpty ? part : Rectangle.Union(covered, part);
        }
        return !covered.IsEmpty && covered == selection;
    }

    public static Rectangle? Create(Point anchor, Point cursor, Rectangle display)
    {
        var bounds = Rectangle.Intersect(display, Rectangle.FromLTRB(Math.Min(anchor.X, cursor.X), Math.Min(anchor.Y, cursor.Y),
            Math.Max(anchor.X, cursor.X), Math.Max(anchor.Y, cursor.Y)));
        return bounds.Width >= 2 && bounds.Height >= 2 ? bounds : null;
    }

    public static Rectangle Move(Rectangle selection, Rectangle display, int dx, int dy) => new(
        Math.Clamp(selection.Left + dx, display.Left, display.Right - selection.Width),
        Math.Clamp(selection.Top + dy, display.Top, display.Bottom - selection.Height), selection.Width, selection.Height);

    public static Rectangle Resize(Rectangle selection, Rectangle display, int handle, int dx, int dy)
    {
        int left = selection.Left, right = selection.Right, top = selection.Top, bottom = selection.Bottom;
        if (handle is 0 or 6 or 7) left = Math.Clamp(left + dx, display.Left, right - 2);
        if (handle is 2 or 3 or 4) right = Math.Clamp(right + dx, left + 2, display.Right);
        if (handle is 0 or 1 or 2) top = Math.Clamp(top + dy, display.Top, bottom - 2);
        if (handle is 4 or 5 or 6) bottom = Math.Clamp(bottom + dy, top + 2, display.Bottom);
        return Rectangle.FromLTRB(left, top, right, bottom);
    }

    public static Rectangle OffsetToImage(Rectangle selection, Rectangle display)
    {
        selection.Offset(-display.X, -display.Y);
        return selection;
    }

    /// 方向键按精确物理像素微调位置，或按住 Alt 以左上角为锚点精确增减宽高。
    public static Rectangle Nudge(Rectangle selection, Rectangle display, int dx, int dy, bool resize)
    {
        if (!resize) return Move(selection, display, dx, dy);
        int maxWidth = Math.Max(2, display.Right - selection.Left);
        int maxHeight = Math.Max(2, display.Bottom - selection.Top);
        int width = Math.Clamp(selection.Width + dx, 2, maxWidth);
        int height = Math.Clamp(selection.Height + dy, 2, maxHeight);
        return new Rectangle(selection.Left, selection.Top, width, height);
    }

    /// 现场输入精确像素宽高：优先以左上角为锚点缩放，必要时微移回显示区域内。
    public static Rectangle ApplyPixelSize(Rectangle selection, Rectangle display, int pixelWidth, int pixelHeight)
    {
        int width = Math.Clamp(pixelWidth, 2, Math.Max(2, display.Width));
        int height = Math.Clamp(pixelHeight, 2, Math.Max(2, display.Height));
        int left = Math.Clamp(selection.Left, display.Left, Math.Max(display.Left, display.Right - width));
        int top = Math.Clamp(selection.Top, display.Top, Math.Max(display.Top, display.Bottom - height));
        return new Rectangle(left, top, width, height);
    }

    /// 工具栏垂直定位：优先放选区下方，下方放不下时优先翻到选区上方并避让左上角尺寸胶囊，上下都放不下再退回选区内部底部。
    public static double PlaceToolbarTop(double rimTop, double rimBottom, double toolbarHeight,
        double availableTop, double availableBottom, bool showsSizeLabel)
    {
        const double gap = 10;
        const double margin = 8;
        double below = rimBottom + gap;
        if (below + toolbarHeight <= availableBottom - margin)
            return below;
        double above = rimTop - toolbarHeight - (showsSizeLabel ? 28 : gap);
        if (above >= availableTop + margin)
            return above;
        double inside = rimBottom - toolbarHeight - gap;
        return Math.Clamp(inside, availableTop + margin, Math.Max(availableTop + margin, availableBottom - toolbarHeight - margin));
    }

    /// 按 Tab 一键全屏：默认优先选中不含任务栏的工作区；若已选中工作区则再按 Tab 切到完整屏幕（含任务栏），反之切回工作区。
    public static Rectangle TabFullScreenRegion(Rectangle monitor, Rectangle workArea, Rectangle? currentRegion = null)
    {
        var usable = Rectangle.Intersect(monitor, workArea);
        if (usable.Width < 2 || usable.Height < 2) usable = monitor;
        if (currentRegion is null) return usable;
        if (usable != monitor && currentRegion.Value == usable) return monitor;
        if (usable != monitor && currentRegion.Value == monitor) return usable;
        return currentRegion.Value;
    }

    public static Rectangle PlaceRecordingControls(Rectangle workArea, Rectangle selection, Size size, int inset)
    {
        int lastLeft = Math.Max(workArea.Left, workArea.Right - size.Width);
        int lastTop = Math.Max(workArea.Top, workArea.Bottom - size.Height);
        var bounds = new Rectangle(workArea.Left + (lastLeft - workArea.Left) / 2,
            Math.Min(workArea.Top + inset, lastTop), size.Width, size.Height);
        if (!bounds.IntersectsWith(selection)) return bounds;

        if (selection.Right + inset <= lastLeft)
            bounds.X = selection.Right + inset;
        else if (selection.Left - inset - size.Width >= workArea.Left)
            bounds.X = selection.Left - inset - size.Width;
        else if (selection.Bottom + inset <= lastTop)
            bounds.Y = selection.Bottom + inset;
        return bounds;
    }
}
