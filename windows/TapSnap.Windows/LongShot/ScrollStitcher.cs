using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;

namespace TapSnap.Windows;

internal readonly record struct ScrollFrame(int Width, int Height, byte[] Pixels)
{
    public int Stride => checked(Width * 4);

    /// Fast strided equality probe to skip unchanged frames during high-FPS capture without copying.
    public bool LooksIdentical(ScrollFrame other)
    {
        if (Width != other.Width || Height != other.Height || Pixels.Length != other.Pixels.Length)
            return false;
        int stepY = Math.Max(1, Height / 24);
        int stepX = Math.Max(1, Width / 24);
        for (int y = 0; y < Height; y += stepY)
        {
            int row = y * Stride;
            for (int x = 0; x < Width; x += stepX)
            {
                int i = row + x * 4;
                if (Pixels[i] != other.Pixels[i] || Pixels[i + 1] != other.Pixels[i + 1] || Pixels[i + 2] != other.Pixels[i + 2])
                    return false;
            }
        }
        return Pixels.AsSpan().SequenceEqual(other.Pixels);
    }

    // Swap the capture axes without resampling. Small tiles keep both pixel buffers cache-local.
    public ScrollFrame Transpose()
    {
        var output = new byte[Pixels.Length];
        var source = MemoryMarshal.Cast<byte, int>(Pixels.AsSpan());
        var target = MemoryMarshal.Cast<byte, int>(output.AsSpan());
        const int tile = 32;
        for (int top = 0; top < Height; top += tile)
            for (int left = 0; left < Width; left += tile)
                for (int y = top; y < Math.Min(top + tile, Height); y++)
                    for (int x = left; x < Math.Min(left + tile, Width); x++)
                        target[x * Height + y] = source[y * Width + x];
        return new ScrollFrame(Height, Width, output);
    }

    public ScrollFrame Crop(Rectangle rectangle)
    {
        if (rectangle == new Rectangle(0, 0, Width, Height))
            return this;

        var pixels = new byte[checked(rectangle.Width * rectangle.Height * 4)];
        var result = new ScrollFrame(rectangle.Width, rectangle.Height, pixels);
        for (int y = 0; y < rectangle.Height; y++)
            Pixels.AsSpan((rectangle.Y + y) * Stride + rectangle.X * 4, result.Stride)
                .CopyTo(pixels.AsSpan(y * result.Stride));
        return result;
    }
}

internal enum ScrollAppendStatus
{
    Unchanged,
    Added,
    Mismatch,
    Reversed,
    LimitReached,
}

internal sealed class ScrollStitcher
{
    private const int MaxPixels = 64_000_000;
    private const double MinCorrelation = 0.88;

    private readonly bool horizontal;
    // Matching, seam selection and composition all operate with the scroll axis pointing down.
    private readonly ScrollFrame first;
    private ScrollFrame previous;
    private ScrollFrame body;
    private ScrollFrame footer;
    private Rectangle viewport;

    public int AddedPixels => body.Height - viewport.Height;
    public ScrollFrame FirstFrame { get; }
    private int StitchedLength => first.Height + AddedPixels;
    public int Width => horizontal ? StitchedLength : first.Width;
    public int Height => horizontal ? first.Width : StitchedLength;

    public static bool FitsViewport(int width, int height, bool horizontal) =>
        horizontal ? width > 32 && height > 16 : width > 16 && height > 32;

    public ScrollStitcher(ScrollFrame firstFrame, bool horizontal = false)
    {
        if (!FitsViewport(firstFrame.Width, firstFrame.Height, horizontal) ||
            (long)firstFrame.Width * firstFrame.Height > MaxPixels ||
            firstFrame.Pixels.Length != (long)firstFrame.Width * firstFrame.Height * 4)
            throw new ArgumentException("请重新选择大小合适的滚动区域。", nameof(firstFrame));

        this.horizontal = horizontal;
        FirstFrame = firstFrame;
        first = horizontal ? firstFrame.Transpose() : firstFrame;
        footer = first;
        SetViewport(new Rectangle(0, 0, firstFrame.Width, firstFrame.Height));
    }

