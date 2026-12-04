using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace TapSnap.Windows;

internal static class LongShotDisplayLayout
{
    public static Point VisibleCenter(Rectangle region, IEnumerable<Rectangle> screens)
    {
        var middle = new Point(region.Left + region.Width / 2, region.Top + region.Height / 2);
        var largest = Rectangle.Empty;
        foreach (var screen in screens)
        {
            if (screen.Contains(middle)) return middle;
            var part = Rectangle.Intersect(region, screen);
            if (Area(part) > Area(largest)) largest = part;
        }
        return largest.IsEmpty ? middle : new Point(largest.Left + largest.Width / 2, largest.Top + largest.Height / 2);
    }

    public static Rectangle Viewport(Rectangle selection, Point start, Point end)
    {
        int left = Math.Clamp(Math.Min(start.X, end.X), selection.Left, selection.Right);
        int top = Math.Clamp(Math.Min(start.Y, end.Y), selection.Top, selection.Bottom);
        int right = Math.Clamp(Math.Max(start.X, end.X), selection.Left, selection.Right);
        int bottom = Math.Clamp(Math.Max(start.Y, end.Y), selection.Top, selection.Bottom);
        return Rectangle.FromLTRB(left - selection.Left, top - selection.Top, right - selection.Left, bottom - selection.Top);
    }

    public static Rectangle PlacePanel(Rectangle selection, IEnumerable<(Rectangle Work, double Scale)> screens,
        double widthDip, double heightDip, double minWidthDip)
    {
        var best = Rectangle.Empty;
        long leastOverlap = long.MaxValue;
        bool bestIsNarrow = true;
        foreach (var (work, scale) in screens.OrderByDescending(s => Area(Rectangle.Intersect(s.Work, selection))))
        {
            int margin = (int)Math.Ceiling(12 * scale);
            var room = Rectangle.Inflate(work, -margin, -margin);
            if (room.Width < 1 || room.Height < 1) continue;
            int width = Math.Min(room.Width, (int)Math.Ceiling(widthDip * scale));
            int height = Math.Min(room.Height, (int)Math.Ceiling(heightDip * scale));
            int minWidth = Math.Min(width, (int)Math.Ceiling(minWidthDip * scale));
            int gap = (int)Math.Ceiling(16 * scale);
            int rightStart = Math.Max(room.Left, selection.Right + gap);
            int leftEnd = Math.Min(room.Right, selection.Left - gap);

            void Consider(int x, int y, int w)
            {
                var candidate = new Rectangle(Math.Clamp(x, room.Left, room.Right - w),
                    Math.Clamp(y, room.Top, room.Bottom - height), w, height);
                long overlap = Area(Rectangle.Intersect(candidate, selection));
                bool narrow = w < width;
                if (overlap < leastOverlap || (overlap == leastOverlap && bestIsNarrow && !narrow))
                {
                    best = candidate;
                    leastOverlap = overlap;
                    bestIsNarrow = narrow;
                }
            }

            if (room.Right - rightStart >= minWidth)
                Consider(rightStart, selection.Top, Math.Min(width, room.Right - rightStart));
            if (leftEnd - room.Left >= minWidth)
            {
                int w = Math.Min(width, leftEnd - room.Left);
                Consider(leftEnd - w, selection.Top, w);
            }
            Consider(room.Right - width, room.Bottom - height, width);
            Consider(room.Right - width, room.Top, width);
            Consider(room.Left, room.Bottom - height, width);
            Consider(room.Left, room.Top, width);
        }
        return best;
    }

    private static long Area(Rectangle rectangle) => (long)rectangle.Width * rectangle.Height;
}
