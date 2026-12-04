using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using PathShape = System.Windows.Shapes.Path;

namespace TapSnap.Windows;

/// <summary>
/// 缩放关键帧时间轴轨（Indigo 胶囊 + 左右缓入缓出肩部 + 拖动调节时长与位置）。
/// </summary>
internal sealed class RecordingZoomTrackControl : FrameworkElement
{
    private const double Inset = 9;
    private readonly double duration;
    private readonly bool isDark;
    private RecordingZoomSegment[] segments = [];
    private Guid? selectedId;
    private HashSet<Guid> selectedIds = [];
    private double trimStart, trimEnd, playhead;
    private enum DragMode { None, Start, End, Body, Scrub }
    private DragMode mode;
    private RecordingZoomSegment? dragOriginal;
    private RecordingZoomSegment? dragCurrent;
    private double dragOriginX;

    internal event Action<Guid, bool, bool>? SelectSegment;
    internal event Action<RecordingZoomSegment>? ChangeSegment;
    internal event Action<double>? Seek;
    internal event Action? ActivateTrack;
    internal event Action? SelectAllRequested;
    internal event Action? DeleteSelectedRequested;
    internal event Action? ClearAllRequested;
    internal event Action<Guid>? ApplyScaleToAllRequested;

    public RecordingZoomTrackControl(double duration, bool isDark)
    {
        this.duration = Math.Max(0.001, duration);
        trimEnd = this.duration;
        this.isDark = isDark;
        Height = 26;
        Cursor = Cursors.Hand;
        AutomationProperties.SetName(this, "缩放关键帧轨道");
        ToolTip = "点按缩放段编辑（Ctrl/Shift 多选，Delete/Backspace 删除，右键更多操作）";
    }

    private bool autoZoomEnabled;

    internal void Update(RecordingZoomSegment[] items, Guid? selection, HashSet<Guid> multiSelection, double from, double to, double head, bool zoomEnabled = true)
    {
        segments = items;
        selectedId = selection;
        selectedIds = [.. multiSelection];
        trimStart = from;
        trimEnd = to;
        playhead = head;
        autoZoomEnabled = zoomEnabled;
        InvalidateVisual();
    }

    internal void SetPlayhead(double head)
    {
        if (Math.Abs(playhead - head) < 1e-4) return;
        playhead = head;
        InvalidateVisual();
    }

    private double TrackWidth => Math.Max(1, ActualWidth - 2 * Inset);
    private double X(double time) => Inset + TrackWidth * Math.Clamp(time / duration, 0, 1);
    private double Time(double x) => duration * Math.Clamp((x - Inset) / TrackWidth, 0, 1);

    private Rect SegmentRect(RecordingZoomSegment seg)
    {
        double l = X(seg.Start), r = X(seg.End);
        double w = Math.Min(TrackWidth, Math.Max(8, r - l));
        double ox = Math.Clamp(l, Inset, Inset + TrackWidth - w);
        return new Rect(ox, 3, w, Math.Max(10, ActualHeight - 6));
    }

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        var track = new Rect(Inset, 2, TrackWidth, Math.Max(10, ActualHeight - 4));
        var bg = isDark ? SnapTheme.Brush(0x1e2238u, 150) : SnapTheme.Brush(0xeef0fbu, 225);
        var border = isDark ? SnapTheme.Brush(0xffffffu, 22) : SnapTheme.Brush(0x0f172au, 18);
        dc.PushClip(new RectangleGeometry(track, 6, 6));
        dc.DrawRoundedRectangle(bg, null, track, 6, 6);

        double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
        if (segments.Length == 0)
        {
            var hint = new FormattedText("点击左侧「+」在当前时刻插入平滑缩放镜头",
                CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, new Typeface("Segoe UI"), 10,
                isDark ? SnapTheme.Brush(0x94a3b8u, 185) : SnapTheme.Brush(0x64748bu, 195), dpi);
            dc.DrawText(hint, new Point(track.Left + 9, (ActualHeight - hint.Height) / 2));
        }
        else
        {
            if (!autoZoomEnabled) dc.PushOpacity(0.36);
            var indigo = Color.FromRgb(0x63, 0x66, 0xF1);
            foreach (var seg in segments)
            {
                var eff = (dragOriginal != null && dragOriginal.Id == seg.Id && dragCurrent != null) ? dragCurrent : seg;
                bool sel = selectedIds.Contains(seg.Id) || seg.Id == selectedId;
                var rect = SegmentRect(eff);
                var fill = new SolidColorBrush(Color.FromArgb(sel ? (byte)(isDark ? 128 : 88) : (byte)(isDark ? 76 : 48), indigo.R, indigo.G, indigo.B));
                var stroke = new Pen(new SolidColorBrush(Color.FromArgb(sel ? (byte)255 : (byte)155, indigo.R, indigo.G, indigo.B)), sel ? 1.4 : 1.0);
                dc.DrawRoundedRectangle(fill, stroke, rect, 5, 5);

                double rampW = Math.Min(rect.Width * 0.24, 14);
                if (rampW >= 4)
                {
                    var rampBrush = new SolidColorBrush(Color.FromArgb(sel ? (byte)85 : (byte)50, indigo.R, indigo.G, indigo.B));
                    dc.PushClip(new RectangleGeometry(rect, 5, 5));
                    dc.DrawRectangle(rampBrush, null, new Rect(rect.Left, rect.Top, rampW, rect.Height));
                    dc.DrawRectangle(rampBrush, null, new Rect(rect.Right - rampW, rect.Top, rampW, rect.Height));
                    dc.Pop();
                }

                if (rect.Width >= 40)
                {
                    var text = new FormattedText($"{eff.Scale:0.0}× · {eff.Label}",
                        CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
                        new Typeface(new FontFamily("Segoe UI"), FontStyles.Normal, sel ? FontWeights.SemiBold : FontWeights.Medium, FontStretches.Normal),
                        10, isDark ? Brushes.White : SnapTheme.Brush(0x312e81u), dpi)
                    { MaxTextWidth = Math.Max(1, rect.Width - 12), Trimming = TextTrimming.CharacterEllipsis, MaxLineCount = 1 };
                    dc.DrawText(text, new Point(rect.Left + 6, rect.Top + (rect.Height - text.Height) / 2));
                }
            }
            if (!autoZoomEnabled) dc.Pop();
        }

        double left = X(trimStart), right = X(trimEnd);
        var dim = SnapTheme.Brush(0x0f172au, isDark ? (byte)135 : (byte)95);
        dc.DrawRectangle(dim, null, new Rect(track.Left, track.Top, Math.Max(0, left - track.Left), track.Height));
        dc.DrawRectangle(dim, null, new Rect(right, track.Top, Math.Max(0, track.Right - right), track.Height));