    public void SetViewport(Rectangle rectangle)
    {
        if (AddedPixels > 0)
            throw new InvalidOperationException("拼接开始后无法更换滚动区域。");
        if (horizontal)
            rectangle = new Rectangle(rectangle.Y, rectangle.X, rectangle.Height, rectangle.Width);
        if (rectangle.Width <= 16 || rectangle.Height <= 32 ||
            !new Rectangle(0, 0, first.Width, first.Height).Contains(rectangle))
            throw new ArgumentException("滚动区域太小或超出了选区。", nameof(rectangle));
        viewport = rectangle;
        previous = first.Crop(rectangle);
        body = previous;
    }

    public ScrollAppendStatus Append(ScrollFrame nextFrame)
    {
        if (nextFrame.Width != FirstFrame.Width || nextFrame.Height != FirstFrame.Height ||
            nextFrame.Pixels.Length != first.Pixels.Length)
            return ScrollAppendStatus.Mismatch;

        if (horizontal) nextFrame = nextFrame.Transpose();
        var next = nextFrame.Crop(viewport);
        if (next.Pixels.AsSpan().SequenceEqual(previous.Pixels))
            return ScrollAppendStatus.Unchanged;

        var pair = new MatchImages(previous, next);
        var match = pair.FindShift();
        if (match.Confidence < MinCorrelation)
            return ScrollAppendStatus.Mismatch;
        if (match.Shift < 0)
            return ScrollAppendStatus.Reversed;
        if (match.Shift == 0)
        {
            previous = next;
            return ScrollAppendStatus.Unchanged;
        }
        if ((long)(StitchedLength + match.Shift) * first.Width > MaxPixels)
            return ScrollAppendStatus.LimitReached;

        int seam = pair.ChooseSeam(match);
        int retainedRows = body.Height + match.Shift - (next.Height - seam);
        var pixels = new byte[checked((body.Height + match.Shift) * body.Stride)];
        body.Pixels.AsSpan(0, retainedRows * body.Stride).CopyTo(pixels);
        next.Pixels.AsSpan(seam * next.Stride).CopyTo(pixels.AsSpan(retainedRows * body.Stride));
        body = new ScrollFrame(body.Width, body.Height + match.Shift, pixels);
        previous = next;
        footer = nextFrame;
        return ScrollAppendStatus.Added;
    }

    public ScrollFrame Render()
    {
        if (AddedPixels == 0) return FirstFrame;
        if (viewport == new Rectangle(0, 0, first.Width, first.Height))
            return horizontal ? body.Transpose() : body;
        if (horizontal)
            return RenderSampled(first.Width, StitchedLength);

        var result = new ScrollFrame(first.Width, StitchedLength, new byte[checked(first.Width * StitchedLength * 4)]);
        result.Pixels.AsSpan().Fill(255);
        int firstBytes = viewport.Bottom * first.Stride;
        first.Pixels.AsSpan(0, firstBytes).CopyTo(result.Pixels);
        int footerBytes = (first.Height - viewport.Bottom) * first.Stride;
        footer.Pixels.AsSpan(viewport.Bottom * first.Stride, footerBytes).CopyTo(
            result.Pixels.AsSpan(result.Pixels.Length - footerBytes));
        for (int y = 0; y < body.Height; y++)
            body.Pixels.AsSpan(y * body.Stride, body.Stride).CopyTo(
                result.Pixels.AsSpan((y + viewport.Top) * first.Stride + viewport.Left * 4, body.Stride));
        return result;
    }

    public ScrollFrame Preview()
    {
        double scale = Math.Min(1, Math.Min(880.0 / first.Width, 4600.0 / StitchedLength));
        if (scale == 1)
            return Render();

        int width = Math.Max(1, (int)Math.Round(first.Width * scale));
        int height = Math.Max(1, (int)Math.Round(StitchedLength * scale));
        return RenderSampled(width, height);
    }

    private ScrollFrame RenderSampled(int width, int height)
    {
        var pixels = new byte[checked(width * height * 4)];
        pixels.AsSpan().Fill(255);
        int footerStart = viewport.Bottom + AddedPixels;
        for (int y = 0; y < height; y++)
        {
            int actualY = (int)((long)y * StitchedLength / height);
            for (int x = 0; x < width; x++)
            {
                int actualX = (int)((long)x * first.Width / width);
                int target = (horizontal ? x * height + y : y * width + x) * 4;
                if (actualY >= footerStart)
                    CopyPixel(footer, actualX, actualY - AddedPixels, pixels, target);
                else if (actualY >= viewport.Top && actualX >= viewport.Left && actualX < viewport.Right)
                    CopyPixel(body, actualX - viewport.Left, actualY - viewport.Top, pixels, target);
                else if (actualY < viewport.Bottom)
                    CopyPixel(first, actualX, actualY, pixels, target);
            }
        }
        return horizontal ? new ScrollFrame(height, width, pixels) : new ScrollFrame(width, height, pixels);
    }

