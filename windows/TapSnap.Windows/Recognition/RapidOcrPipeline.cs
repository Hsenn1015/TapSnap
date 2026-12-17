using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Threading;
using RapidOcrNet;
using SkiaSharp;

namespace TapSnap.Windows;

internal static class RapidOcrPipeline
{
    private sealed record Detection(RecognizedLine Line, float Score, Rectangle Tile);

    internal static IReadOnlyList<RecognizedLine> Read(int width, int height, Func<Rectangle, SKBitmap> crop,
        RapidOcr engine, CancellationToken cancellationToken, Func<TextRecognizer> lineRecognizer,
        Func<IReadOnlyList<RecognizedLine>>? readV6 = null)
    {
        var detections = new List<Detection>();
        bool smoothed = false;
        foreach (var tile in RapidOcrLayout.Tiles(width, height))
        {
            cancellationToken.ThrowIfCancellationRequested();
            var plan = RapidOcrModelCatalog.ComputePreprocessPlan(tile.Width, tile.Height, RapidOcrLayout.MaxSide);
            using var raw = crop(tile);
            using var enhanced = Stretch(raw, out smoothed, checkBlur: true);
            using var bitmap = PrepareBitmap(enhanced ?? raw, plan);
            int limit = RapidOcrLayout.DetectorLimit(tile.Width, tile.Height);
            var options = CreateScreenshotOptions(limit);
            var primary = new List<Detection>();
            AppendBlocks(primary, engine.Detect(bitmap, options, cancellationToken), tile, plan);
            bool isolated = primary.Count == 1 && RapidOcrLayout.NeedsConfirmation(
                primary[0].Line.Text, primary[0].Score, primary[0].Line.Bounds, tile.Width, tile.Height);
            bool uncertain = primary.Count == 0 || tile.Width >= 4 * tile.Height ||
                primary.Any(d => RapidOcrLayout.NeedsOriginal(d.Line.Text, d.Score));
            // 透明度、低反差或锐化可能使局部笔画消失。弱结果保留同尺度的原图候选。
            bool retry = enhanced != null ? uncertain :
                limit > 0 && (isolated || primary.Count == 0 && HasInk(bitmap));
            if (retry)
            {
                using var original = enhanced == null ? null : PrepareBitmap(raw, plan);
                var second = enhanced == null ? options with { LimitSideLen = 0 } : options;
                if (OptionalRead(() => engine.Detect(original ?? bitmap, second, cancellationToken), cancellationToken) is { } fallback)
                {
                    var alternate = new List<Detection>();
                    AppendBlocks(alternate, fallback, tile, plan);
                    if (primary.Count == 0 || enhanced != null && !PreferEnhanced(alternate, primary, smoothed))
                        primary = alternate;
                    else if (isolated && !alternate.Any(d => d.Line.Bounds.IntersectsWith(primary[0].Line.Bounds)))
                        primary.Clear();
                }
            }
            detections.AddRange(primary);
        }
        detections.RemoveAll(d => !RapidOcrLayout.OwnsRow(d.Tile, height, d.Line.Bounds.Top + d.Line.Bounds.Height / 2));
        var lines = ResolveLines(detections, crop, lineRecognizer, cancellationToken);
        if (readV6 == null || !RapidOcrLayout.ShouldReadV6(smoothed, width, height, lines)) return lines;
        cancellationToken.ThrowIfCancellationRequested();
        var candidate = OptionalRead(readV6, cancellationToken);
        if (candidate == null) return lines;
        var reliable = detections.Where(d => d.Score >= .98f).Select(d => d.Line).ToHashSet();
        return RapidOcrLayout.AcceptV6(lines, candidate, reliable) ? candidate : lines;
    }

    private static bool PreferEnhanced(List<Detection> original, List<Detection> enhanced, bool smoothed)
    {
        static float Score(List<Detection> items) => items.Sum(d => d.Score * d.Line.Text.Length) /
            Math.Max(1, items.Sum(d => d.Line.Text.Length));
        static string Text(List<Detection> items) => string.Join(" ", items.Select(d => d.Line.Text));
        return RapidOcrLayout.PreferEnhanced(Text(original), Text(enhanced), Score(original), Score(enhanced), smoothed);
    }