        double px = X(playhead);
        dc.DrawLine(new Pen(isDark ? Brushes.White : SnapTheme.Brush(0x0f172au), 1.4), new Point(px, track.Top), new Point(px, track.Bottom));
        dc.Pop();
        dc.DrawRoundedRectangle(null, new Pen(border, 1), track, 6, 6);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        ActivateTrack?.Invoke();
        var pt = e.GetPosition(this);
        var hit = segments.LastOrDefault(s =>
        {
            var r = SegmentRect(s);
            return pt.X >= r.Left - 3 && pt.X <= r.Right + 3;
        });
        if (hit != null)
        {
            bool additive = (Keyboard.Modifiers & ModifierKeys.Control) != 0;
            bool rangeExtend = (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
            if (additive || rangeExtend)
            {
                SelectSegment?.Invoke(hit.Id, additive, rangeExtend);
                e.Handled = true;
                return;
            }
            var r = SegmentRect(hit);
            double edge = Math.Min(7, r.Width / 3);
            if (Math.Abs(pt.X - r.Left) <= edge) mode = DragMode.Start;
            else if (Math.Abs(pt.X - r.Right) <= edge) mode = DragMode.End;
            else mode = DragMode.Body;
            dragOriginal = dragCurrent = hit;
            dragOriginX = pt.X;
            SelectSegment?.Invoke(hit.Id, false, false);
            CaptureMouse();
            e.Handled = true;
            return;
        }
        mode = DragMode.Scrub;
        CaptureMouse();
        Seek?.Invoke(Time(pt.X));
        e.Handled = true;
    }

    protected override void OnMouseRightButtonUp(MouseButtonEventArgs e)
    {
        if (segments.Length == 0) return;
        ActivateTrack?.Invoke();
        var pt = e.GetPosition(this);
        var hit = segments.LastOrDefault(s =>
        {
            var r = SegmentRect(s);
            return pt.X >= r.Left - 3 && pt.X <= r.Right + 3;
        });
        if (hit != null && !selectedIds.Contains(hit.Id))
            SelectSegment?.Invoke(hit.Id, false, false);

        var menu = new ContextMenu();
        var selAll = new MenuItem { Header = "全选全部缩放段 (Ctrl+A)" };
        selAll.Click += (_, _) => SelectAllRequested?.Invoke();
        menu.Items.Add(selAll);

        var target = hit ?? segments.FirstOrDefault(s => s.Id == selectedId);
        if (target != null)
        {
            var applyAll = new MenuItem { Header = $"将 {target.Scale:0.00}× 倍率应用到全部" };
            applyAll.Click += (_, _) => ApplyScaleToAllRequested?.Invoke(target.Id);
            menu.Items.Add(applyAll);
        }
        menu.Items.Add(new Separator());
        int delCount = Math.Max(selectedIds.Count, hit != null ? 1 : 0);
        if (delCount > 0)
        {
            var del = new MenuItem { Header = delCount > 1 ? $"删除所选 {delCount} 个缩放段 (Delete)" : "删除该缩放段 (Delete)" };
            del.Click += (_, _) => DeleteSelectedRequested?.Invoke();
            menu.Items.Add(del);
        }
        var clear = new MenuItem { Header = "清空全部缩放段" };
        clear.Click += (_, _) => ClearAllRequested?.Invoke();
        menu.Items.Add(clear);
        ContextMenu = menu;
        menu.IsOpen = true;
        e.Handled = true;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (!IsMouseCaptured) return;
        double x = e.GetPosition(this).X;
        if (mode == DragMode.Scrub) { Seek?.Invoke(Time(x)); return; }
        if (dragOriginal == null) return;
        double delta = duration * ((x - dragOriginX) / TrackWidth);
        double minSpan = Math.Min(0.4, duration);
        var others = segments.Where(s => s.Id != dragOriginal.Id).OrderBy(s => s.Start).ToList();
        var leftNeighbor = others.LastOrDefault(s => s.End <= dragOriginal.Start + 0.01);
        var rightNeighbor = others.FirstOrDefault(s => s.Start >= dragOriginal.End - 0.01);
        double leftLimit = leftNeighbor != null ? leftNeighbor.End + 0.05 : 0;
        double rightLimit = rightNeighbor != null ? rightNeighbor.Start - 0.05 : duration;

        if (mode == DragMode.Start)
        {
            double s = Math.Clamp(dragOriginal.Start + delta, leftLimit, Math.Max(leftLimit, dragOriginal.End - minSpan));
            dragCurrent = dragOriginal with { Start = s };
        }
        else if (mode == DragMode.End)
        {
            double endVal = Math.Clamp(dragOriginal.End + delta, Math.Min(rightLimit, dragOriginal.Start + minSpan), rightLimit);
            dragCurrent = dragOriginal with { End = endVal };
        }
        else if (mode == DragMode.Body)
        {
            double span = dragOriginal.End - dragOriginal.Start;
            double s = Math.Clamp(dragOriginal.Start + delta, leftLimit, Math.Max(leftLimit, rightLimit - span));
            dragCurrent = dragOriginal with { Start = s, End = s + span };
        }
        InvalidateVisual();
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        if (!IsMouseCaptured) return;
        var orig = dragOriginal;
        var cur = dragCurrent;
        ReleaseMouseCapture();
        if (orig != null && cur != null && cur != orig)
            ChangeSegment?.Invoke(cur);
        e.Handled = true;
    }

    protected override void OnLostMouseCapture(MouseEventArgs e)
    {
        mode = DragMode.None;
        dragOriginal = dragCurrent = null;
        InvalidateVisual();
    }
}

/// <summary>
/// 音频波形时间轴轨（真实 PCM 峰值柱 + 静音/音量增益/单声道实时可视化）。
/// </summary>
internal sealed class RecordingAudioWaveformControl : FrameworkElement
{
    private const double Inset = 9;
    private readonly double duration;
    private readonly bool isDark;
    private readonly bool hasAudio;
    private float[] peaks = [];
    private RecordingAudioEdits edits = new();
    private double trimStart, trimEnd, playhead;

    internal event Action<double>? Seek;
    internal event Action? ActivateTrack;

    public RecordingAudioWaveformControl(double duration, bool isDark, bool hasAudio)
    {
        this.duration = Math.Max(0.001, duration);
        trimEnd = this.duration;
        this.isDark = isDark;
        this.hasAudio = hasAudio;
        Height = 24;
        Cursor = Cursors.Hand;
        AutomationProperties.SetName(this, "音频波形轨道");
        ToolTip = "点击切换至音频面板，拖动定位播放头";
    }

    internal void SetPeaks(float[] samples) { peaks = samples; InvalidateVisual(); }
    internal void Update(RecordingAudioEdits audioEdits, double from, double to, double head)
    {
        edits = audioEdits;
        trimStart = from;
        trimEnd = to;
        playhead = head;
        InvalidateVisual();
    }
    internal void SetPlayhead(double head)
    {
        if (Math.Abs(playhead - head) < 1e-4) return;
        playhead = head;
        InvalidateVisual();
    }

    private double TrackWidth => Math.Max(1, ActualWidth - 2 * Inset);
    private double X(double time) => Inset + TrackWidth * Math.Clamp(time / duration, 0, 1);
    private double Time(double x) => duration * Math.Clamp((x - Inset) / TrackWidth, 0, 1);

