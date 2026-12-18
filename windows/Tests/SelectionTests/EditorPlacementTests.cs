using System.Drawing;
using TapSnap.Windows;

internal static class EditorPlacementTests
{
    internal static void Run()
    {
        static void Check(bool passed, string message)
        {
            if (!passed) throw new InvalidOperationException(message);
        }
        var left = new Rectangle(-2560, -180, 2560, 1440);
        var leftWork = Rectangle.FromLTRB(-2520, -180, 0, 1260);
        var right = new Rectangle(0, 0, 1920, 1080);
        var rightWork = Rectangle.FromLTRB(0, 0, 1920, 1040);
        var distant = new Rectangle(1920, 0, 1920, 1080);
        (Rectangle, Rectangle)[] monitors = [(left, leftWork), (right, rightWork), (distant, distant)];

        var capture = new Rectangle(-1750, 160, 2600, 480);
        var spanning = new EditorPlacement(capture, monitors, leftWork);
        Check(spanning.Available == Rectangle.Union(leftWork, rightWork), "Only displays touched by the capture supply work area.");
        foreach (int dpi in new[] { 96, 144, 192 })
        {
            var insets = new Size(32 * dpi / 96, 96 * dpi / 96);
            var frame = spanning.Fit(capture, capture.Size, new Size(288 * dpi / 96, 139 * dpi / 96), insets);
            Check(frame.Width - insets.Width == capture.Width && frame.Height - insets.Height == capture.Height &&
                  frame.Left + frame.Width / 2 == capture.Left + capture.Width / 2,
                  "A mixed-DPI seam must preserve source pixels and the selection center.");
            Check(spanning.Align(frame, 15, frame.Height - 22) == frame && frame.Left < 0 && frame.Right > 0,
                  "A reachable toolbar must not shift the editor back onto one screen.");
        }

        var single = new EditorPlacement(new Rectangle(-500, 20, 500, 400), monitors, leftWork);
        Check(single.Available == leftWork, "Touching an adjacent edge is still a single-screen selection.");
        foreach (double dpi in new[] { 1, 1.25, 1.5, 1.75, 2 })
        {
            foreach (var size in new[] { new Size(413, 97), new Size(1920, 1080), new Size(73, 12) })
            {
                var dips = EditorPlacement.InPlaceSize(size, dpi);
                Check(Math.Round(dips.Width * dpi) == size.Width && Math.Round(dips.Height * dpi) == size.Height,
                    $"The native canvas must still cover {size} pixels at {dpi:P0}.");
            }
        }
        var shot = new Rectangle(-1600, 180, 720, 300);
        var bar = new Size(890, 64);
        var manual = new Point(60, -40);
        var dragged = EditorPlacement.ToolbarOrigin(shot, leftWork, bar, 1.5, manual);
        var expanded = EditorPlacement.ToolbarOrigin(shot, leftWork, new Size(940, 120), 1.5, manual);
        Check(dragged == new Point(-1540, 76) && expanded == new Point(-1540, 20),
            "A dragged toolbar keeps its bottom-left grip anchored as status rows expand.");
        foreach (var corner in new[] { new Point(-5000, 5000), new Point(5000, -5000) })
            Check(leftWork.Contains(new Rectangle(EditorPlacement.ToolbarOrigin(shot, leftWork, bar, 1.5, corner), bar)),
                "The grip and finish button stay reachable at both corners of a secondary display.");
        Check(EditorPlacement.ToolbarOrigin(shot, leftWork, bar, 1.5, null) == new Point(-1685, 495),
            "Until the first drag the toolbar follows the capture.");
        var edge = single.Align(new Rectangle(-2900, -300, 800, 400), 15, 376);
        Check(edge.Location == leftWork.Location, "Single-monitor capture still respects its taskbar.");

        var above = new Rectangle(-300, -1200, 1920, 1200);
        var stackedCapture = new Rectangle(190, -850, 790, 1630);
        var stacked = new EditorPlacement(stackedCapture, [(above, above), (right, rightWork)], above);
        var tall = stacked.Fit(stackedCapture, stackedCapture.Size, new Size(288, 139), new Size(28, 96));
        Check(tall.Top < 0 && tall.Bottom > 0 && tall.Height == 1726, "Stacked monitors preserve vertical capture extent.");
        var oversized = spanning.Fit(capture, new Size(16000, 8000), new Size(432, 209), new Size(48, 144));
        Check(spanning.Available.Contains(oversized) && Math.Abs((oversized.Width - 48) / (double)(oversized.Height - 144) - 2) < 0.002,
              "Oversized images fit the combined work area without stretching.");

        var raised = new Rectangle(-1800, -500, 1800, 1000);
        var raisedWork = Rectangle.FromLTRB(-1800, -500, 0, 460);
        var offset = new EditorPlacement(new Rectangle(-500, 420, 850, 140), [(raised, raisedWork), (right, rightWork)], rightWork);
        var moved = offset.Align(new Rectangle(-520, 460, 900, 360), 20, 325);
        Check(moved == new Rectangle(-450, 460, 900, 360), "Move only far enough to put title and toolbar back on a real display.");
        Console.WriteLine("PASS editor capture anchoring across horizontal, vertical, offset and mixed-DPI displays.");

        Check(EditorPlacement.AllowsInPlaceMove(true, null, false, false, false) &&
              !EditorPlacement.AllowsInPlaceMove(true, null, false, true, false),
              "An idle pointer moves the screenshot only when it misses existing annotations.");
        foreach (var tool in Enum.GetValues<AnnotationTool>())
            Check(!EditorPlacement.AllowsInPlaceMove(true, tool, false, false, false),
                  $"An active {tool} tool must own its drag.");
        Check(EditorPlacement.AllowsInPlaceMove(true, AnnotationTool.Arrow, true, true, false) &&
              !EditorPlacement.AllowsInPlaceMove(true, AnnotationTool.Text, true, false, true) &&
              !EditorPlacement.AllowsInPlaceMove(false, null, true, false, false),
              "Space overrides drawing and annotation hits only in the in-place editor outside text input.");
        Console.WriteLine("PASS in-place screenshot drag, annotation priority and Space override.");
    }
}
