using System;
using System.Globalization;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace TapSnap.Windows;

/// 将剪贴板纯文本渲染为高分圆角贴图卡片，复用现有贴图窗口、阴影、缩放与分组体系。
internal static class PinTextRenderer
{
    private const double HorizontalPadding = 16;
    private const double VerticalPadding = 13;
    private const double MinimumWidth = 120;
    private const double MaximumWidth = 460;
    private const double MaximumHeight = 520;
    private const double CornerRadius = 10;
    private const double FontSize = 13.5;

    public static BitmapSource? Render(string text, bool isDark, double scale = 2.0)
    {
        if (string.IsNullOrWhiteSpace(text)) return null;
        double clampedScale = Math.Clamp(double.IsFinite(scale) ? scale : 2.0, 1.0, 3.0);

        var typeface = new Typeface(
            new FontFamily("Microsoft YaHei UI, Segoe UI"),
            FontStyles.Normal,
            FontWeights.Regular,
            FontStretches.Normal);
        var textBrush = new SolidColorBrush(isDark
            ? Color.FromRgb(0xED, 0xF2, 0xF7)
            : Color.FromRgb(0x17, 0x1C, 0x24));
        textBrush.Freeze();

        double maxTextWidth = MaximumWidth - HorizontalPadding * 2;
        double maxTextHeight = MaximumHeight - VerticalPadding * 2;

        // 先按无限宽度测量自然宽度，避免短单号或短命令被拉得过宽。
        var natural = new FormattedText(
            text, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
            typeface, FontSize, textBrush, clampedScale)
        {
            LineHeight = FontSize * 1.45
        };
        double targetTextWidth = Math.Clamp(Math.Ceiling(natural.WidthIncludingTrailingWhitespace),
            MinimumWidth - HorizontalPadding * 2, maxTextWidth);

        var formatted = new FormattedText(
            text, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight,
            typeface, FontSize, textBrush, clampedScale)
        {
            LineHeight = FontSize * 1.45,
            MaxTextWidth = targetTextWidth,
            MaxTextHeight = maxTextHeight,
            Trimming = TextTrimming.CharacterEllipsis
        };

        double fittedWidth = Math.Clamp(Math.Ceiling(formatted.WidthIncludingTrailingWhitespace),
            MinimumWidth - HorizontalPadding * 2, maxTextWidth);
        double fittedHeight = Math.Clamp(Math.Ceiling(formatted.Height),
            Math.Ceiling(FontSize * 1.45), maxTextHeight);

        double cardWidth = Math.Ceiling(fittedWidth + HorizontalPadding * 2);
        double cardHeight = Math.Ceiling(fittedHeight + VerticalPadding * 2);
        int pixelWidth = Math.Max(1, (int)Math.Round(cardWidth * clampedScale));
        int pixelHeight = Math.Max(1, (int)Math.Round(cardHeight * clampedScale));

        var fillBrush = new SolidColorBrush(isDark
            ? Color.FromRgb(0x1F, 0x22, 0x2B)
            : Color.FromRgb(0xFC, 0xFD, 0xFF));
        fillBrush.Freeze();
        var borderPen = new Pen(new SolidColorBrush(isDark
            ? Color.FromArgb(0x24, 0xFF, 0xFF, 0xFF)
            : Color.FromArgb(0x1F, 0x00, 0x00, 0x00)), 1);
        borderPen.Freeze();

        var visual = new DrawingVisual();
        using (var context = visual.RenderOpen())
        {
            var cardRect = new Rect(0, 0, cardWidth, cardHeight);
            var strokeRect = new Rect(0.5, 0.5, Math.Max(1, cardWidth - 1), Math.Max(1, cardHeight - 1));
            context.DrawRoundedRectangle(fillBrush, borderPen, strokeRect, CornerRadius, CornerRadius);
            context.PushClip(new RectangleGeometry(cardRect, CornerRadius, CornerRadius));
            context.DrawText(formatted, new Point(HorizontalPadding, VerticalPadding));
            context.Pop();
        }

        var bitmap = new RenderTargetBitmap(pixelWidth, pixelHeight, 96 * clampedScale, 96 * clampedScale, PixelFormats.Pbgra32);
        bitmap.Render(visual);
        bitmap.Freeze();
        return bitmap;
    }
}