    protected override void OnRender(DrawingContext dc)
    {
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        var track = new Rect(Inset, 2, TrackWidth, Math.Max(10, ActualHeight - 4));
        var bg = isDark ? SnapTheme.Brush(0x10231eu, 155) : SnapTheme.Brush(0xecfdf5u, 230);
        var border = isDark ? SnapTheme.Brush(0xffffffu, 22) : SnapTheme.Brush(0x0f172au, 18);
        dc.PushClip(new RectangleGeometry(track, 6, 6));
        dc.DrawRoundedRectangle(bg, null, track, 6, 6);

        double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
        if (!hasAudio)
        {
            var hint = new FormattedText("当前录屏未包含音频轨",
                CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, new Typeface("Segoe UI"), 10,
                isDark ? SnapTheme.Brush(0x94a3b8u, 185) : SnapTheme.Brush(0x64748bu, 195), dpi);
            dc.DrawText(hint, new Point(track.Left + 9, (ActualHeight - hint.Height) / 2));
        }
        else
        {
            var bars = peaks.Length > 0 ? peaks : Enumerable.Repeat(0.14f, 64).ToArray();
            double slotW = track.Width / bars.Length;
            double barW = Math.Clamp(slotW * 0.56, 1.5, 3.4);
            double maxBarH = Math.Max(4, track.Height - 5);
            double midY = track.Top + track.Height / 2;
            var barBrush = edits.IsMuted
                ? (isDark ? SnapTheme.Brush(0x64748bu, 95) : SnapTheme.Brush(0x94a3b8u, 115))
                : SnapTheme.Brush(0x10b981u, isDark ? (byte)220 : (byte)205);
            double gain = edits.Gain;
            for (int i = 0; i < bars.Length; i++)
            {
                double amp = edits.IsMuted ? 0.08 : Math.Clamp(bars[i] * gain, 0.08, 1.0);
                double h = Math.Max(2, amp * maxBarH);
                double bx = track.Left + (i + 0.5) * slotW - barW / 2;
                dc.DrawRoundedRectangle(barBrush, null, new Rect(bx, midY - h / 2, barW, h), barW / 2, barW / 2);
            }

            if (edits.IsMuted || edits.VolumePercent != 100 || edits.ConvertToMono)
            {
                string tag = edits.IsMuted
                    ? "已静音"
                    : string.Join(" · ", new[]
                    {
                        edits.VolumePercent != 100 ? $"{edits.VolumePercent}%" : null,
                        edits.ConvertToMono ? "单声道" : null
                    }.Where(s => s != null));
                var ft = new FormattedText(tag, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
                    new Typeface(new FontFamily("Segoe UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal),
                    9.5, isDark ? Brushes.White : SnapTheme.Brush(0x065f46u), dpi);
                var pill = new Rect(track.Right - ft.Width - 14, midY - (ft.Height + 3) / 2, ft.Width + 10, ft.Height + 3);
                dc.DrawRoundedRectangle(isDark ? SnapTheme.Brush(0x0f172au, 165) : SnapTheme.Brush(0xffffffu, 220), null, pill, pill.Height / 2, pill.Height / 2);
                dc.DrawText(ft, new Point(pill.Left + 5, pill.Top + 1.5));
            }
        }

        double left = X(trimStart), right = X(trimEnd);
        var dim = SnapTheme.Brush(0x0f172au, isDark ? (byte)135 : (byte)95);
        dc.DrawRectangle(dim, null, new Rect(track.Left, track.Top, Math.Max(0, left - track.Left), track.Height));
        dc.DrawRectangle(dim, null, new Rect(right, track.Top, Math.Max(0, track.Right - right), track.Height));

        double px = X(playhead);
        dc.DrawLine(new Pen(isDark ? Brushes.White : SnapTheme.Brush(0x0f172au), 1.4), new Point(px, track.Top), new Point(px, track.Bottom));
        dc.Pop();
        dc.DrawRoundedRectangle(null, new Pen(border, 1), track, 6, 6);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        ActivateTrack?.Invoke();
        CaptureMouse();
        Seek?.Invoke(Time(e.GetPosition(this).X));
        e.Handled = true;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (IsMouseCaptured) Seek?.Invoke(Time(e.GetPosition(this).X));
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        if (!IsMouseCaptured) return;
        ReleaseMouseCapture();
        e.Handled = true;
    }
}

/// <summary>
/// 缩放焦点可视化靶心（处于「缩放」页签时点击/拖动画布直改放大中心）。
/// </summary>
internal sealed class RecordingFocusReticleOverlay : FrameworkElement
{
    private double focusX = 0.5, focusY = 0.5;
    internal event Action<double, double>? FocusChanged;
    internal Func<Point, bool>? ShouldPassThrough;

    public RecordingFocusReticleOverlay()
    {
        Cursor = Cursors.Cross;
        Visibility = Visibility.Collapsed;
    }

    protected override HitTestResult? HitTestCore(PointHitTestParameters hitTestParameters)
    {
        Point p = hitTestParameters.HitPoint;
        double px = focusX * ActualWidth, py = focusY * ActualHeight;
        bool onReticleRing = (new Point(px, py) - p).Length <= 24;
        if (!onReticleRing && ShouldPassThrough?.Invoke(p) == true)
            return null;
        return base.HitTestCore(hitTestParameters);
    }

    internal void SetFocus(double x, double y)
    {
        focusX = Math.Clamp(x, 0.08, 0.92);
        focusY = Math.Clamp(y, 0.08, 0.92);
        InvalidateVisual();
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (ActualWidth < 10 || ActualHeight < 10) return;
        dc.DrawRectangle(Brushes.Transparent, null, new Rect(RenderSize));
        double px = focusX * ActualWidth, py = focusY * ActualHeight;
        var indigo = SnapTheme.Brush(0x6366f1u);
        var fill = SnapTheme.Brush(0x6366f1u, 45);
        var pen = new Pen(indigo, 1.6);
        dc.DrawEllipse(fill, pen, new Point(px, py), 18, 18);
        dc.DrawLine(pen, new Point(px - 24, py), new Point(px - 10, py));
        dc.DrawLine(pen, new Point(px + 10, py), new Point(px + 24, py));
        dc.DrawLine(pen, new Point(px, py - 24), new Point(px, py - 10));
        dc.DrawLine(pen, new Point(px, py + 10), new Point(px, py + 24));
        dc.DrawEllipse(Brushes.White, null, new Point(px, py), 3.5, 3.5);
    }

    private void UpdateFromPointer(Point p)
    {
        if (ActualWidth < 2 || ActualHeight < 2) return;
        focusX = Math.Clamp(p.X / ActualWidth, 0.08, 0.92);
        focusY = Math.Clamp(p.Y / ActualHeight, 0.08, 0.92);
        InvalidateVisual();
        FocusChanged?.Invoke(focusX, focusY);
    }

    protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        CaptureMouse();
        UpdateFromPointer(e.GetPosition(this));
        e.Handled = true;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        if (IsMouseCaptured) UpdateFromPointer(e.GetPosition(this));
    }

    protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
    {
        if (IsMouseCaptured) { ReleaseMouseCapture(); e.Handled = true; }
    }
}

/// <summary>
/// 干净的 WPF 矢量图标集合（零 Emoji）。
/// </summary>
internal static class StudioGlyph
{
    public static UIElement Make(string kind, double size, Brush stroke)
    {
        string data = kind switch
        {
            "frame" => "M3,5 C3,3.9 3.9,3 5,3 L19,3 C20.1,3 21,3.9 21,5 L21,19 C21,20.1 20.1,21 19,21 L5,21 C3.9,21 3,20.1 3,19 Z M7,7 L17,7 L17,17 L7,17 Z",
            "zoom" => "M10.5,3.5 A7,7 0 1 0 10.5,17.5 A7,7 0 1 0 10.5,3.5 M16,16 L20.5,20.5 M10.5,7.5 L10.5,13.5 M7.5,10.5 L13.5,10.5",
            "annotate" => "M4,20 L8.5,18.8 L19.2,8.1 L15.9,4.8 L5.2,15.5 Z M13.8,6.9 L17.1,10.2",
            "audio" => "M4,12 L4,12 M7,9 L7,15 M10,6 L10,18 M13,8 L13,16 M16,5 L16,19 M19,9 L19,15",
            "shield" => "M12,3 L19,6 L19,12 C19,16.5 15.8,19.8 12,21 C8.2,19.8 5,16.5 5,12 L5,6 Z",
            "sidebar" => "M4,5 L20,5 L20,19 L4,19 Z M14.5,5 L14.5,19",
            "compare" => "M12,4 L12,20 M4,6 L10,6 L10,18 L4,18 Z M14,6 L20,6 L20,18 L14,18 Z",
            "mute" => "M4,9 L8,9 L13,5 L13,19 L8,15 L4,15 Z M16,9 L21,15 M21,9 L16,15",
            "sound" => "M4,9 L8,9 L13,5 L13,19 L8,15 L4,15 Z M16.5,8.5 C18,10 18,14 16.5,15.5 M19,6 C21.5,9 21.5,15 19,18",
            "plus" => "M12,5 L12,19 M5,12 L19,12",
            "trash" => "M5,7 L19,7 M9,7 L9,4.5 L15,4.5 L15,7 M7,7 L8,19.5 L16,19.5 L17,7",
            _ => "M12,5 L12,19 M5,12 L19,12"
        };
        return new PathShape
        {
            Data = Geometry.Parse(data),
            Width = size,
            Height = size,
            Stretch = Stretch.Uniform,
            Stroke = stroke,
            StrokeThickness = 1.7,
            StrokeStartLineCap = PenLineCap.Round,
            StrokeEndLineCap = PenLineCap.Round,
            StrokeLineJoin = PenLineJoin.Round,
            SnapsToDevicePixels = false,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center
        };
    }
}

/// <summary>
/// 右侧液态玻璃 4 标签成片检查器（画框 / 缩放 / 标注 / 音频）。
/// </summary>
internal sealed class RecordingStudioInspectorPanel : UserControl
{
    private readonly bool isDark;
    private readonly SnapPalette palette;
    private readonly bool hasAudio;
    private readonly Button[] tabButtons = new Button[4];
    private readonly Border bodyHost = new();
    private int activeTab;
    private RecordingStudioSettings currentSettings = RecordingStudioSettings.Raw;
    private Guid? selectedZoomId;
    private HashSet<Guid> selectedZoomIds = [];
    private RecordingMark[] currentMarks = [];
    private int selectedMarkIndex = -1;
    private bool scanningPrivacy;
    private string privacyMessage = "";
    private bool draggingSlider;

