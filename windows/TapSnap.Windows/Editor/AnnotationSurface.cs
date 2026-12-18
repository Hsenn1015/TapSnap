using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace TapSnap.Windows;

internal enum PrivacyBadgeActionKind { PeekMask, ReleaseMask, ApproveCandidate, IgnoreCandidate }
internal sealed record PrivacyBadgeAction(PrivacyBadgeActionKind Kind, int MaskIndex, Guid? CandidateId);
internal sealed record PrivacyBadgeHit(Rect PillRect, int MaskIndex, Rect PrimaryRect, PrivacyBadgeAction Primary,
                                       Rect SecondaryRect, PrivacyBadgeAction Secondary);

internal sealed class AnnotationSurface : FrameworkElement
{
    private readonly BitmapSource image;
    private readonly PrivacyMaskDrawing privacyMasks;
    private readonly Rect imageRect;
    private readonly Brush backdrop;
    private readonly List<PrivacyBadgeHit> activeBadges = new();
    internal const double Padding = 6;
    internal bool InPlace { get; set; }
    private double CanvasPadding => InPlace ? 0 : Padding;
    internal IReadOnlyList<Annotation> Items { get; set; } = Array.Empty<Annotation>();
    internal IReadOnlyList<PendingRedaction> Candidates { get; set; } = Array.Empty<PendingRedaction>();
    internal Annotation? Draft { get; set; }
    internal int Selected { get; set; } = -1;
    internal int Editing { get; set; } = -1;
    internal int HoveredMask { get; set; } = -1;
    internal int PeekingMask { get; set; } = -1;
    internal DateTime? RevealBadgesUntil { get; set; }
    internal Rect? Crop { get; set; }
    internal Rect? DraftCrop { get; set; }
    internal bool IsCropping { get; set; }
    internal Guid? SelectedCandidate { get; set; }
    internal double? ZoomScale { get; private set; }
    internal double Scale { get; private set; } = 1;
    internal Point Origin { get; private set; }
    internal Rect ImageRect => imageRect;

    internal PrivacyBadgeAction? HitBadgeAction(Point imagePoint)
    {
        for (int i = activeBadges.Count - 1; i >= 0; i--)
        {
            var badge = activeBadges[i];
            if (badge.PrimaryRect.Contains(imagePoint)) return badge.Primary;
            if (badge.SecondaryRect.Contains(imagePoint)) return badge.Secondary;
        }
        return null;
    }

    internal int HitBadgeMaskIndex(Point imagePoint)
    {
        double pad = 3 / Math.Max(Scale, 0.1);
        for (int i = activeBadges.Count - 1; i >= 0; i--)
        {
            var badge = activeBadges[i];
            if (badge.MaskIndex >= 0)
            {
                Rect expanded = badge.PillRect;
                expanded.Inflate(pad, pad);
                if (expanded.Contains(imagePoint)) return badge.MaskIndex;
            }
        }
        return -1;
    }

    public AnnotationSurface(BitmapSource image, Brush backdrop)
    {
        this.image = image;
        this.backdrop = backdrop;
        privacyMasks = new PrivacyMaskDrawing(image);
        imageRect = new Rect(0, 0, image.PixelWidth, image.PixelHeight);
        Focusable = true;
        ClipToBounds = true;
    }

    internal Point ToImage(Point point)
    {
        return new Point((point.X - Origin.X) / Scale, (point.Y - Origin.Y) / Scale);
    }

    internal Point ToWindow(Point point)
    {
        return new Point(Origin.X + point.X * Scale, Origin.Y + point.Y * Scale);
    }

    protected override Size ArrangeOverride(Size size)
    {
        double scale = ZoomScale ?? FitScale(size);
        var origin = new Point((size.Width - imageRect.Width * scale) / 2, (size.Height - imageRect.Height * scale) / 2);
        if (scale != Scale || origin != Origin) InvalidateVisual();
        Scale = scale;
        Origin = origin;
        return size;
    }

    internal double FitScale(Size size) => Math.Max(0.001, Math.Min((size.Width - 2 * CanvasPadding) / imageRect.Width,
                                                                   (size.Height - 2 * CanvasPadding) / imageRect.Height));

    internal void SetZoom(double? scale)
    {
        ZoomScale = scale;
        InvalidateArrange();
    }