    private static int Luma(Span<byte> pixels, int i) =>
        (299 * pixels[i + 2] + 587 * pixels[i + 1] + 114 * pixels[i] + 500) / 1000;

    private static SKBitmap? WithoutGrid(SKBitmap raw, int[] histogram)
    {
        int background = Array.IndexOf(histogram, histogram.Max());
        int count = histogram.Sum();
        if (background < 192 || histogram[background] < count * .7) return null;
        histogram[background] = 0;
        int line = Array.IndexOf(histogram, histogram.Max());
        if (background - line is < 15 or > 95 || histogram[line] < count * .02) return null;

        int w = raw.Width, h = raw.Height, pitch = raw.RowBytes;
        var src = raw.GetPixelSpan();
        int[] rows = new int[h], cols = new int[w];
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
                if (Luma(src, y * pitch + 4 * x) == line) { rows[y]++; cols[x]++; }
        if (!RapidOcrLayout.HasGridLines(rows, w) || !RapidOcrLayout.HasGridLines(cols, h)) return null;

        // 只在识别副本中清除浅色长线本身，交叉处更深的笔画、原图和表格坐标不变。
        var copy = raw.Copy();
        var dst = copy.GetPixelSpan();
        int targetPitch = copy.RowBytes;
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
                if ((rows[y] > w * .6 || cols[x] > h * .6) && Luma(src, y * pitch + 4 * x) == line)
                {
                    int i = y * targetPitch + 4 * x;
                    dst[i] = dst[i + 1] = dst[i + 2] = (byte)background;
                }
        return copy;
    }

    private static SKBitmap? Stretch(SKBitmap raw, out bool smooth, bool checkBlur = false)
    {
        smooth = false;
        int w = raw.Width, h = raw.Height, pitch = raw.RowBytes;
        var src = raw.GetPixelSpan();
        int[] histogram = new int[256];
        int edges = 0, gradient = 0, curvature = 0;
        int stride = Math.Max(1, Math.Max(w, h) / 512);
        int[] pairs = new int[2], triples = new int[3];
        for (int y = 0; y < h; y += stride)
        {
            for (int x = 0; x < w; x += stride)
            {
                int i = y * pitch + 4 * x;
                int value = Luma(src, i);
                histogram[value]++;
                if (x == 0) continue;
                int left = value - Luma(src, i - 4);
                if (Math.Abs(left) >= 6) edges++;
                if (!checkBlur || x + 1 >= w) continue;
                // 小图经两倍、三倍插值后，较强的边缘往往集中在等距的像素列。
                if (stride == 1 && Math.Abs(left) > 8)
                {
                    pairs[x % 2] += Math.Abs(left);
                    triples[x % 3] += Math.Abs(left);
                }
                int right = Luma(src, i + 4) - value;
                if (Math.Max(Math.Abs(left), Math.Abs(right)) < 16) continue;
                gradient += Math.Abs(left) + Math.Abs(right);
                curvature += Math.Abs(right - left);
            }
        }
        var (low, high) = RapidOcrLayout.ContrastRange(histogram, edges);
        if (checkBlur && low != high && RapidOcrLayout.HasStrongContrast(histogram)) return null;
        // 只对连续渐变的模糊笔画做锐化。压缩块的二阶差分较大，锐化反而放大伪影。
        bool sharpen = low == high && RapidOcrLayout.NeedsSharpening(gradient, curvature);
        smooth = low == high && !sharpen && RapidOcrLayout.NeedsSmoothing(pairs, triples);
        if (low == high && !sharpen && !smooth) return checkBlur ? WithoutGrid(raw, histogram) : null;
        int range = high - low;
        var scaled = new SKBitmap(new SKImageInfo(w, h, SKColorType.Bgra8888, SKAlphaType.Opaque));
        var dst = scaled.GetPixelSpan();
        int targetPitch = scaled.RowBytes;
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
            {
                int i = y * pitch + 4 * x;
                int value = Luma(src, i);
                if (smooth)
                {
                    if (x > 0 && y > 0 && x + 1 < w && y + 1 < h)
                        value = (4 * value + Luma(src, i - 4) + Luma(src, i + 4) +
                            Luma(src, i - pitch) + Luma(src, i + pitch)) / 8;
                }
                else if (!sharpen)
                    value = ((value - low) * 255 + range / 2) / range;
                else if (x >= 2 && y >= 2 && x + 2 < w && y + 2 < h)
                    value += (4 * value - Luma(src, i - 8) - Luma(src, i + 8) -
                        Luma(src, i - 2 * pitch) - Luma(src, i + 2 * pitch)) / 2;
                int j = y * targetPitch + 4 * x;
                dst[j] = dst[j + 1] = dst[j + 2] = (byte)Math.Clamp(value, 0, 255);
                dst[j + 3] = 255;
            }
        return scaled;
    }

