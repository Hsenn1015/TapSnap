using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace TapSnap.Windows;

internal sealed class PrivacyMaskDrawing(BitmapSource source)
{
    private const double Feather = 5;
    private readonly Dictionary<(Rect, MaskStyle, int, Color), (Brush Brush, bool IsDark)> patches = new();
    private Rect[] previousMasks = Array.Empty<Rect>();
    private BitmapSource? coveredImage;

    public static string ShortLabel(string? label)
    {
        string raw = (label ?? "").Trim();
        if (raw.Length == 0) return "脱敏";
        return raw switch
        {
            "内网 IP 和端口" => "内网 IP",
            "Token、API Key 和密钥" => "密钥",
            "大陆手机号" => "手机号",
            "座机号码" => "座机",
            "账号和密码" => "密码",
            "身份证号" => "身份证",
            "银行卡号" => "银行卡",
            "详细地址" => "地址",
            "二维码和条形码" => "二维码",
            _ => raw
        };
    }

    public BitmapSource SourceForEffects(IReadOnlyList<Rect> masks)
    {
        UpdateMasks(masks);
        if (masks.Count == 0) return source;
        if (coveredImage is not null) return coveredImage;

        var visual = new DrawingVisual();
        using (DrawingContext context = visual.RenderOpen())
        {
            context.DrawImage(source, new Rect(0, 0, source.PixelWidth, source.PixelHeight));
            foreach (Rect mask in masks) context.DrawRectangle(Brushes.Black, null, mask);
        }
        var bitmap = new RenderTargetBitmap(source.PixelWidth, source.PixelHeight, 96, 96, PixelFormats.Pbgra32);
        bitmap.Render(visual);
        bitmap.Freeze();
        return coveredImage = bitmap;
    }

    public void UpdateMasks(IReadOnlyList<Rect> masks)
    {
        if (previousMasks.SequenceEqual(masks)) return;
        previousMasks = masks.ToArray();
        coveredImage = null;
        patches.Clear();
    }

    public Rect IntegralBounds(Rect rect)
    {
        var pixelBounds = new Rect(Math.Floor(rect.Left), Math.Floor(rect.Top),
            Math.Ceiling(rect.Right) - Math.Floor(rect.Left), Math.Ceiling(rect.Bottom) - Math.Floor(rect.Top));
        return Rect.Intersect(pixelBounds, new Rect(0, 0, source.PixelWidth, source.PixelHeight));
    }

    public void Draw(DrawingContext context, Annotation mask)
    {
        Rect bounds = IntegralBounds(mask.Bounds);
        if (bounds.IsEmpty || bounds.Width == 0 || bounds.Height == 0) return;
        MaskStyle style = mask.Style.Mask ?? MaskStyle.Frosted;
        var (ink, isDark) = GetPatch(bounds, style, mask.Style.BlockSize, mask.Style.Color);
        double previousOpacity = 0;
        for (int i = 8; i >= 1; i--)
        {
            double progress = i / 9d;
            double expansion = Feather * progress;
            double opacity = 1 - progress * progress * (3 - 2 * progress);
            Rect outline = bounds;
            outline.Inflate(expansion, expansion);
            double radius = Math.Min(Math.Min(expansion * 1.8, Feather), Math.Min(outline.Width, outline.Height) / 2);
            // Composite just the extra opacity needed to match the Mac feather curve.
            context.PushOpacity((opacity - previousOpacity) / (1 - previousOpacity));
            context.DrawRoundedRectangle(ink, null, outline, radius, radius);
            context.Pop();
            previousOpacity = opacity;
        }
        context.PushGuidelineSet(new GuidelineSet([bounds.Left, bounds.Right], [bounds.Top, bounds.Bottom]));
        context.DrawRectangle(ink, null, bounds);
        context.Pop();

        if (style == MaskStyle.Graphite && bounds.Height >= 6)
        {
            context.DrawRectangle(AnnotationDrawing.Brush(Colors.White, 0.14), null,
                new Rect(bounds.Left, bounds.Top, bounds.Width, Math.Min(1.5, bounds.Height * 0.2)));
        }

        if (mask.Style.ShowMaskLabel && bounds.Width >= 30 && bounds.Height >= 11)
        {
            DrawStamp(context, bounds, ShortLabel(mask.Text), isDark);
        }
    }