    protected override void OnRender(DrawingContext context)
    {
        context.DrawRectangle(backdrop, null, new Rect(new Point(), RenderSize));
        context.PushTransform(new TranslateTransform(Origin.X, Origin.Y));
        context.PushTransform(new ScaleTransform(Scale, Scale));
        context.PushClip(new RectangleGeometry(imageRect));
        DrawDocument(context, preview: true);
        if ((DraftCrop ?? Crop) is Rect crop && crop.Width > 0 && crop.Height > 0)
        {
            if (IsCropping)
            {
                var remainder = new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(imageRect), new RectangleGeometry(crop));
                context.DrawGeometry(AnnotationDrawing.Brush(Colors.Black, 0.45), null, remainder);
                DrawHandles(context, crop);
            }
            else
            {
                var outline = new Pen(AnnotationDrawing.Brush(Color.FromRgb(60, 146, 255), 0.8), 1 / Scale) { DashStyle = DashStyles.Dash };
                context.DrawRectangle(null, outline, crop);
            }
        }

        if (Selected >= 0 && Selected != Editing && Selected < Items.Count && Items[Selected].Tool != AnnotationTool.Number)
            DrawHandles(context, SelectionBounds(Items[Selected]));

        activeBadges.Clear();
        if (PeekingMask >= 0 && PeekingMask < Items.Count && Items[PeekingMask].IsPrivacyMask)
        {
            var peekPen = new Pen(AnnotationDrawing.Brush(Color.FromRgb(14, 165, 233), 0.9), 1.5 / Scale);
            context.DrawRectangle(null, peekPen, Items[PeekingMask].Bounds);
        }

        foreach (PendingRedaction candidate in Candidates)
        {
            bool selected = candidate.Id == SelectedCandidate;
            var pen = new Pen(Brushes.DarkOrange, (selected ? 2 : 1.2) / Scale) { DashStyle = DashStyles.Dash };
            context.DrawRectangle(AnnotationDrawing.Brush(Colors.Orange, 0.08), pen, candidate.Bounds);
            DrawFloatingBadge(context, candidate.Bounds, PrivacyMaskDrawing.ShortLabel(candidate.Label),
                Color.FromRgb(245, 158, 11), Color.FromRgb(255, 251, 235), Color.FromRgb(146, 64, 14),
                "✓", new PrivacyBadgeAction(PrivacyBadgeActionKind.ApproveCandidate, -1, candidate.Id),
                "×", new PrivacyBadgeAction(PrivacyBadgeActionKind.IgnoreCandidate, -1, candidate.Id),
                maskIndex: -1);
        }

        bool revealing = RevealBadgesUntil is DateTime until && until > DateTime.UtcNow;
        for (int i = 0; i < Items.Count; i++)
        {
            Annotation item = Items[i];
            if (!item.IsPrivacyMask) continue;
            bool isActive = i == HoveredMask || i == Selected || i == PeekingMask;
            bool hasLabel = !string.IsNullOrWhiteSpace(item.Text);
            if (!isActive && !(revealing && hasLabel)) continue;
            string shortLabel = PrivacyMaskDrawing.ShortLabel(item.Text);
            var (accent, fill, fg) = BadgeColors(shortLabel);
            DrawFloatingBadge(context, item.Bounds, shortLabel, accent, fill, fg,
                "👁", new PrivacyBadgeAction(PrivacyBadgeActionKind.PeekMask, i, null),
                "×", new PrivacyBadgeAction(PrivacyBadgeActionKind.ReleaseMask, i, null),
                maskIndex: i);
        }

