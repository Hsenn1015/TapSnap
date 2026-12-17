using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace TapSnap.Windows;

// All coordinates are physical desktop pixels. A spanning WPF window has one DPI,
// while each monitor's working area already includes that monitor's taskbar insets.
internal sealed class EditorPlacement
{
    private readonly Rectangle[] workAreas;
    internal Rectangle Available { get; }

    internal static bool AllowsInPlaceMove(bool inPlace, AnnotationTool? activeTool, bool spaceHeld,
        bool hitAnnotation, bool editingText) =>
        inPlace && !editingText && (spaceHeld || activeTool is null && !hitAnnotation);

    internal EditorPlacement(Rectangle capture, IEnumerable<(Rectangle Bounds, Rectangle Work)> monitors, Rectangle fallback)
    {
        workAreas = monitors.Where(m => m.Bounds.IntersectsWith(capture) && m.Work.Width > 0 && m.Work.Height > 0)
            .Select(m => m.Work).Distinct().ToArray();
        if (workAreas.Length == 0) workAreas = [fallback];
        Available = workAreas.Aggregate(Rectangle.Union);
    }

    internal Rectangle Fit(Rectangle capture, Size image, Size minimum, Size insets)
    {
        double scale = Math.Min(1d, Math.Min(Math.Max(1, Available.Width - insets.Width) / (double)image.Width,
                                             Math.Max(1, Available.Height - insets.Height) / (double)image.Height));
        int width = Math.Clamp((int)Math.Ceiling(image.Width * scale) + insets.Width,
                               Math.Min(minimum.Width, Available.Width), Available.Width);
        int height = Math.Clamp((int)Math.Ceiling(image.Height * scale) + insets.Height,
                                Math.Min(minimum.Height, Available.Height), Available.Height);
        return Clamp(new Rectangle(capture.Left + (capture.Width - width) / 2,
                                   capture.Top + (capture.Height - height) / 2, width, height));
    }

    private Rectangle Clamp(Rectangle frame) => new(
        Math.Clamp(frame.Left, Available.Left, Math.Max(Available.Left, Available.Right - frame.Width)),
        Math.Clamp(frame.Top, Available.Top, Math.Max(Available.Top, Available.Bottom - frame.Height)),
        frame.Width, frame.Height);

    // Offset monitors can leave gaps inside their bounding rectangle. Keep a title-bar
    // drag point and the toolbar center on real work areas with the least movement.
    internal Rectangle Align(Rectangle requested, int titleY, int toolbarY)
    {
        var preferred = Clamp(requested);
        if (workAreas.Length == 1) return preferred;
        int centerX = preferred.Width / 2;
        Rectangle best = preferred;
        double bestDistance = double.PositiveInfinity;
        void Consider(Rectangle title, Rectangle toolbar)
        {
            int minX = Math.Max(Available.Left, Math.Max(title.Left, toolbar.Left) - centerX);
            int maxX = Math.Min(Available.Right - preferred.Width, Math.Min(title.Right, toolbar.Right) - 1 - centerX);
            int minY = Math.Max(Available.Top, Math.Max(title.Top - titleY, toolbar.Top - toolbarY));
            int maxY = Math.Min(Available.Bottom - preferred.Height, Math.Min(title.Bottom - 1 - titleY, toolbar.Bottom - 1 - toolbarY));
            if (minX > maxX || minY > maxY) return;
            int x = Math.Clamp(preferred.X, minX, maxX), y = Math.Clamp(preferred.Y, minY, maxY);
            double dx = x - preferred.X, dy = y - preferred.Y;
            double distance = dx * dx + dy * dy;
            if (distance >= bestDistance) return;
            bestDistance = distance;
            best = new Rectangle(x, y, preferred.Width, preferred.Height);
        }
        foreach (var title in workAreas)
            foreach (var toolbar in workAreas)
                Consider(title, toolbar);
        if (double.IsPositiveInfinity(bestDistance))
            foreach (var toolbar in workAreas) Consider(Available, toolbar);
        if (double.IsPositiveInfinity(bestDistance))
            foreach (var title in workAreas) Consider(title, Available);
        return best;
    }
}