    private static void CopyPixel(ScrollFrame frame, int x, int y, byte[] destination, int index)
    {
        int source = y * frame.Stride + x * 4;
        frame.Pixels.AsSpan(source, 4).CopyTo(destination.AsSpan(index, 4));
    }

    private readonly record struct ShiftMatch(int Shift, double Confidence, int Top, int Bottom);

    private sealed class MatchImages
    {
        private readonly int width;
        private readonly int height;
        private readonly byte[] previous;
        private readonly byte[] next;
        private readonly ScrollFrame originalA;
        private readonly ScrollFrame originalB;

        public MatchImages(ScrollFrame a, ScrollFrame b)
        {
            originalA = a;
            originalB = b;
            width = Math.Min(480, a.Width);
            height = a.Height;
            previous = Grayscale(a);
            next = Grayscale(b);
        }

        public ShiftMatch FindShift()
        {
            if (previous.AsSpan().SequenceEqual(next))
            {
                // A shift by a whole row period can look stationary at the sampled resolution.
                var (exact, _) = UniqueExactOverlap(0, height, height - MinimumOverlap(height));
                return exact.Confidence == 1 ? exact : new ShiftMatch(0, 1, 0, height);
            }

            int top = 0;
            int bottom = height;
            // Keep same-position borders and headers out of the displacement estimate.
            while (top < bottom && SameRow(top)) top++;
            while (bottom > top && SameRow(bottom - 1)) bottom--;
            int visibleHeight = bottom - top;
            if (visibleHeight <= 32)
                return default;

            int minimumOverlap = MinimumOverlap(visibleHeight);
            int maxShift = visibleHeight - minimumOverlap;
            var scores = new double[2 * maxShift + 1];
            Array.Fill(scores, -2.0);
            int bestShift = 0;
            double best = -2;

            if (maxShift <= 48)
            {
                for (int shift = -maxShift; shift <= maxShift; shift++)
                {
                    int overlap = visibleHeight - Math.Abs(shift);
                    double score = Correlation(top, shift, overlap, Math.Max(1, overlap / 80));
                    scores[shift + maxShift] = score;
                    if (score > best)
                    {
                        best = score;
                        bestShift = shift;
                    }
                }
            }
            else
            {
                // 4x vertical box-filter pyramid coarse search (matches macOS FrameStitcher):
                // ~20x faster per frame so high-FPS fast-scroll capture never backs up.
                const int factor = 4;
                int inset = Math.Max(1, width / 32);
                int colSpan = Math.Max(1, width - 2 * inset);
                int pyrXStep = Math.Max(1, colSpan / 48);
                int pyrW = (colSpan + pyrXStep - 1) / pyrXStep;
                int pyrH = visibleHeight / factor;
                int pyrMaxShift = Math.Max(1, maxShift / factor);

                var pyrA = new byte[pyrW * pyrH];
                var pyrB = new byte[pyrW * pyrH];
                for (int py = 0; py < pyrH; py++)
                {
                    int baseRow = top + py * factor;
                    int dstRow = py * pyrW;
                    int px = 0;
                    for (int x = inset; x < width - inset; x += pyrXStep, px++)
                    {
                        int sa = 0, sb = 0;
                        for (int dy = 0; dy < factor; dy++)
                        {
                            int idx = (baseRow + dy) * width + x;
                            sa += previous[idx];
                            sb += next[idx];
                        }
                        pyrA[dstRow + px] = (byte)(sa / factor);
                        pyrB[dstRow + px] = (byte)(sb / factor);
                    }
                }

                var coarsePeaks = new List<(int Shift, double Score)>(12);
                for (int pShift = -pyrMaxShift; pShift <= pyrMaxShift; pShift++)
                {
                    int sA = Math.Max(0, pShift);
                    int sB = Math.Max(0, -pShift);
                    int ov = pyrH - Math.Abs(pShift);
                    if (ov < 6) continue;
                    double pScore = PyramidCorrelation(pyrA, pyrB, pyrW, sA, sB, ov, Math.Max(1, ov / 48));
                    int fullShift = Math.Clamp(pShift * factor, -maxShift, maxShift);
                    if (pScore > -1)
                    {
                        if (coarsePeaks.Count < 10)
                        {
                            coarsePeaks.Add((fullShift, pScore));
                        }
                        else
                        {
                            int minIdx = 0;
                            for (int i = 1; i < coarsePeaks.Count; i++)
                                if (coarsePeaks[i].Score < coarsePeaks[minIdx].Score)
                                    minIdx = i;
                            if (pScore > coarsePeaks[minIdx].Score)
                                coarsePeaks[minIdx] = (fullShift, pScore);
                        }
                    }
                }

                var refineCenters = new HashSet<int> { 0, maxShift, -maxShift };
                foreach (var peak in coarsePeaks) refineCenters.Add(peak.Shift);

                var refined = new bool[2 * maxShift + 1];
                foreach (int center in refineCenters)
                {
                    int lo = Math.Max(-maxShift, center - factor);
                    int hi = Math.Min(maxShift, center + factor);
                    for (int shift = lo; shift <= hi; shift++)
                    {
                        int idx = shift + maxShift;
                        if (refined[idx]) continue;
                        refined[idx] = true;
                        int overlap = visibleHeight - Math.Abs(shift);
                        double score = Correlation(top, shift, overlap, Math.Max(1, overlap / 80));
                        scores[idx] = score;
                        if (score > best)
                        {
                            best = score;
                            bestShift = shift;
                        }
                    }
                }

                // Low-SNR fallback: scan remaining shifts so no genuine match is ever missed.
                if (best < MinCorrelation)
                {
                    for (int shift = -maxShift; shift <= maxShift; shift++)
                    {
                        int idx = shift + maxShift;
                        if (refined[idx]) continue;
                        int overlap = visibleHeight - Math.Abs(shift);
                        double score = Correlation(top, shift, overlap, Math.Max(1, overlap / 80));
                        scores[idx] = score;
                        if (score > best)
                        {
                            best = score;
                            bestShift = shift;
                        }
                    }
                }
            }
            if (best < MinCorrelation)
                return default;

            for (int shift = -maxShift; shift <= maxShift; shift++)
                if (Math.Abs(shift - bestShift) > 2 && best - scores[shift + maxShift] < 0.02)
                    return ResolveAmbiguousOverlap(top, bottom, maxShift, scores, best);

            double verified = Correlation(top, bestShift, visibleHeight - Math.Abs(bestShift), 1);
            return new ShiftMatch(bestShift, Math.Min(best, verified), top, bottom);
        }