        context.Pop();
        context.Pop();
        context.Pop();
    }

    private static (Color Accent, Color Fill, Color Text) BadgeColors(string shortLabel) => shortLabel switch
    {
        "密钥" or "密码" or "Cookie" or "验证码" =>
            (Color.FromRgb(245, 158, 11), Color.FromRgb(255, 251, 235), Color.FromRgb(180, 83, 9)),
        "手机号" or "座机" or "身份证" or "银行卡" =>
            (Color.FromRgb(244, 63, 94), Color.FromRgb(255, 241, 242), Color.FromRgb(190, 18, 60)),
        _ =>
            (Color.FromRgb(99, 102, 241), Color.FromRgb(238, 242, 255), Color.FromRgb(67, 56, 202))
    };

    private void DrawFloatingBadge(DrawingContext context, Rect anchor, string label, Color accent, Color fill, Color textColor,
        string primaryText, PrivacyBadgeAction primaryAction, string secondaryText, PrivacyBadgeAction secondaryAction, int maskIndex)
    {
        double inv = 1.0 / Math.Max(Scale, 0.25);
        double fontSize = 10.5 * inv;
        double pillH = 20 * inv;
        double padX = 6 * inv;
        double dotSize = 5.5 * inv;
        double gap = 4 * inv;
        double btnW = 16 * inv;
        var typeface = new Typeface(new FontFamily("Microsoft YaHei UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal);
        var fgBrush = AnnotationDrawing.Brush(textColor);
        var labelFt = new FormattedText(label, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, fontSize, fgBrush, 1.0);
        double labelW = Math.Ceiling(labelFt.Width);
        double pillW = padX + dotSize + gap + labelW + gap * 1.6 + btnW * 2 + padX * 0.6;

        double margin = 4 * inv;
        double aboveY = anchor.Top - pillH - margin;
        double y = aboveY >= 2 * inv ? aboveY : Math.Min(imageRect.Height - pillH - 2 * inv, anchor.Bottom + margin);
        double x = Math.Min(Math.Max(2 * inv, anchor.Left), Math.Max(2 * inv, imageRect.Width - pillW - 2 * inv));
        var pillRect = new Rect(x, y, pillW, pillH);

        var borderPen = new Pen(AnnotationDrawing.Brush(accent, 0.48), 1 * inv);
        context.DrawRoundedRectangle(AnnotationDrawing.Brush(fill, 0.96), borderPen, pillRect, pillH / 2, pillH / 2);

        double dotCenterX = pillRect.Left + padX + dotSize / 2;
        double dotCenterY = pillRect.Top + pillH / 2;
        context.DrawEllipse(AnnotationDrawing.Brush(accent), null, new Point(dotCenterX, dotCenterY), dotSize / 2, dotSize / 2);

        double labelX = pillRect.Left + padX + dotSize + gap;
        context.DrawText(labelFt, new Point(labelX, pillRect.Top + (pillH - labelFt.Height) / 2));

        double sepX = labelX + labelW + gap * 0.7;
        context.DrawLine(new Pen(AnnotationDrawing.Brush(accent, 0.28), 1 * inv),
            new Point(sepX, pillRect.Top + 4 * inv), new Point(sepX, pillRect.Bottom - 4 * inv));

        var primaryRect = new Rect(sepX + 2 * inv, pillRect.Top, btnW, pillH);
        var secondaryRect = new Rect(primaryRect.Right, pillRect.Top, btnW, pillH);
        bool isPeekingThis = maskIndex >= 0 && maskIndex == PeekingMask;
        if (isPeekingThis)
        {
            var activeBox = primaryRect;
            activeBox.Inflate(-1 * inv, -2.5 * inv);
            context.DrawRoundedRectangle(AnnotationDrawing.Brush(Color.FromRgb(14, 165, 233), 0.22), null,
                activeBox, activeBox.Height / 2, activeBox.Height / 2);
        }
        var primaryBrush = isPeekingThis ? AnnotationDrawing.Brush(Color.FromRgb(2, 132, 199)) : fgBrush;
        var primaryFt = new FormattedText(primaryText, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, 10.5 * inv, primaryBrush, 1.0);
        var secondaryFt = new FormattedText(secondaryText, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, typeface, 11.5 * inv,
            AnnotationDrawing.Brush(textColor, 0.85), 1.0);
        context.DrawText(primaryFt, new Point(primaryRect.X + (primaryRect.Width - primaryFt.Width) / 2,
            primaryRect.Y + (primaryRect.Height - primaryFt.Height) / 2));
        context.DrawText(secondaryFt, new Point(secondaryRect.X + (secondaryRect.Width - secondaryFt.Width) / 2,
            secondaryRect.Y + (secondaryRect.Height - secondaryFt.Height) / 2));

        activeBadges.Add(new PrivacyBadgeHit(pillRect, maskIndex, primaryRect, primaryAction, secondaryRect, secondaryAction));
    }

    internal BitmapSource Render(bool crop)
    {
        var width = image.PixelWidth;
        var height = image.PixelHeight;
        double dpiX = InPlace && image.DpiX > 0 ? image.DpiX : 96;
        double dpiY = InPlace && image.DpiY > 0 ? image.DpiY : 96;
        var visual = new DrawingVisual();
        using (var context = visual.RenderOpen())
        {
            // 标注坐标以原图像素为单位。抵消渲染目标的 DPI 缩放，同时保留截图的显示尺寸。
            context.PushTransform(new ScaleTransform(96 / dpiX, 96 / dpiY));
            DrawDocument(context, preview: false);
            context.Pop();
        }
        var result = new RenderTargetBitmap(width, height, dpiX, dpiY, PixelFormats.Pbgra32);
        result.Render(visual);
        result.Freeze();
        if (!crop || Crop is not Rect requested) return result;
        Rect selection = privacyMasks.IntegralBounds(requested);
        if (selection.IsEmpty || selection.Width == 0 || selection.Height == 0) return result;
        return Images.CropDetached(result, new Int32Rect(
            (int)selection.X, (int)selection.Y, (int)selection.Width, (int)selection.Height));
    }

    private void DrawDocument(DrawingContext context, bool preview)
    {
        var visible = Items.Where((_, index) => !preview || (index != Editing && index != PeekingMask));
        if (preview && Draft is Annotation draft) visible = visible.Append(draft);
        Annotation[] annotations = visible.ToArray();
        Annotation[] masks = annotations.Where(item => item.IsPrivacyMask).ToArray();
        Rect[] bounds = masks.Select(mask => privacyMasks.IntegralBounds(mask.Bounds))
            .Where(rect => !rect.IsEmpty && rect.Width > 0 && rect.Height > 0).ToArray();
        BitmapSource effectSource = annotations.Any(item => item.Tool is AnnotationTool.Mosaic or AnnotationTool.Magnifier)
            ? privacyMasks.SourceForEffects(bounds)
            : image;
        if (ReferenceEquals(effectSource, image)) privacyMasks.UpdateMasks(bounds);
        context.DrawImage(image, imageRect);
        foreach (Annotation item in annotations.Where(item => !item.IsPrivacyMask))
            AnnotationDrawing.Draw(context, item, effectSource, imageRect);
        foreach (Annotation mask in masks) privacyMasks.Draw(context, mask);
    }

    internal Rect SelectionBounds(Annotation item)
    {
        Rect bounds = item.Bounds;
        if (bounds.Width < 1 || bounds.Height < 1) bounds.Inflate(1 / Scale, 1 / Scale);
        return bounds;
    }

    internal AnnotationHandle? HitHandle(Annotation item, Point point) => HitHandle(SelectionBounds(item), point);

    internal AnnotationHandle? HitHandle(Rect bounds, Point point)
    {
        double baseTol = 6.5 / Scale;
        double minSide = Math.Min(bounds.Width, bounds.Height);
        // 避免矮小的文本框中间区域被上下缩放手柄吞掉，留出充足的拖动移动热区。
        double tolerance = minSide > 0 ? Math.Max(3.5 / Scale, Math.Min(baseTol, minSide * 0.24)) : baseTol;
        return Handles.Select(handle => (Handle: handle, Distance: (handle.Position(bounds) - point).Length))
            .Where(item => item.Distance <= tolerance).OrderBy(item => item.Distance)
            .Select(item => (AnnotationHandle?)item.Handle).FirstOrDefault();
    }

    private void DrawHandles(DrawingContext context, Rect bounds)
    {
        if (bounds.IsEmpty) return;
        var ink = AnnotationDrawing.Brush(Color.FromRgb(60, 146, 255));
        var pen = new Pen(ink, 1 / Scale) { DashStyle = DashStyles.Dash };
        context.DrawRectangle(null, pen, bounds);
        var handlePen = new Pen(ink, 1 / Scale);
        double radius = 3 / Scale;
        foreach (AnnotationHandle handle in Handles)
        {
            Point point = handle.Position(bounds);
            context.DrawRoundedRectangle(Brushes.White, handlePen,
                new Rect(point.X - radius, point.Y - radius, radius * 2, radius * 2), 1, 1);
        }
    }

    private static readonly AnnotationHandle[] Handles =
    [
        new(-1, -1), new(0, -1), new(1, -1), new(-1, 0), new(1, 0),
        new(-1, 1), new(0, 1), new(1, 1)
    ];
}

internal readonly record struct AnnotationHandle(int X, int Y)
{
    public Point Position(Rect bounds) => new(bounds.Left + (X + 1) * bounds.Width / 2,
        bounds.Top + (Y + 1) * bounds.Height / 2);

    public Cursor RotationFreeCursor => (X, Y) switch
    {
        (0, _) => Cursors.SizeNS, (_, 0) => Cursors.SizeWE,
        _ when X == Y => Cursors.SizeNWSE, _ => Cursors.SizeNESW
    };

    public Rect Resize(Rect bounds, Vector delta)
    {
        double left = X < 0 ? Math.Min(bounds.Left + delta.X, bounds.Right - 1) : bounds.Left;
        double right = X > 0 ? Math.Max(bounds.Right + delta.X, left + 1) : bounds.Right;
        double top = Y < 0 ? Math.Min(bounds.Top + delta.Y, bounds.Bottom - 1) : bounds.Top;
        double bottom = Y > 0 ? Math.Max(bounds.Bottom + delta.Y, top + 1) : bounds.Bottom;
        return new Rect(new Point(left, top), new Point(right, bottom));
    }
}

internal sealed record PendingRedaction(Guid Id, string Label, Rect Bounds);
