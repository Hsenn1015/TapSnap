using System.Drawing;

namespace TapSnap.Windows;

internal sealed class RecordingControlVisibility
{
    private double lastInteraction;
    private double? hoverBegan;
    private Point? restingPointer;

    // 原生采集异步送帧，刚隐藏控制条时缓存里可能还是隐藏前的画面。
    public static bool CanUseCachedFrame(bool excluded, Rectangle bounds, Rectangle region) =>
        excluded || (!bounds.IsEmpty && !bounds.IntersectsWith(region));

    public void Reveal(double elapsed, Point pointer)
    {
        lastInteraction = elapsed;
        hoverBegan = null;
        restingPointer = pointer;
    }

    public bool Update(double elapsed, Rectangle area, Point pointer, bool mouseDown)
    {
        if (pointer != restingPointer) restingPointer = null;
        bool near = restingPointer == null && area.Contains(pointer);
        if (!near || mouseDown) hoverBegan = null;
        else hoverBegan ??= elapsed;
        bool visible = elapsed - lastInteraction < 1.5;
        if (near && (visible || elapsed - hoverBegan >= 0.2))
        {
            lastInteraction = elapsed;
            return true;
        }
        return visible;
    }
}