        private static int MinimumOverlap(int visibleHeight) => Math.Clamp(visibleHeight / 6, 24, 96);

        // Similar list rows can tie on the sampled grayscale columns even though their text differs.
        // First accept a unique full-color exact overlap; if none is bit-exact (e.g. a moving
        // scrollbar or subpixel rendering jitter), disambiguate tied peaks using full-interior RGB.
        private ShiftMatch ResolveAmbiguousOverlap(int top, int bottom, int maxShift, double[] scores, double best)
        {
            var (exact, exactCount) = UniqueExactOverlap(top, bottom, maxShift);
            if (exactCount == 1) return exact;
            if (exactCount > 1) return default;
            return ResolveTolerantInteriorOverlap(top, bottom, maxShift, scores, best);
        }

        private (ShiftMatch Match, int Count) UniqueExactOverlap(int top, int bottom, int maxShift)
        {
            int stride = originalA.Stride;
            ShiftMatch match = default;
            int count = 0;
            for (int shift = -maxShift; shift <= maxShift; shift++)
            {
                int rows = bottom - top - Math.Abs(shift);
                int a = (top + Math.Max(0, shift)) * stride;
                int b = (top + Math.Max(0, -shift)) * stride;
                int lastRow = (rows - 1) * stride;
                if (!originalA.Pixels.AsSpan(a + lastRow, stride).SequenceEqual(originalB.Pixels.AsSpan(b + lastRow, stride))) continue;
                if (!originalA.Pixels.AsSpan(a, rows * stride).SequenceEqual(originalB.Pixels.AsSpan(b, rows * stride)))
                    continue;
                count++;
                if (count > 1) return (default, count);
                match = new ShiftMatch(shift, 1, top, bottom);
            }
            return (match, count);
        }