    internal static SKBitmap Subset(SKBitmap source, Rectangle area)
    {
        var bitmap = new SKBitmap();
        if (source.ExtractSubset(bitmap, new SKRectI(area.Left, area.Top, area.Right, area.Bottom)))
            return bitmap;
        bitmap.Dispose();
        throw new InvalidOperationException("无法提取文字识别区域。");
    }

    private static bool HasInk(SKBitmap bitmap)
    {
        int edges = 0;
        int step = Math.Max(1, bitmap.Height / 128);
        for (int y = 0; y < bitmap.Height; y += step)
        {
            int last = bitmap.GetPixel(0, y).Green;
            for (int x = 1; x < bitmap.Width; x += 2)
            {
                int value = bitmap.GetPixel(x, y).Green;
                if (Math.Abs(value - last) > 48 && ++edges >= 12) return true;
                last = value;
            }
        }
        return false;
    }

    private static IReadOnlyList<RecognizedLine> ResolveLines(List<Detection> detections,
        Func<Rectangle, SKBitmap> crop, Func<TextRecognizer> lineRecognizer, CancellationToken token)
    {
        var byLine = detections.ToDictionary(d => d.Line);
        var ordered = RapidOcrModelCatalog.OrderVisualLines(byLine.Keys);
        var result = new List<RecognizedLine>();
        int singleRetries = 0, linkChecks = 0;
        RecognizedLine? CheckLink(RecognizedLine line)
        {
            if (linkChecks >= 2 || singleRetries > 6 || !RapidOcrLayout.MayContainLink(line.Text, line.Bounds)) return null;
            linkChecks++;
            singleRetries += 2;
            return OptionalRead(() => ReadLink(line, crop, lineRecognizer, token), token);
        }

        for (int i = 0; i < ordered.Count;)
        {
            token.ThrowIfCancellationRequested();
            var first = byLine[ordered[i++]];
            var run = new List<Detection> { first };
            var bounds = first.Line.Bounds;
            while (i < ordered.Count && RapidOcrLayout.SameRun(bounds, ordered[i].Bounds))
            {
                var next = byLine[ordered[i++]];
                var prev = run[^1];
                var a = prev.Line.Bounds;
                var b = next.Line.Bounds;
                if (prev.Tile != next.Tile && RapidOcrLayout.Duplicate(a, b))
                {
                    if (b.Width > a.Width * 1.1f || (a.Width <= b.Width * 1.1f && next.Score > prev.Score))
                        run[^1] = next;
                }
                else run.Add(next);
                bounds = RectangleF.Union(bounds, b);
            }
            var current = run[0];
            int checkedBefore = linkChecks;
            if (run.Count == 1 && CheckLink(current.Line) is { } link)
            {
                result.Add(link);
                continue;
            }
            bool uncertain = run.Count == 1 && RapidOcrLayout.ShouldRetry(current.Line.Text, current.Score, singleRetries);
            if (uncertain) singleRetries++;
            if ((run.Count > 1 || uncertain) &&
                OptionalRead(() => Reread(run, bounds, crop, lineRecognizer, token), token) is { } retry)
                result.Add(uncertain && linkChecks == checkedBefore ? CheckLink(retry) ?? retry : retry);
            else
                result.AddRange(run.Select(d => d.Line));
        }
        return result;
    }