    internal int ActiveTab => activeTab;
    internal event Action<int>? TabChanged;
    internal event Action<RecordingStudioSettings>? SettingsChanged;
    internal event Action? AddZoomRequested;
    internal event Action<Guid, bool, bool>? SelectZoomRequested;
    internal event Action? SelectAllZoomsRequested;
    internal event Action? ClearZoomSelectionRequested;
    internal event Action<Guid>? DeleteZoomRequested;
    internal event Action? DeleteSelectedZoomsRequested;
    internal event Action? ClearAllZoomsRequested;
    internal event Action<double>? ApplyScaleToAllZoomsRequested;
    internal event Action<double>? ApplyScaleToSelectedZoomsRequested;
    internal event Action? SmartPrivacyRequested;
    internal event Action<int>? SelectMarkRequested;
    internal event Action<int>? DeleteMarkRequested;

    public RecordingStudioInspectorPanel(bool isDark, SnapPalette palette, bool hasAudio)
    {
        this.isDark = isDark;
        this.palette = palette;
        this.hasAudio = hasAudio;
        Width = 252;

        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        var tabBar = new UniformGrid { Columns = 4, Margin = new Thickness(0, 0, 0, 8) };
        var tabs = new[]
        {
            ("画框", "frame"),
            ("缩放", "zoom"),
            ("标注", "annotate"),
            ("音频", "audio")
        };
        for (int i = 0; i < tabs.Length; i++)
        {
            int idx = i;
            var btn = new Button
            {
                Height = 28, Margin = new Thickness(2, 0, 2, 0), Cursor = Cursors.Hand,
                BorderThickness = new Thickness(0), Padding = new Thickness(4, 0, 4, 0),
                Background = Brushes.Transparent, Foreground = palette.Foreground
            };
            btn.Click += (_, _) => SetTab(idx);
            AutomationProperties.SetName(btn, $"检查器-{tabs[i].Item1}");
            tabButtons[i] = btn;
            tabBar.Children.Add(btn);
        }
        var tabBarShell = new Border
        {
            Background = isDark ? SnapTheme.Brush(0xffffffu, 14) : SnapTheme.Brush(0x0f172au, 12),
            CornerRadius = new CornerRadius(9),
            Padding = new Thickness(3),
            Margin = new Thickness(0, 0, 0, 8),
            Child = tabBar
        };
        Grid.SetRow(tabBarShell, 0);
        root.Children.Add(tabBarShell);

        var scroll = new ScrollViewer
        {
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            Content = bodyHost
        };
        Grid.SetRow(scroll, 1);
        root.Children.Add(scroll);

        Content = root;
        RebuildTabBar();
        RebuildBody();
    }

    internal void SetTab(int index)
    {
        int clamped = Math.Clamp(index, 0, 3);
        if (activeTab == clamped) return;
        activeTab = clamped;
        RebuildTabBar();
        RebuildBody();
        TabChanged?.Invoke(activeTab);
    }