    private static void DrawStamp(DrawingContext context, Rect bounds, string text, bool isDark)
    {
        double fontSize = Math.Clamp(bounds.Height * 0.54, 7.5, 11);
        Brush fg = isDark
            ? AnnotationDrawing.Brush(Color.FromRgb(242, 247, 255), 0.94)
            : AnnotationDrawing.Brush(Color.FromRgb(46, 61, 86), 0.92);
        Brush pillBg = isDark
            ? AnnotationDrawing.Brush(Color.FromRgb(15, 23, 38), 0.52)
            : AnnotationDrawing.Brush(Colors.White, 0.78);
        var formatted = new FormattedText(
            "🔒 " + text,
            CultureInfo.CurrentUICulture,
            FlowDirection.LeftToRight,
            new Typeface(new FontFamily("Microsoft YaHei UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal),
            fontSize,
            fg,
            1.0);
        if (formatted.Width > bounds.Width - 4) return;
        double pillW = Math.Min(bounds.Width - 2, formatted.Width + 8);
        double pillH = Math.Min(bounds.Height - 1, formatted.Height + 2);
        if (pillW < 18 || pillH < 9) return;
        var pillRect = new Rect(
            bounds.X + (bounds.Width - pillW) / 2,
            bounds.Y + (bounds.Height - pillH) / 2,
            pillW,
            pillH);
        double radius = Math.Min(pillH / 2, 4.5);
        context.PushClip(new RectangleGeometry(bounds));
        context.DrawRoundedRectangle(pillBg, null, pillRect, radius, radius);
        context.DrawText(formatted, new Point(
            pillRect.X + (pillRect.Width - formatted.Width) / 2,
            pillRect.Y + (pillRect.Height - formatted.Height) / 2));
        context.Pop();
    }

    private (Brush Brush, bool IsDark) GetPatch(Rect bounds, MaskStyle style, int blockSize, Color customColor)
    {
        if (style == MaskStyle.Graphite)
        {
            var gradient = new LinearGradientBrush(Color.FromRgb(43, 52, 69), Color.FromRgb(22, 28, 38), 90);
            gradient.Freeze();
            return (gradient, true);
        }
        if (style == MaskStyle.Solid)
        {
            double lum = 0.21 * customColor.R + 0.72 * customColor.G + 0.07 * customColor.B;
            return (AnnotationDrawing.Brush(Color.FromRgb(customColor.R, customColor.G, customColor.B)), lum < 138);
        }
        var key = (bounds, style, blockSize, customColor);
        if (patches.TryGetValue(key, out var existing)) return existing;

        Rect effect = bounds;
        effect.Inflate(Feather, Feather);
        int patternSize = Math.Clamp(blockSize, 3, 24);
        bool highDetail = style is MaskStyle.Mosaic or MaskStyle.Halftone or MaskStyle.Stripes or MaskStyle.Wave;
        double step = highDetail ? Math.Max(1.0, Math.Min(effect.Width, effect.Height) / 256.0) : 2.0;
        int width = Math.Clamp((int)Math.Ceiling(effect.Width / step), 1, 256);
        int height = Math.Clamp((int)Math.Ceiling(effect.Height / step), 1, 256);
        byte[] pixels = new byte[width * height * 4];
        double depth = Math.Ceiling(Math.Min(8, Math.Max(2, bounds.Height * 0.28)));
        Rect above = new(effect.X, bounds.Y - depth, effect.Width, depth);
        Rect below = new(effect.X, bounds.Bottom, effect.Width, depth);
        Rect left = new(bounds.X - depth, effect.Y, depth, effect.Height);
        Rect right = new(bounds.Right, effect.Y, depth, effect.Height);
        Color[]? top = Sample(above, width, true);
        Color[]? bottom = Sample(below, width, true);
        Color[]? leading = Sample(left, height, false);
        Color[]? trailing = Sample(right, height, false);
        double across = bounds.Height / (bounds.Width + bounds.Height);
        double cellPx = Math.Max(4.0, patternSize);
        double totalLum = 0;

        for (int y = 0; y < height; y++)
        {
            double py = (y + 0.5) * effect.Height / height;
            double v = Math.Clamp((py - Feather) / bounds.Height, 0, 1);
            double center = Math.Exp(-Math.Pow((v - 0.5) / 0.34, 2));
            for (int x = 0; x < width; x++)
            {
                double px = (x + 0.5) * effect.Width / width;
                double u = Math.Clamp((px - Feather) / bounds.Width, 0, 1);
                Color? vertical = Mix(top?[x], bottom?[x], v);
                Color? horizontal = Mix(leading?[y], trailing?[y], u);
                Color basis = Mix(vertical, horizontal, across) ?? Color.FromRgb(226, 232, 240);
                double lum = 0.21 * basis.R + 0.72 * basis.G + 0.07 * basis.B;
                bool isDark = lum < 135;
                double edge = Math.Min(1, Math.Min(u, 1 - u) / 0.14);
                double interior = Math.Min(1, Math.Min(v, 1 - v) / 0.18) * edge;
                double r = basis.R, g = basis.G, b = basis.B;

                switch (style)
                {
                    case MaskStyle.Frosted:
                    {
                        double tr = isDark ? 56 : 224, tg = isDark ? 70 : 233, tb = isDark ? 92 : 246;
                        double blend = 0.58 * (0.45 + 0.55 * interior);
                        r = r * (1 - blend) + tr * blend;
                        g = g * (1 - blend) + tg * blend;
                        b = b * (1 - blend) + tb * blend;
                        double sheen = Math.Max(0, 1 - v * 2.8) * (isDark ? 24 : 18) * edge
                            + Math.Max(0, (v - 0.65) * 2.2) * (isDark ? -12 : -10) * edge;
                        r += sheen; g += sheen; b += sheen;
                        break;
                    }
                    case MaskStyle.Mosaic:
                    {
                        int bx = (int)Math.Floor(px / cellPx);
                        int by = (int)Math.Floor(py / cellPx);
                        double fx = px / cellPx - Math.Floor(px / cellPx);
                        double fy = py / cellPx - Math.Floor(py / cellPx);
                        double mortarWidth = Math.Clamp(1.15 / cellPx, 0.07, 0.16);
                        bool isMortar = fx < mortarWidth || fy < mortarWidth;
                        (double R, double G, double B)[] pal = isDark
                            ? [(48, 62, 86), (36, 48, 68), (58, 76, 108), (42, 55, 78)]
                            : [(226, 232, 240), (203, 213, 225), (219, 234, 254), (224, 231, 255)];
                        int hash = Math.Abs((bx * 73) ^ (by * 31) ^ ((bx + by) * 17)) % pal.Length;
                        var brick = pal[hash];
                        r = r * 0.25 + brick.R * 0.75;
                        g = g * 0.25 + brick.G * 0.75;
                        b = b * 0.25 + brick.B * 0.75;
                        if (isMortar)
                        {
                            if (isDark) { r *= 0.72; g *= 0.72; b *= 0.72; }
                            else { r = r * 0.65 + 255 * 0.35; g = g * 0.65 + 255 * 0.35; b = b * 0.65 + 255 * 0.35; }
                        }
                        break;
                    }
                    case MaskStyle.Halftone:
                    {
                        double spacing = Math.Max(5.0, cellPx);
                        double br = isDark ? 30 : 237, bg = isDark ? 38 : 242, bb = isDark ? 54 : 248;
                        r = r * 0.30 + br * 0.70; g = g * 0.30 + bg * 0.70; b = b * 0.30 + bb * 0.70;
                        double gx = px / spacing, gy = py / spacing;
                        double dx1 = gx - (Math.Floor(gx) + 0.5), dy1 = gy - (Math.Floor(gy) + 0.5);
                        double d1 = Math.Sqrt(dx1 * dx1 + dy1 * dy1);
                        double gx2 = gx + 0.5, gy2 = gy + 0.5;
                        double dx2 = gx2 - (Math.Floor(gx2) + 0.5), dy2 = gy2 - (Math.Floor(gy2) + 0.5);
                        double d2 = Math.Sqrt(dx2 * dx2 + dy2 * dy2);
                        double dot1 = Math.Clamp((0.24 - d1) / 0.08, 0, 1);
                        double dot2 = Math.Clamp((0.20 - d2) / 0.08, 0, 1);
                        double c1r = isDark ? 148 : 100, c1g = isDark ? 163 : 116, c1b = isDark ? 184 : 139;
                        double c2r = isDark ? 56 : 99, c2g = isDark ? 189 : 102, c2b = isDark ? 248 : 241;
                        if (dot1 > 0) { double a = dot1 * 0.52; r = r * (1 - a) + c1r * a; g = g * (1 - a) + c1g * a; b = b * (1 - a) + c1b * a; }
                        if (dot2 > 0) { double a = dot2 * 0.36; r = r * (1 - a) + c2r * a; g = g * (1 - a) + c2g * a; b = b * (1 - a) + c2b * a; }
                        break;
                    }
                    case MaskStyle.Stripes:
                    {
                        double pitch = Math.Max(5.5, cellPx * 0.9);
                        double br = isDark ? 30 : 241, bg = isDark ? 41 : 245, bb = isDark ? 59 : 249;
                        r = r * 0.28 + br * 0.72; g = g * 0.28 + bg * 0.72; b = b * 0.28 + bb * 0.72;
                        double diag = (px + py) / pitch;
                        double frac = diag - Math.Floor(diag);
                        double stripe = frac < 0.28 ? 1.0 : frac < 0.36 ? (0.36 - frac) / 0.08 : frac > 0.92 ? (frac - 0.92) / 0.08 : 0.0;
                        double a = stripe * (isDark ? 0.34 : 0.28);
                        double lr = isDark ? 148 : 100, lg = isDark ? 163 : 116, lb = isDark ? 184 : 139;
                        r = r * (1 - a) + lr * a; g = g * (1 - a) + lg * a; b = b * (1 - a) + lb * a;
                        break;
                    }
                    case MaskStyle.Wave:
                    {
                        double wavelength = Math.Max(6.0, cellPx * 1.1);
                        double br = isDark ? 39 : 232, bg = isDark ? 50 : 239, bb = isDark ? 68 : 248;
                        double waveShift = Math.Sin(px / (wavelength * 1.8)) * (wavelength * 0.45);
                        double crest = Math.Sin((py + waveShift) * Math.PI * 2.0 / wavelength);
                        r = r * 0.32 + br * 0.68; g = g * 0.32 + bg * 0.68; b = b * 0.32 + bb * 0.68;
                        double amp = (isDark ? 16.0 : 12.0) * crest * (0.4 + 0.6 * center);
                        r += amp * 0.85; g += amp * 0.95; b += amp * 1.1;
                        break;
                    }
                    case MaskStyle.Mist:
                    {
                        double shift = (255 - lum) * center * edge * 0.14;
                        r += shift; g += shift; b += shift;
                        break;
                    }
                }

                totalLum += 0.21 * r + 0.72 * g + 0.07 * b;
                int pixel = (y * width + x) * 4;
                pixels[pixel] = Channel(b);
                pixels[pixel + 1] = Channel(g);
                pixels[pixel + 2] = Channel(r);
                pixels[pixel + 3] = byte.MaxValue;
            }
        }

        var patch = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, pixels, width * 4);
        patch.Freeze();
        var brush = new ImageBrush(patch) { Stretch = Stretch.Fill, ViewportUnits = BrushMappingMode.Absolute, Viewport = effect };
        RenderOptions.SetBitmapScalingMode(brush, BitmapScalingMode.HighQuality);
        brush.Freeze();
        bool patchDark = (totalLum / Math.Max(1, width * height)) < 138;
        var entry = ((Brush)brush, patchDark);
        patches.Add(key, entry);
        return entry;
    }

    // Sampling strips never include any protected pixels, including adjacent masks.
    private Color[]? Sample(Rect strip, int count, bool horizontal)
    {
        Rect clipped = IntegralBounds(strip);
        if (clipped.IsEmpty || clipped.Width == 0 || clipped.Height == 0 ||
            previousMasks.Any(mask =>
            {
                Rect overlap = Rect.Intersect(mask, clipped);
                return !overlap.IsEmpty && overlap.Width > 0 && overlap.Height > 0;
            })) return null;

        var crop = new CroppedBitmap(source, new Int32Rect((int)clipped.Left, (int)clipped.Top, (int)clipped.Width, (int)clipped.Height));
        int width = horizontal ? count : 1, height = horizontal ? 1 : count;
        var pixels = new byte[count * 4];
        var visual = new DrawingVisual();
        RenderOptions.SetBitmapScalingMode(visual, BitmapScalingMode.HighQuality);
        using (DrawingContext context = visual.RenderOpen()) context.DrawImage(crop, new Rect(0, 0, width, height));
        var sample = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);
        sample.Render(visual);
        sample.CopyPixels(pixels, width * 4, 0);
        return Enumerable.Range(0, count).Select(i => Color.FromRgb(pixels[i * 4 + 2], pixels[i * 4 + 1], pixels[i * 4])).ToArray();
    }

    private static byte Channel(double value) => (byte)Math.Clamp(Math.Round(value), 0, 255);

    private static Color? Mix(Color? first, Color? second, double amount)
    {
        if (first is not Color a || second is not Color b) return first ?? second;
        return Color.FromRgb(Channel(a.R + (b.R - a.R) * amount), Channel(a.G + (b.G - a.G) * amount), Channel(a.B + (b.B - a.B) * amount));
    }
}