    private static RecognizedLine? ReadLink(RecognizedLine source, Func<Rectangle, SKBitmap> crop,
        Func<TextRecognizer> lineRecognizer, CancellationToken token)
    {
        var box = source.Bounds;
        var area = Rectangle.FromLTRB((int)box.Left, (int)box.Top, (int)Math.Ceiling(box.Right), (int)Math.Ceiling(box.Bottom));
        using var row = crop(area);
        int w = row.Width, h = row.Height, pitch = row.RowBytes;
        var pixels = row.GetPixelSpan();
        int[] histogram = new int[256];
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
                histogram[pixels[y * pitch + x * 4 + 1]]++;
        int background = Array.IndexOf(histogram, histogram.Max());
        int[] hits = new int[w], top = Enumerable.Repeat(h, w).ToArray(), bottom = new int[w];
        for (int x = 0; x < w; x++)
            for (int y = 0; y < h; y++)
            {
                if (Math.Abs(pixels[y * pitch + x * 4 + 1] - background) < 45) continue;
                hits[x]++;
                top[x] = Math.Min(top[x], y);
                bottom[x] = y + 1;
            }

        // 只排除与正文隔开、近似方形的首个图标。相邻两列中至少一列有墨迹就保持连通。
        int first = Array.FindIndex(hits, n => n >= 2);
        if (first < 0) return null;
        int end = first;
        while (end < w && (hits[end] >= 2 || end + 1 < w && hits[end + 1] >= 2)) end++;
        int next = Array.FindIndex(hits, end, n => n >= 2);
        int height = bottom[first..end].Max() - top[first..end].Min();
        bool icon = height >= h * .25 && end - first >= height * .65 && end - first <= height * 1.5 && next - end > height * .35;
        if (!icon && !source.Text.Contains(' ')) return null;
        int start = icon ? next - Math.Min(5, (next - end) / 2) : 0;
        int upper = top[start..].Min(), lower = bottom[start..].Max();
        int pad = Math.Clamp((lower - upper + 2) / 4, 2, 8);
        Rectangle Band(int extra) => Rectangle.FromLTRB(start, Math.Max(0, upper - extra), w, Math.Min(h, lower + extra));
        var tight = Band(pad / 2);
        var loose = Band(pad);
        if (tight == loose || tight.Height < 2 || tight.Width > tight.Height * 100) return null;
        string? Read(Rectangle rect)
        {
            using var image = Subset(row, rect);
            var line = lineRecognizer().GetTextLine(image, token);
            return line.Chars is { Length: > 0 } && line.CharScores is { Length: > 0 } &&
                line.CharScores.Average() >= .98f ? string.Concat(line.Chars) : null;
        }
        string? text = Read(tight);
        if (text == null || !RapidOcrLayout.AcceptLink(source.Text, text, icon) || Read(loose) != text) return null;
        var bounds = RectangleF.FromLTRB(Math.Max(box.Left, area.Left + start), box.Top, box.Right, box.Bottom);
        return new RecognizedLine(text, bounds, [new RecognizedWord(text, bounds)]);
    }

    private static T? OptionalRead<T>(Func<T?> read, CancellationToken token) where T : class
    {
        try { return read(); }
        catch (Exception error) when (error is not OperationCanceledException and not OutOfMemoryException)
        {
            // 可选的二次识别失败时保留首轮结果，仍然响应取消。
            token.ThrowIfCancellationRequested();
            return null;
        }
    }