    internal void Sync(RecordingStudioSettings settings, Guid? zoomId, HashSet<Guid> zoomIds, RecordingMark[] marks, int markIndex,
        bool isScanning = false, string? scanStatus = null)
    {
        currentSettings = settings;
        selectedZoomId = zoomId;
        selectedZoomIds = [.. zoomIds];
        currentMarks = marks;
        selectedMarkIndex = markIndex;
        scanningPrivacy = isScanning;
        if (scanStatus != null) privacyMessage = scanStatus;
        if (!draggingSlider) RebuildBody();
    }

    private void RebuildTabBar()
    {
        var specs = new[] { ("画框", "frame"), ("缩放", "zoom"), ("标注", "annotate"), ("音频", "audio") };
        var accent = SnapTheme.Brush(0x0a84ffu);
        for (int i = 0; i < 4; i++)
        {
            bool active = i == activeTab;
            var fg = active ? Brushes.White : palette.Foreground;
            var sp = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var icon = StudioGlyph.Make(specs[i].Item2, 11, fg);
            if (icon is FrameworkElement fe) fe.Margin = new Thickness(0, 0, 3, 0);
            sp.Children.Add(icon);
            sp.Children.Add(new TextBlock
            {
                Text = specs[i].Item1, FontSize = 11,
                FontWeight = active ? FontWeights.SemiBold : FontWeights.Medium,
                Foreground = fg, VerticalAlignment = VerticalAlignment.Center
            });
            tabButtons[i].Content = sp;
            tabButtons[i].Background = active ? accent : Brushes.Transparent;
        }
    }

    private void Mutate(Func<RecordingStudioSettings, RecordingStudioSettings> change)
    {
        var next = change(currentSettings);
        if (next == currentSettings) return;
        currentSettings = next;
        SettingsChanged?.Invoke(next);
    }

    private void RebuildBody()
    {
        bodyHost.Child = activeTab switch
        {
            0 => BuildFrameTab(),
            1 => BuildZoomTab(),
            2 => BuildAnnotateTab(),
            _ => BuildAudioTab()
        };
    }

    private UIElement BuildFrameTab()
    {
        var stack = new StackPanel();
        stack.Children.Add(SectionLabel("一键成片预设"));
        var presetsGrid = new UniformGrid { Columns = 2, Margin = new Thickness(0, 0, 0, 10) };
        foreach (RecordingStudioPreset preset in Enum.GetValues<RecordingStudioPreset>())
        {
            var p = preset;
            var btn = FlatChipButton(RecordingStudioMath.PresetTitle(p), active: false);
            btn.Margin = new Thickness(0, 0, 5, 5);
            btn.Click += (_, _) => Mutate(s => s.ApplyPreset(p));
            presetsGrid.Children.Add(btn);
        }
        stack.Children.Add(presetsGrid);

        stack.Children.Add(SectionLabel("背景材质"));
        var swatches = new UniformGrid { Columns = 3, Margin = new Thickness(0, 0, 0, 10) };
        foreach (RecordingStudioBackdrop bd in Enum.GetValues<RecordingStudioBackdrop>())
        {
            var backdrop = bd;
            bool selected = currentSettings.Backdrop == backdrop && !currentSettings.IsVideoIdentity;
            var rgb = RecordingStudioMath.BackdropGradientRgb(backdrop);
            var grad = new LinearGradientBrush(FromRgb(rgb[0]), FromRgb(rgb[^1]), 45);
            var card = new Border
            {
                Height = 30, CornerRadius = new CornerRadius(7), Background = grad,
                BorderBrush = selected ? SnapTheme.Brush(0x0a84ffu) : (isDark ? SnapTheme.Brush(0xffffffu, 45) : SnapTheme.Brush(0x0f172au, 35)),
                BorderThickness = new Thickness(selected ? 2 : 1)
            };
            if (backdrop == RecordingStudioBackdrop.BlurSelf)
                card.Child = new TextBlock { Text = "虚化", FontSize = 10, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            var cell = new StackPanel { Margin = new Thickness(0, 0, 5, 6), Cursor = Cursors.Hand };
            cell.Children.Add(card);
            cell.Children.Add(new TextBlock
            {
                Text = RecordingStudioMath.BackdropTitle(backdrop), FontSize = 9.5, Foreground = palette.Muted,
                HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 3, 0, 0)
            });
            cell.MouseLeftButtonUp += (_, _) => Mutate(s => s with
            {
                Backdrop = backdrop,
                Padding = s.Padding < 0.01 ? 0.08 : s.Padding,
                CornerRadius = s.CornerRadius < 1 ? 14 : s.CornerRadius,
                ShadowIntensity = s.ShadowIntensity < 0.05 ? 0.55 : s.ShadowIntensity
            });
            swatches.Children.Add(cell);
        }
        stack.Children.Add(swatches);

        stack.Children.Add(SectionLabel("画框细节"));
        stack.Children.Add(SliderRow("留白边距", v => $"{Math.Round(v * 100):0}%", currentSettings.Padding, 0, 0.22,
            v => Mutate(s => s with { Padding = v })));
        stack.Children.Add(SliderRow("画面圆角", v => $"{Math.Round(v):0} px", currentSettings.CornerRadius, 0, 32,
            v => Mutate(s => s with { CornerRadius = v })));
        stack.Children.Add(SliderRow("柔和阴影", v => $"{Math.Round(v * 100):0}%", currentSettings.ShadowIntensity, 0, 1,
            v => Mutate(s => s with { ShadowIntensity = v })));
        return stack;
    }