        private ShiftMatch ResolveTolerantInteriorOverlap(int top, int bottom, int maxShift, double[] scores, double best)
        {
            double threshold = best - 0.03;
            var candidates = new List<(int Shift, double Score)>();
            int shift = -maxShift;
            while (shift <= maxShift)
            {
                if (scores[shift + maxShift] < threshold) { shift++; continue; }
                int peakShift = shift;
                double peakScore = scores[shift + maxShift];
                shift++;
                while (shift <= maxShift && scores[shift + maxShift] >= threshold)
                {
                    if (scores[shift + maxShift] > peakScore)
                    {
                        peakScore = scores[shift + maxShift];
                        peakShift = shift;
                    }
                    shift++;
                }
                candidates.Add((peakShift, peakScore));
            }
            if (candidates.Count < 2) return default;

            // Exclude a narrow right scrollbar strip so thumb movement does not block disambiguation.
            int rightInset = originalA.Width > 80 ? Math.Min(originalA.Width / 12, 24) : 0;
            int interiorWidth = originalA.Width - rightInset;
            if (interiorWidth <= 16) return default;

            var ranked = new List<(int Shift, double Score, int Mismatches, int TotalPixels)>(candidates.Count);
            foreach (var candidate in candidates)
            {
                int rows = bottom - top - Math.Abs(candidate.Shift);
                if (rows <= 0) continue;
                int totalPixels = checked(rows * interiorWidth);
                int cap = Math.Max(64, (int)(totalPixels * 0.05));
                int mismatches = InteriorStrongMismatches(top, bottom, candidate.Shift, interiorWidth, cap);
                ranked.Add((candidate.Shift, candidate.Score, mismatches, totalPixels));
            }
            if (ranked.Count < 2) return default;

            ranked.Sort((a, b) =>
            {
                int cmp = a.Mismatches.CompareTo(b.Mismatches);
                return cmp != 0 ? cmp : b.Score.CompareTo(a.Score);
            });

            var winner = ranked[0];
            if (winner.Mismatches > winner.TotalPixels * 0.015) return default;

            var runnerUp = ranked.Find(c => Math.Abs(c.Shift - winner.Shift) > 2);
            if (runnerUp.TotalPixels == 0) return default;
            if (runnerUp.Mismatches < Math.Max(12, winner.Mismatches * 4)) return default;

            double verified = Correlation(top, winner.Shift, bottom - top - Math.Abs(winner.Shift), 1);
            if (verified < MinCorrelation) return default;
            return new ShiftMatch(winner.Shift, Math.Min(winner.Score, verified), top, bottom);
        }

        private int InteriorStrongMismatches(int top, int bottom, int shift, int interiorWidth, int cap)
        {
            int rows = bottom - top - Math.Abs(shift);
            int stride = originalA.Stride;
            int rowAStart = top + Math.Max(0, shift);
            int rowBStart = top + Math.Max(0, -shift);
            int interiorBytes = interiorWidth * 4;
            var pixelsA = originalA.Pixels;
            var pixelsB = originalB.Pixels;
            int mismatches = 0;

            for (int y = 0; y < rows; y++)
            {
                int offA = (rowAStart + y) * stride;
                int offB = (rowBStart + y) * stride;
                for (int x = 0; x < interiorBytes; x += 4)
                {
                    int iA = offA + x;
                    int iB = offB + x;
                    int db = Math.Abs(pixelsA[iA] - pixelsB[iB]);
                    int dg = Math.Abs(pixelsA[iA + 1] - pixelsB[iB + 1]);
                    int dr = Math.Abs(pixelsA[iA + 2] - pixelsB[iB + 2]);
                    if (db > 16 || dg > 16 || dr > 16)
                    {
                        mismatches++;
                        if (mismatches >= cap) return mismatches;
                    }
                }
            }
            return mismatches;
        }