    private static RecognizedLine? Reread(List<Detection> run, RectangleF bounds,
        Func<Rectangle, SKBitmap> crop, Func<TextRecognizer> lineRecognizer, CancellationToken token)
    {
        if (bounds.Width < bounds.Height || bounds.Width > 4096 || bounds.Height > 256) return null;
        var fragments = run.Select(d => d.Line.Text).ToArray();
        // 检测框可能只包住末字，留出半行高供模型检查独立的句末标点。
        if (RapidOcrLayout.MayMissEnding(string.Concat(fragments)))
            bounds.Width += Math.Clamp(run[^1].Tile.Right - bounds.Right, 0, bounds.Height / 2);
        var area = Rectangle.FromLTRB((int)bounds.Left, (int)bounds.Top,
            (int)Math.Ceiling(bounds.Right), (int)Math.Ceiling(bounds.Bottom));
        using var raw = crop(area);
        using var enhanced = Stretch(raw, out _);
        var row = enhanced ?? raw;
        var ink = TightBounds(row);
        if (ink.Width < 2 || ink.Height < 2 || ink.Width > 100 * ink.Height) return null;
        using var image = Subset(row, ink);
        var line = lineRecognizer().GetTextLine(image, token);
        if (line.Chars is not { Length: > 0 } || line.CharScores is not { Length: > 0 }) return null;
        string text = string.Concat(line.Chars).TrimEnd();
        float score = line.CharScores.Average();
        bool overlap = run.Zip(run.Skip(1)).Any(pair =>
            pair.First.Line.Bounds.Right - pair.Second.Line.Bounds.Left > bounds.Height * .25f);
        if (!RapidOcrLayout.AcceptRetry(fragments, text, run[0].Score, score, overlap, line.CharScores[^1])) return null;

        // 根据 CTC 时间步回映文字范围，保留原图坐标供贴图选字与隐私打码。
        if (line.ColCount <= 0 || line.CharCols?.Length != line.Chars.Length) return null;
        var words = new List<RecognizedWord>();
        float Edge(int i) => Math.Clamp(area.X + ink.X + ink.Width * (i == 0 ? 0 : i == line.Chars.Length ? 1 :
            (line.CharCols[i - 1] + line.CharCols[i] + 1f) / (2 * line.ColCount)), bounds.Left, bounds.Right);
        for (int i = 0; i < line.Chars.Length;)
        {
            if (string.IsNullOrWhiteSpace(line.Chars[i])) { i++; continue; }
            int start = i++;
            while (i < line.Chars.Length && line.Chars[start].All(char.IsAscii) &&
                !string.IsNullOrWhiteSpace(line.Chars[i]) && line.Chars[i].All(char.IsAscii)) i++;
            words.Add(new RecognizedWord(string.Concat(line.Chars[start..i]),
                RectangleF.FromLTRB(Edge(start), bounds.Top, Edge(i), bounds.Bottom)));
        }
        return words.Count == 0 ? null : new RecognizedLine(text, bounds, words);
    }

    private static Rectangle TightBounds(SKBitmap row)
    {
        var background = SampleBorderColor(row);
        int left = row.Width, top = row.Height, right = 0, bottom = 0;
        for (int y = 0; y < row.Height; y++)
        {
            for (int x = 0; x < row.Width; x++)
            {
                var pixel = row.GetPixel(x, y);
                if (Math.Abs(pixel.Red - background.Red) + Math.Abs(pixel.Green - background.Green) +
                    Math.Abs(pixel.Blue - background.Blue) < 150) continue;
                left = Math.Min(left, x);
                top = Math.Min(top, y);
                right = Math.Max(right, x + 1);
                bottom = Math.Max(bottom, y + 1);
            }
        }
        if (left >= right || top >= bottom) return Rectangle.Empty;
        int pad = Math.Clamp((bottom - top) / 4, 2, 6);
        return Rectangle.FromLTRB(Math.Max(0, left - pad), Math.Max(0, top - pad),
            Math.Min(row.Width, right + pad), Math.Min(row.Height, bottom + pad));
    }

    private static RapidOcrOptions CreateScreenshotOptions(int limit) => RapidOcrOptions.PythonCompat with
    {
        Padding = 0,
        ImgResize = 0,
        LimitSideLen = limit,
        MaxSideLen = RapidOcrLayout.MaxSide,
        MinSideLen = 0,
        WidthHeightRatio = 8f,
        MinHeight = 10,
        TextScore = 0.35f,
        BoxScoreThresh = 0.35f,
        BoxThresh = 0.22f,
        UnClipRatio = 1.75f,
        DoAngle = false,
        MostAngle = false,
        ReturnWordBox = true,
        ReturnSingleCharBox = false,
        RecMaxDegreeOfParallelism = Math.Clamp(Environment.ProcessorCount / 2, 1, 4)
    };