    private UIElement BuildZoomTab()
    {
        var stack = new StackPanel();
        bool allSelected = currentSettings.Segments.Length > 0 && selectedZoomIds.Count == currentSettings.Segments.Length;
        var selectedSegs = currentSettings.Segments.Where(s => selectedZoomIds.Contains(s.Id)).ToArray();

        stack.Children.Add(ToggleRow("自动缩放镜头", "跟随点击关键帧平滑推拉", currentSettings.AutoZoomEnabled, true,
            v => Mutate(s => s with { AutoZoomEnabled = v })));
        stack.Children.Add(ToggleRow("过渡动态模糊", "推镜过程叠加轻度动感模糊", currentSettings.MotionBlurEnabled, true,
            v => Mutate(s => s with { MotionBlurEnabled = v })));

        // 全局缩放样式卡片
        var globalCard = new StackPanel();
        var globalHdr = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
        if (currentSettings.Segments.Length > 0)
        {
            var applyAllBtn = new Button
            {
                Content = "应用到全部", Height = 20, Padding = new Thickness(7, 0, 7, 0),
                FontSize = 10, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White,
                Background = SnapTheme.Brush(0x6366f1u), BorderThickness = new Thickness(0), Cursor = Cursors.Hand,
                ToolTip = $"将全局倍率一次性应用到全部 {currentSettings.Segments.Length} 个缩放段"
            };
            applyAllBtn.Click += (_, _) => ApplyScaleToAllZoomsRequested?.Invoke(currentSettings.DefaultZoomScale);
            DockPanel.SetDock(applyAllBtn, Dock.Right);
            globalHdr.Children.Add(applyAllBtn);
        }
        globalHdr.Children.Add(new TextBlock { Text = "全局缩放样式", FontSize = 10.5, FontWeight = FontWeights.SemiBold, Foreground = palette.Muted, VerticalAlignment = VerticalAlignment.Center });
        globalCard.Children.Add(globalHdr);

        globalCard.Children.Add(SliderRow("全局倍率", v => $"{v:0.00}×", currentSettings.DefaultZoomScale, 1.2, 2.6, v =>
        {
            Mutate(s =>
            {
                var updated = s with { DefaultZoomScale = v };
                if (s.Segments.Length > 0 && selectedZoomIds.Count == s.Segments.Length)
                    updated = updated with { AutoZoomEnabled = true, ZoomSegments = s.Segments.Select(seg => seg with { Scale = v }).ToArray() };
                return updated;
            });
        }));

        globalCard.Children.Add(new TextBlock { Text = "推镜风格", FontSize = 10, Foreground = palette.Muted, Margin = new Thickness(0, 0, 0, 4) });
        var easingGrid = new UniformGrid { Columns = 3, Margin = new Thickness(0, 0, 0, 7) };
        foreach (RecordingZoomEasing easing in Enum.GetValues<RecordingZoomEasing>())
        {
            var eVal = easing;
            var btn = FlatChipButton(RecordingStudioMath.EasingTitle(eVal), active: currentSettings.ZoomEasing == eVal, accentRgb: 0x6366f1u);
            btn.Margin = new Thickness(0, 0, 4, 0);
            btn.Click += (_, _) => Mutate(s => s with { ZoomEasing = eVal });
            easingGrid.Children.Add(btn);
        }
        globalCard.Children.Add(easingGrid);

        globalCard.Children.Add(new TextBlock { Text = "过渡速度", FontSize = 10, Foreground = palette.Muted, Margin = new Thickness(0, 0, 0, 4) });
        var speedGrid = new UniformGrid { Columns = 3 };
        foreach (var (lbl, dur) in new[] { ("干脆", 0.22), ("标准", 0.38), ("电影", 0.56) })
        {
            double d = dur;
            var btn = FlatChipButton(lbl, active: Math.Abs(currentSettings.ZoomRampDuration - d) < 0.05, accentRgb: 0x6366f1u);
            btn.Margin = new Thickness(0, 0, 4, 0);
            btn.Click += (_, _) => Mutate(s => s with { ZoomRampDuration = d });
            speedGrid.Children.Add(btn);
        }
        globalCard.Children.Add(speedGrid);

        stack.Children.Add(new Border
        {
            Background = isDark ? SnapTheme.Brush(0xffffffu, 12) : SnapTheme.Brush(0x0f172au, 10),
            CornerRadius = new CornerRadius(9), Padding = new Thickness(8), Margin = new Thickness(0, 0, 0, 9),
            Child = globalCard
        });

        var addBtn = PrimaryActionButton("在当前时刻加缩放点", "zoom", 0x6366f1u);
        addBtn.Click += (_, _) => AddZoomRequested?.Invoke();
        stack.Children.Add(addBtn);

        if (selectedSegs.Length > 1)
        {
            double avg = selectedSegs.Average(s => s.Scale);
            var cardStack = new StackPanel();
            var header = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
            var del = new Button
            {
                Content = "删除所选", Height = 20, Padding = new Thickness(6, 0, 6, 0),
                Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                Foreground = SnapTheme.Brush(0xef4444u), FontSize = 10.5, FontWeight = FontWeights.SemiBold,
                Cursor = Cursors.Hand, ToolTip = "删除所选缩放段 (Delete / Backspace)"
            };
            del.Click += (_, _) => DeleteSelectedZoomsRequested?.Invoke();
            DockPanel.SetDock(del, Dock.Right);
            header.Children.Add(del);
            header.Children.Add(new TextBlock { Text = $"已选中 {selectedSegs.Length} 个镜头", FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = palette.Foreground, VerticalAlignment = VerticalAlignment.Center });
            cardStack.Children.Add(header);

            cardStack.Children.Add(SliderRow("批量放大倍率", v => $"{v:0.00}×", avg, 1.2, 2.6,
                v => ApplyScaleToSelectedZoomsRequested?.Invoke(v)));
            cardStack.Children.Add(new TextBlock
            {
                Text = "按 Delete / Backspace 直接删除所选 · Ctrl+Z 撤销",
                FontSize = 9.5, Foreground = palette.Muted, TextWrapping = TextWrapping.Wrap
            });
            stack.Children.Add(new Border
            {
                Background = SnapTheme.Brush(0x6366f1u, isDark ? (byte)46 : (byte)28),
                CornerRadius = new CornerRadius(9), Padding = new Thickness(8), Margin = new Thickness(0, 0, 0, 10),
                Child = cardStack
            });
        }
        else
        {
            var selected = selectedSegs.FirstOrDefault() ?? (selectedZoomId != null ? currentSettings.Segments.FirstOrDefault(s => s.Id == selectedZoomId) : null);
            if (selected != null)
            {
                var cardStack = new StackPanel();
                var header = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
                var del = new Button
                {
                    Content = StudioGlyph.Make("trash", 12, SnapTheme.Brush(0xef4444u)),
                    Width = 24, Height = 24, Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                    Cursor = Cursors.Hand, ToolTip = "删除该缩放段 (Delete / Backspace)"
                };
                del.Click += (_, _) => DeleteZoomRequested?.Invoke(selected.Id);
                DockPanel.SetDock(del, Dock.Right);
                header.Children.Add(del);
                header.Children.Add(new TextBlock { Text = "当前选中镜头", FontSize = 11, FontWeight = FontWeights.SemiBold, Foreground = palette.Foreground, VerticalAlignment = VerticalAlignment.Center });
                cardStack.Children.Add(header);

                cardStack.Children.Add(SliderRow("放大倍率", v => $"{v:0.00}×", selected.Scale, 1.2, 2.6, v =>
                    Mutate(s => s with
                    {
                        AutoZoomEnabled = true,
                        ZoomSegments = s.Segments.Select(seg => seg.Id == selected.Id ? seg with { Scale = v } : seg).ToArray()
                    })));
                cardStack.Children.Add(new TextBlock
                {
                    Text = $"焦点 {selected.FocusX * 100:0}%, {selected.FocusY * 100:0}%  ·  {selected.Start:0.0}s–{selected.End:0.0}s",
                    FontSize = 10, Foreground = palette.Muted, Margin = new Thickness(0, 2, 0, 2)
                });
                cardStack.Children.Add(new TextBlock
                {
                    Text = "点击画面重设焦点 · Delete 删除 · Ctrl+A 全选",
                    FontSize = 9.5, Foreground = palette.Muted, TextWrapping = TextWrapping.Wrap
                });
                stack.Children.Add(new Border
                {
                    Background = SnapTheme.Brush(0x6366f1u, isDark ? (byte)42 : (byte)24),
                    CornerRadius = new CornerRadius(9), Padding = new Thickness(8), Margin = new Thickness(0, 0, 0, 10),
                    Child = cardStack
                });
            }
        }

        if (currentSettings.Segments.Length > 0)
        {
            var listHdr = new DockPanel { Margin = new Thickness(0, 2, 0, 6) };
            var clearBtn = new Button
            {
                Content = "清空", Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                Foreground = SnapTheme.Brush(0xef4444u), FontSize = 10.5, Cursor = Cursors.Hand, Margin = new Thickness(6, 0, 0, 0)
            };
            clearBtn.Click += (_, _) => ClearAllZoomsRequested?.Invoke();
            var selectAllBtn = new Button
            {
                Content = allSelected ? "取消全选" : "全选", Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                Foreground = SnapTheme.Brush(0x6366f1u), FontSize = 10.5, FontWeight = FontWeights.Medium, Cursor = Cursors.Hand
            };
            selectAllBtn.Click += (_, _) =>
            {
                if (allSelected) ClearZoomSelectionRequested?.Invoke();
                else SelectAllZoomsRequested?.Invoke();
            };
            DockPanel.SetDock(clearBtn, Dock.Right);
            DockPanel.SetDock(selectAllBtn, Dock.Right);
            listHdr.Children.Add(clearBtn);
            listHdr.Children.Add(selectAllBtn);
            listHdr.Children.Add(new TextBlock { Text = $"镜头关键帧 ({currentSettings.Segments.Length})", FontSize = 10.5, FontWeight = FontWeights.SemiBold, Foreground = palette.Muted, VerticalAlignment = VerticalAlignment.Center });
            stack.Children.Add(listHdr);

            foreach (var seg in currentSettings.Segments)
            {
                var item = seg;
                bool active = selectedZoomIds.Contains(item.Id) || selectedZoomId == item.Id;
                var row = new DockPanel();
                var delItem = new Button
                {
                    Content = StudioGlyph.Make("trash", 10.5, palette.Muted),
                    Width = 18, Height = 18, Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                    Cursor = Cursors.Hand, ToolTip = "删除该缩放段"
                };
                delItem.Click += (_, e) => { e.Handled = true; DeleteZoomRequested?.Invoke(item.Id); };
                var timeTxt = new TextBlock { Text = $"{item.Start:0.0}s", FontSize = 10, Foreground = palette.Muted, Margin = new Thickness(4, 0, 4, 0), VerticalAlignment = VerticalAlignment.Center };
                DockPanel.SetDock(delItem, Dock.Right);
                DockPanel.SetDock(timeTxt, Dock.Right);
                row.Children.Add(delItem);
                row.Children.Add(timeTxt);
                row.Children.Add(new TextBlock
                {
                    Text = $"{item.Scale:0.0}× · {item.Label}", FontSize = 11,
                    FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal,
                    Foreground = palette.Foreground, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center
                });
                var pill = new Border
                {
                    Background = active ? SnapTheme.Brush(0x6366f1u, 58) : (isDark ? SnapTheme.Brush(0xffffffu, 12) : SnapTheme.Brush(0x0f172au, 10)),
                    CornerRadius = new CornerRadius(7), Padding = new Thickness(8, 5, 5, 5), Margin = new Thickness(0, 0, 0, 4),
                    Cursor = Cursors.Hand, Child = row
                };
                pill.MouseLeftButtonUp += (_, _) => SelectZoomRequested?.Invoke(
                    item.Id,
                    (Keyboard.Modifiers & ModifierKeys.Control) != 0,
                    (Keyboard.Modifiers & ModifierKeys.Shift) != 0);
                stack.Children.Add(pill);
            }
        }
        return stack;
    }