        public int ChooseSeam(ShiftMatch match)
        {
            int rows = match.Bottom - match.Top - match.Shift;
            var oldOverlayCost = new int[rows];
            var newOverlayCost = new int[rows];
            for (int row = 0; row < rows; row++)
            {
                int newY = match.Top + row;
                int oldY = newY + match.Shift;
                if (newY == 0 || oldY >= height - 1)
                    continue;

                for (int x = 1; x < width - 1; x++)
                {
                    int oldIndex = oldY * width + x;
                    int newIndex = newY * width + x;
                    int oldValue = previous[oldIndex];
                    int newValue = next[newIndex];
                    int difference = Math.Abs(oldValue - newValue);
                    if (difference <= 2)
                        continue;

                    bool oldStable = Math.Abs(oldValue - next[oldIndex]) <= 1;
                    bool newStable = Math.Abs(newValue - previous[newIndex]) <= 1;
                    bool oldOverlay = oldStable && (!newStable || HasDetail(previous, oldIndex));
                    bool newOverlay = newStable && (!oldStable || HasDetail(next, newIndex));
                    if (!oldOverlay && !newOverlay)
                        continue;

                    // Allow two pixels of anti-aliased fringe along the seam.
                    for (int neighbor = Math.Max(0, row - 2); neighbor <= Math.Min(rows - 1, row + 2); neighbor++)
                    {
                        if (oldOverlay) oldOverlayCost[neighbor] += difference;
                        if (newOverlay) newOverlayCost[neighbor] += difference;
                    }
                }
            }

            int cost = 0;
            foreach (int value in newOverlayCost) cost += value;
            int bestCost = cost;
            int seam = 0;
            for (int boundary = 1; boundary <= rows; boundary++)
            {
                cost += oldOverlayCost[boundary - 1] - newOverlayCost[boundary - 1];
                if (cost < bestCost || (cost == bestCost && Math.Abs(boundary - rows / 2) < Math.Abs(seam - rows / 2)))
                {
                    bestCost = cost;
                    seam = boundary;
                }
            }
            return match.Top + seam;
        }

        private byte[] Grayscale(ScrollFrame frame)
        {
            var gray = new byte[checked(width * height)];
            for (int y = 0; y < height; y++)
                for (int x = 0; x < width; x++)
                {
                    int index = (y * frame.Width + x * frame.Width / width) * 4;
                    gray[y * width + x] = (byte)((29 * frame.Pixels[index] +
                        150 * frame.Pixels[index + 1] + 77 * frame.Pixels[index + 2]) >> 8);
                }
            return gray;
        }

        private bool SameRow(int y)
        {
            int difference = 0;
            int start = y * width;
            for (int x = 0; x < width; x++)
                difference += Math.Abs(previous[start + x] - next[start + x]);
            return difference * 2 < width;
        }

        private bool HasDetail(byte[] values, int i)
        {
            return Math.Abs(values[i] - values[i - 1]) > 1 || Math.Abs(values[i] - values[i + 1]) > 1 ||
                   Math.Abs(values[i] - values[i - width]) > 1 || Math.Abs(values[i] - values[i + width]) > 1;
        }

        private static double PyramidCorrelation(byte[] a, byte[] b, int pyrW, int startA, int startB, int rows, int rowStep)
        {
            long sumA = 0, sumB = 0, squareA = 0, squareB = 0, cross = 0;
            int count = 0;
            for (int y = 0; y < rows; y += rowStep)
            {
                int rowA = (startA + y) * pyrW;
                int rowB = (startB + y) * pyrW;
                for (int x = 0; x < pyrW; x++)
                {
                    int va = a[rowA + x];
                    int vb = b[rowB + x];
                    sumA += va;
                    sumB += vb;
                    squareA += va * va;
                    squareB += vb * vb;
                    cross += va * vb;
                    count++;
                }
            }
            if (count <= 1) return -2;
            double varianceA = squareA - (double)sumA * sumA / count;
            double varianceB = squareB - (double)sumB * sumB / count;
            if (varianceA <= count || varianceB <= count)
                return -2;
            return (cross - (double)sumA * sumB / count) / Math.Sqrt(varianceA * varianceB);
        }

        private double Correlation(int top, int shift, int rows, int rowStep)
        {
            int startA = top + Math.Max(0, shift);
            int startB = top + Math.Max(0, -shift);
            int inset = Math.Max(1, width / 32);
            int columnStep = Math.Max(1, width / 80);
            long sumA = 0, sumB = 0, squareA = 0, squareB = 0, cross = 0;
            int count = 0;
            for (int y = 0; y < rows; y += rowStep)
                for (int x = inset; x < width - inset; x += columnStep)
                {
                    int a = previous[(startA + y) * width + x];
                    int b = next[(startB + y) * width + x];
                    sumA += a;
                    sumB += b;
                    squareA += a * a;
                    squareB += b * b;
                    cross += a * b;
                    count++;
                }
            double varianceA = squareA - (double)sumA * sumA / count;
            double varianceB = squareB - (double)sumB * sumB / count;
            if (varianceA <= count || varianceB <= count)
                return -2;
            return (cross - (double)sumA * sumB / count) / Math.Sqrt(varianceA * varianceB);
        }
    }
}