    private static void AppendBlocks(List<Detection> output, OcrResult result, Rectangle tile, OcrPreprocessPlan plan)
    {
        if (result.TextBlocks is null || result.TextBlocks.Length == 0)
            return;

        int preWidth = (tile.Width + plan.Pad * 2) * plan.Scale;
        int preHeight = (tile.Height + plan.Pad * 2) * plan.Scale;
        foreach (var block in result.TextBlocks)
        {
            if (string.IsNullOrWhiteSpace(block.Text) || block.BoxPoints is not { Length: >= 4 })
                continue;
            var rawLineRect = BoundingBox(block.BoxPoints, preWidth, preHeight);
            var lineRect = RapidOcrModelCatalog.MapBoxFromPreprocessed(rawLineRect, plan, tile.Width, tile.Height);
            if (lineRect.Width <= 0 || lineRect.Height <= 0)
                continue;

            List<(string Text, RectangleF Bounds)>? wordBoxes = null;
            if (block.WordResults is { Length: > 0 })
            {
                wordBoxes = new List<(string, RectangleF)>(block.WordResults.Length);
                foreach (var word in block.WordResults)
                {
                    if (string.IsNullOrWhiteSpace(word.Text) || word.BoxPoints is not { Length: >= 4 })
                        continue;
                    var rawWordRect = BoundingBox(word.BoxPoints, preWidth, preHeight);
                    var wordRect = RapidOcrModelCatalog.MapBoxFromPreprocessed(rawWordRect, plan, tile.Width, tile.Height);
                    if (wordRect.Width > 0 && wordRect.Height > 0)
                        wordBoxes.Add((word.Text, wordRect));
                }
            }

            if (RapidOcrModelCatalog.BuildLine(block.Text, lineRect, wordBoxes, tile.X, tile.Y) is { } line)
            {
                output.Add(new Detection(line, block.CharScores is { Length: > 0 } ? block.CharScores.Average() : 0, tile));
            }
        }
    }

    private static RectangleF BoundingBox(SKPointI[] points, int maxWidth, int maxHeight)
    {
        int minX = int.MaxValue, minY = int.MaxValue, maxX = int.MinValue, maxY = int.MinValue;
        foreach (var point in points)
        {
            if (point.X < minX) minX = point.X;
            if (point.Y < minY) minY = point.Y;
            if (point.X > maxX) maxX = point.X;
            if (point.Y > maxY) maxY = point.Y;
        }
        int left = Math.Clamp(minX, 0, maxWidth);
        int top = Math.Clamp(minY, 0, maxHeight);
        int right = Math.Clamp(maxX, left, maxWidth);
        int bottom = Math.Clamp(maxY, top, maxHeight);
        return new RectangleF(left, top, right - left, bottom - top);
    }

    private static SKBitmap PrepareBitmap(SKBitmap raw, OcrPreprocessPlan plan)
    {
        if (plan.Pad == 0 && plan.Scale <= 1)
            return raw;

        var border = SampleBorderColor(raw);
        int dstW = (raw.Width + plan.Pad * 2) * plan.Scale;
        int dstH = (raw.Height + plan.Pad * 2) * plan.Scale;
        var prepared = new SKBitmap(new SKImageInfo(dstW, dstH, SKColorType.Bgra8888, SKAlphaType.Opaque));
        using (var canvas = new SKCanvas(prepared))
        {
            canvas.Clear(border);
            var destRect = new SKRect(
                plan.Pad * plan.Scale,
                plan.Pad * plan.Scale,
                (plan.Pad + raw.Width) * plan.Scale,
                (plan.Pad + raw.Height) * plan.Scale);
            using var image = SKImage.FromBitmap(raw);
            var sampling = plan.Scale > 1
                ? new SKSamplingOptions(SKCubicResampler.Mitchell)
                : SKSamplingOptions.Default;
            canvas.DrawImage(image, destRect, sampling);
        }
        return prepared;
    }

    private static SKColor SampleBorderColor(SKBitmap bitmap)
    {
        int w = bitmap.Width;
        int h = bitmap.Height;
        int stepX = Math.Max(1, w / 24);
        int stepY = Math.Max(1, h / 24);
        long sumR = 0, sumG = 0, sumB = 0, count = 0;

        void Sample(int x, int y)
        {
            var c = bitmap.GetPixel(x, y);
            sumR += c.Red;
            sumG += c.Green;
            sumB += c.Blue;
            count++;
        }

        for (int x = 0; x < w; x += stepX)
        {
            Sample(x, 0);
            if (h > 1) Sample(x, h - 1);
        }
        for (int y = stepY; y < h - 1; y += stepY)
        {
            Sample(0, y);
            if (w > 1) Sample(w - 1, y);
        }

        if (count == 0)
            return SKColors.White;
        return new SKColor((byte)(sumR / count), (byte)(sumG / count), (byte)(sumB / count));
    }
}