    private UIElement BuildAnnotateTab()
    {
        var stack = new StackPanel();
        var card = new StackPanel();
        var titleRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 4) };
        var shield = StudioGlyph.Make("shield", 13, SnapTheme.Brush(0xf97316u));
        if (shield is FrameworkElement fe) fe.Margin = new Thickness(0, 0, 5, 0);
        titleRow.Children.Add(shield);
        titleRow.Children.Add(new TextBlock { Text = "本地智能隐私脱敏", FontSize = 11.5, FontWeight = FontWeights.SemiBold, Foreground = palette.Foreground });
        card.Children.Add(titleRow);
        card.Children.Add(new TextBlock
        {
            Text = "本地抽帧识别手机号、邮箱、Token、密钥与人脸，自动生成按时段遮罩。",
            FontSize = 10, Foreground = palette.Muted, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 8)
        });
        var scanBtn = PrimaryActionButton(scanningPrivacy ? "正在本地扫描…" : "一键扫描敏感信息", "shield", 0xf97316u);
        scanBtn.IsEnabled = !scanningPrivacy;
        scanBtn.Click += (_, _) => SmartPrivacyRequested?.Invoke();
        card.Children.Add(scanBtn);
        if (!string.IsNullOrEmpty(privacyMessage))
            card.Children.Add(new TextBlock { Text = privacyMessage, FontSize = 10, Foreground = palette.Muted, TextWrapping = TextWrapping.Wrap });

        stack.Children.Add(new Border
        {
            Background = isDark ? SnapTheme.Brush(0xffffffu, 12) : SnapTheme.Brush(0x0f172au, 10),
            CornerRadius = new CornerRadius(9), Padding = new Thickness(9), Margin = new Thickness(0, 0, 0, 10),
            Child = card
        });

        stack.Children.Add(SectionLabel($"时间轴标注 ({currentMarks.Length})"));
        if (currentMarks.Length == 0)
        {
            stack.Children.Add(new TextBlock
            {
                Text = "在顶部工具条选择箭头、方框、文字或打码，在画面上拖动即可添加时段标注。",
                FontSize = 10, Foreground = palette.Muted, TextWrapping = TextWrapping.Wrap
            });
        }
        else
        {
            for (int i = 0; i < currentMarks.Length; i++)
            {
                int idx = i;
                var m = currentMarks[i];
                bool active = idx == selectedMarkIndex;
                string title = RecordingMarkupEditor.Tools.FirstOrDefault(t => t.Kind == m.Shape.Tool).Title ?? "标注";
                if (!string.IsNullOrWhiteSpace(m.Shape.Text)) title += " · " + m.Shape.Text;
                var row = new DockPanel();
                var del = new Button
                {
                    Content = StudioGlyph.Make("trash", 11, palette.Muted),
                    Width = 20, Height = 20, Background = Brushes.Transparent, BorderThickness = new Thickness(0),
                    Cursor = Cursors.Hand, ToolTip = "删除标注"
                };
                del.Click += (_, e) => { e.Handled = true; DeleteMarkRequested?.Invoke(idx); };
                DockPanel.SetDock(del, Dock.Right);
                var rangeTxt = new TextBlock { Text = $"{m.Start:0.0}–{m.End:0.0}s", FontSize = 9.5, Foreground = palette.Muted, Margin = new Thickness(4, 0, 4, 0), VerticalAlignment = VerticalAlignment.Center };
                DockPanel.SetDock(rangeTxt, Dock.Right);
                row.Children.Add(del);
                row.Children.Add(rangeTxt);
                row.Children.Add(new TextBlock
                {
                    Text = title, FontSize = 11, FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal,
                    Foreground = palette.Foreground, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center
                });
                var pill = new Border
                {
                    Background = active ? SnapTheme.Brush(0x0a84ffu, 52) : (isDark ? SnapTheme.Brush(0xffffffu, 12) : SnapTheme.Brush(0x0f172au, 10)),
                    CornerRadius = new CornerRadius(7), Padding = new Thickness(8, 5, 6, 5), Margin = new Thickness(0, 0, 0, 4),
                    Cursor = Cursors.Hand, Child = row
                };
                pill.MouseLeftButtonUp += (_, _) => SelectMarkRequested?.Invoke(idx);
                stack.Children.Add(pill);
            }
        }
        return stack;
    }

    private UIElement BuildAudioTab()
    {
        var stack = new StackPanel();
        var audio = currentSettings.AudioEdits;
        var statusRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 10) };
        statusRow.Children.Add(new System.Windows.Shapes.Ellipse
        {
            Width = 7, Height = 7, Margin = new Thickness(0, 0, 6, 0), VerticalAlignment = VerticalAlignment.Center,
            Fill = hasAudio ? SnapTheme.Brush(0x10b981u) : palette.Muted
        });
        statusRow.Children.Add(new TextBlock
        {
            Text = hasAudio ? "已检测到录屏音轨" : "此录屏无音频轨道",
            FontSize = 11, Foreground = palette.Muted
        });
        stack.Children.Add(statusRow);

        stack.Children.Add(ToggleRow("导出静音", "导出 MP4 时移除全部音轨", audio.IsMuted, hasAudio,
            v => Mutate(s => s with { Audio = s.AudioEdits with { IsMuted = v } })));

        var gainRow = SliderRow("主音量增益", v => $"{Math.Round(v):0}%", audio.VolumePercent, 0, 200,
            v => Mutate(s => s with { Audio = s.AudioEdits with { VolumePercent = (int)Math.Round(v) } }));
        gainRow.IsEnabled = hasAudio && !audio.IsMuted;
        gainRow.Opacity = gainRow.IsEnabled ? 1 : 0.45;
        stack.Children.Add(gainRow);

        stack.Children.Add(ToggleRow("立体声转单声道", "修复单侧麦克风偏声道问题", audio.ConvertToMono, hasAudio && !audio.IsMuted,
            v => Mutate(s => s with { Audio = s.AudioEdits with { ConvertToMono = v } })));
        return stack;
    }

    private TextBlock SectionLabel(string title) => new()
    {
        Text = title, FontSize = 10.5, FontWeight = FontWeights.SemiBold,
        Foreground = palette.Muted, Margin = new Thickness(0, 2, 0, 6)
    };

    private Button FlatChipButton(string title, bool active, uint accentRgb = 0x0a84ffu) => new()
    {
        Content = title, Height = 26, FontSize = 11, Cursor = Cursors.Hand,
        FontWeight = active ? FontWeights.SemiBold : FontWeights.Medium,
        Foreground = active ? Brushes.White : palette.Foreground,
        Background = active ? SnapTheme.Brush(accentRgb) : (isDark ? SnapTheme.Brush(0xffffffu, 16) : SnapTheme.Brush(0x0f172au, 12)),
        BorderBrush = isDark ? SnapTheme.Brush(0xffffffu, 22) : SnapTheme.Brush(0x0f172au, 18),
        BorderThickness = new Thickness(1)
    };

    private Button PrimaryActionButton(string title, string iconKind, uint accentRgb)
    {
        var sp = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
        var icon = StudioGlyph.Make(iconKind, 12, Brushes.White);
        if (icon is FrameworkElement fe) fe.Margin = new Thickness(0, 0, 5, 0);
        sp.Children.Add(icon);
        sp.Children.Add(new TextBlock { Text = title, FontSize = 11.5, FontWeight = FontWeights.SemiBold, Foreground = Brushes.White });
        return new Button
        {
            Content = sp, Height = 29, Margin = new Thickness(0, 0, 0, 10), Cursor = Cursors.Hand,
            Background = SnapTheme.Brush(accentRgb), Foreground = Brushes.White, BorderThickness = new Thickness(0)
        };
    }

    private FrameworkElement SliderRow(string label, Func<double, string> formatValue, double value, double min, double max, Action<double> onChanged)
    {
        var box = new StackPanel { Margin = new Thickness(0, 0, 0, 8) };
        var top = new DockPanel();
        var readout = new TextBlock { Text = formatValue(value), FontSize = 10.5, FontFamily = new FontFamily("Consolas"), Foreground = palette.Muted };
        DockPanel.SetDock(readout, Dock.Right);
        top.Children.Add(readout);
        top.Children.Add(new TextBlock { Text = label, FontSize = 11, Foreground = palette.Foreground });
        var slider = new Slider { Minimum = min, Maximum = max, Value = value, IsMoveToPointEnabled = true, Margin = new Thickness(0, 2, 0, 0) };
        slider.PreviewMouseLeftButtonDown += (_, _) => draggingSlider = true;
        slider.PreviewMouseLeftButtonUp += (_, _) => draggingSlider = false;
        slider.LostMouseCapture += (_, _) => draggingSlider = false;
        slider.ValueChanged += (_, e) =>
        {
            readout.Text = formatValue(e.NewValue);
            bool prev = draggingSlider;
            draggingSlider = true;
            try { onChanged(e.NewValue); }
            finally { draggingSlider = prev; }
        };
        box.Children.Add(top);
        box.Children.Add(slider);
        return box;
    }

    private FrameworkElement ToggleRow(string title, string subtitle, bool value, bool enabled, Action<bool> onChanged)
    {
        var check = new CheckBox { IsChecked = value, VerticalAlignment = VerticalAlignment.Center, IsEnabled = enabled };
        check.Checked += (_, _) => onChanged(true);
        check.Unchecked += (_, _) => onChanged(false);
        var text = new StackPanel();
        text.Children.Add(new TextBlock { Text = title, FontSize = 11, FontWeight = FontWeights.Medium, Foreground = palette.Foreground });
        text.Children.Add(new TextBlock { Text = subtitle, FontSize = 9.5, Foreground = palette.Muted });
        var row = new DockPanel();
        DockPanel.SetDock(check, Dock.Right);
        row.Children.Add(check);
        row.Children.Add(text);
        return new Border
        {
            Background = isDark ? SnapTheme.Brush(0xffffffu, 12) : SnapTheme.Brush(0x0f172au, 10),
            CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 6, 8, 6), Margin = new Thickness(0, 0, 0, 7),
            Opacity = enabled ? 1 : 0.5, Child = row
        };
    }

    private static Color FromRgb(uint rgb) =>
        Color.FromRgb((byte)((rgb >> 16) & 0xFF), (byte)((rgb >> 8) & 0xFF), (byte)(rgb & 0xFF));
}
