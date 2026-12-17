using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Text.RegularExpressions;

namespace TapSnap.Windows;

internal static class RapidOcrLayout
{
    internal const int MaxSide = 2200;
    private const int Overlap = 128;
    private const int RowMargin = Overlap / 2 - 8; // 给两次定位的中心点留少量误差，随后按框去重。

    internal static (int Low, int High) ContrastRange(int[] histogram, int edges)
    {
        int count = histogram.Sum();
        // 背景要有一定面积，过滤照片、平滑渐变和密集噪声，避免把背景本身当文字。
        if (edges < 12 || edges > count * .4 || histogram.Max() < count * .3) return default;
        int low = 0, high = 255;
        int trim = (count - 1) / 1000;
        for (int left = trim; histogram[low] <= left; low++) left -= histogram[low];
        for (int right = count / 1000; histogram[high] <= right; high--) right -= histogram[high];
        return high - low is >= 10 and <= 100 ? (low, high) : default;
    }

    internal static bool NeedsConfirmation(string text, float score, RectangleF box, int width, int height) =>
        text.Length == 1 && score is > 0 and < .6f && box.Width * box.Height * 100 < width * height;

    internal static bool NeedsSharpening(int gradient, int curvature) =>
        gradient >= 512 && curvature < gradient * .35;

    internal static bool NeedsSmoothing(int[] pairs, int[] triples) =>
        pairs.Min() >= 1024 && pairs.Max() > pairs.Min() * 4 ||
        triples.Min() >= 1024 && triples.Max() * 2 > triples.Sum();

    private static int CharacterCount(IReadOnlyList<RecognizedLine> lines) =>
        lines.Sum(line => line.Text.Count(c => !char.IsWhiteSpace(c)));

    internal static bool ShouldReadV6(bool smoothed, int width, int height, IReadOnlyList<RecognizedLine> lines) =>
        smoothed && width <= MaxSide && height <= MaxSide && CharacterCount(lines) >= 8;

    internal static bool AcceptV6(IReadOnlyList<RecognizedLine> original, IReadOnlyList<RecognizedLine> candidate,
        IReadOnlySet<RecognizedLine> reliable)
    {
        if (CharacterCount(candidate) < CharacterCount(original) * .8) return false;
        var texts = candidate.Select(line => line.Text).ToHashSet(StringComparer.Ordinal);
        var numbers = texts.SelectMany(Numbers).ToHashSet(StringComparer.Ordinal);
        foreach (var line in original)
        {
            if (texts.Contains(line.Text)) continue;
            bool stable = reliable.Contains(line);
            if (Numbers(line.Text).Any(n => n.Length >= (stable ? 4 : 6) && !numbers.Contains(n))) return false;
            if (IsLink(line.Text) && (stable || texts.Any(t =>
                t.EndsWith(line.Text, StringComparison.Ordinal) && !char.IsLetterOrDigit(t[0])))) return false;
        }
        return true;
    }

    internal static bool HasGridLines(int[] coverage, int extent)
    {
        int lines = 0;
        for (int i = 0; i < coverage.Length; i++)
            if (coverage[i] > extent * .6 && (i == 0 || coverage[i - 1] <= extent * .6)) lines++;
        return lines >= 3 && coverage.Count(value => value > extent * .6) <= coverage.Length * .15;
    }

    internal static bool NeedsOriginal(string text, float score) =>
        score < .94f || text.Length < 4 ||
        (text.Contains('.') && text.Contains('/') && text.Contains('=') && !text.Contains('?'));

    internal static bool HasStrongContrast(int[] histogram)
    {
        int low = 0, high = 255, trim = histogram.Sum() / 10000;
        for (int left = trim; histogram[low] <= left; low++) left -= histogram[low];
        for (int right = trim; histogram[high] <= right; high--) right -= histogram[high];
        return high - low >= 130;
    }

    private static IEnumerable<string> Numbers(string text) => Regex.Matches(text, "[0-9]+").Select(m => m.Value);

    internal static bool PreferEnhanced(string original, string candidate, float score, float improved, bool smoothed = false)
    {
        int before = original.Count(c => !char.IsWhiteSpace(c)), after = candidate.Count(c => !char.IsWhiteSpace(c));
        if (before == 0) return after > 0 && (!smoothed || after > 1 || improved >= .65f);
        if (after < before * .9 || improved < .65f) return false;
        if (score >= .94f && (!PreservesSymbols(original, candidate) || !Numbers(original).SequenceEqual(Numbers(candidate))))
            return false;
        return improved > score + .005f || after > before * 1.2 && improved >= .8f;
    }

    internal static int DetectorLimit(int width, int height)
    {
        var plan = RapidOcrModelCatalog.ComputePreprocessPlan(width, height, MaxSide);
        // RapidOcrNet 4.2 先对齐至 32 和补白，再按 LimitSideLen 放大短边，此时 MaxSideLen 不再生效。
        int Aligned(int side) => Math.Max(32, (int)Math.Round((side + 2 * plan.Pad) * plan.Scale / 32d) * 32);
        int w = Aligned(width), h = Aligned(height);
        if (w > h * 8) h = w / 4;
        int shortSide = Math.Min(w, h), longSide = Math.Max(w, h);
        int desired = width >= height * 4 ? 512 : Math.Min(width, height) < 240 ? 736 : 1536;
        // 短边最多放大到 1536；约束长边和总像素，预留长边四舍五入的空间。
        int byLength = 3584 * shortSide / longSide;
        int byArea = (int)Math.Sqrt((5 * 1024 * 1024 - 16 * 1536) * (double)shortSide / longSide);
        int limit = Math.Min(desired, Math.Min(byLength, byArea)) / 32 * 32;
        return limit > shortSide ? limit : 0;
    }

    internal static IEnumerable<Rectangle> Tiles(int width, int height)
    {
        static IEnumerable<(int Start, int End)> Spans(int extent)
        {
            int count = extent <= MaxSide ? 1 : (int)Math.Ceiling((extent - Overlap) / (1800d - Overlap));
            for (int i = 0; i < count; i++)
            {
                int start = (int)((long)i * extent / count);
                int end = (int)((long)(i + 1) * extent / count);
                yield return (i == 0 ? 0 : start - Overlap / 2, i == count - 1 ? extent : end + Overlap / 2);
            }
        }

        foreach (var y in Spans(height))
            foreach (var x in Spans(width))
                yield return Rectangle.FromLTRB(x.Start, y.Start, x.End, y.End);
    }

    internal static bool SameRun(RectangleF left, RectangleF right)
    {
        float height = Math.Min(left.Height, right.Height);
        return height >= Math.Max(left.Height, right.Height) * .6f &&
            Math.Abs(left.Top + left.Height / 2 - right.Top - right.Height / 2) <= height * .4f &&
            Math.Max(right.Left - left.Right, left.Left - right.Right) <= height * .4f;
    }

    internal static bool OwnsRow(Rectangle tile, int height, float centerY) =>
        (tile.Top == 0 || centerY >= tile.Top + RowMargin) &&
        (tile.Bottom == height || centerY < tile.Bottom - RowMargin);

    internal static bool Duplicate(RectangleF first, RectangleF second)
    {
        float tolerance = Math.Min(first.Height, second.Height) * .15f;
        return RectangleF.Intersect(first, second).Width + tolerance >= Math.Min(first.Width, second.Width);
    }

    internal static bool ShouldRetry(string text, float score, int retries) =>
        retries < 8 && (score < .965f && text.Any(c => char.IsAsciiDigit(c) || "/_@=[]".Contains(c)) ||
            MayMissEnding(text) || HasBrokenHost(text));

    // 金额、编号等字段沿用原裁剪范围。扩大右边界找句号可能破坏数字与单位间的空格。
    internal static bool MayMissEnding(string text) =>
        text.Length >= 6 && text[^1] is >= '一' and <= '鿿' && !text.Any(char.IsDigit) &&
        text.Any(c => "，；：、。！？".Contains(c));

    private static bool HasBrokenHost(string text) =>
        text.Contains('/') && !IsLink(text) &&
        Regex.IsMatch(text, @"^[a-zA-Z0-9]+(?:[ .:=-]+[a-zA-Z0-9]+){2,}/\S+$") &&
        text[..text.IndexOf('/')].Any(c => " :=".Contains(c));

    internal static string RestoreSpacing(RecognizedLine line)
    {
        string text = line.Text;
        if (line.Words.Count < 2 || text.IndexOfAny(['/', '\\', '@', '=']) >= 0 || !text.Any(char.IsAsciiLetterOrDigit))
            return text;
        var spaces = new List<int>();
        int cursor = 0;
        bool wide = false;
        for (int i = 0; i < line.Words.Count; i++)
        {
            var word = line.Words[i];
            while (cursor < text.Length && char.IsWhiteSpace(text[cursor])) cursor++;
            if (word.Text.Length == 0 || !text.AsSpan(cursor).StartsWith(word.Text, StringComparison.Ordinal)) return text;
            if (i > 0 && MixedBoundary(text[cursor - 1], text[cursor]))
            {
                float gap = word.Bounds.Left - line.Words[i - 1].Bounds.Right;
                if (gap >= line.Bounds.Height / 8) spaces.Add(cursor);
                if (gap >= line.Bounds.Height / 4) wide = true;
            }
            cursor += word.Text.Length;
        }
        // 较窄的空隙需同一行有第二处间隔佐证，避免把单个窄字形误当成空格。
        if (cursor != text.Length || spaces.Count == 0 || !wide && spaces.Count == 1 && !text.Trim().Contains(' '))
            return text;
        var restored = new System.Text.StringBuilder(text);
        for (int i = spaces.Count - 1; i >= 0; i--) restored.Insert(spaces[i], ' ');
        return restored.ToString();
    }

    private static bool MixedBoundary(char left, char right) =>
        left is >= '一' and <= '鿿' && char.IsAsciiLetterOrDigit(right) ||
        right is >= '一' and <= '鿿' && char.IsAsciiLetterOrDigit(left);

    internal static bool MayContainLink(string text, RectangleF box) =>
        text.Length >= 20 && box.Width >= 12 * box.Height && box.Width <= 4096 && box.Height <= 256 &&
        (text.Contains(' ') || !char.IsAsciiLetterOrDigit(text[0]) || box.Width > text.Length * box.Height * .35f) &&
        Regex.IsMatch(text, @"^[=|~·•]{0,2}(?:https?://)?(?:[A-Za-z0-9-]+\.)+[A-Za-z]+/\S+(?: \S+)?$");

    private static bool IsLink(string text) =>
        Regex.IsMatch(text, @"^(?:https?://)?(?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,}/\S+$");

    internal static bool AcceptLink(string original, string candidate, bool hasIcon)
    {
        if (candidate == original || !IsLink(candidate)) return false;
        if (original.Contains(' ')) return original.Replace(" ", "") == candidate;
        if (!hasIcon || !Numbers(original).SequenceEqual(Numbers(candidate))) return false;
        if (!char.IsAsciiLetterOrDigit(original[0])) return original.TrimStart('=', '|', '~', '·', '•') == candidate;
        // 头部图标挤压文字时模型可能跳字；只接受保留了所有原字符及顺序的更完整读数。
        int index = 0;
        foreach (char c in candidate)
            if (c == original[index] && ++index == original.Length) return true;
        return false;
    }

    internal static bool AcceptRetry(string[] fragments, string candidate, float previous, float score, bool overlapping,
        float endingScore = 0)
    {
        string original = string.Concat(fragments);
        if (candidate.Length < 2 || score < .8f || candidate.Length > original.Length * 1.3 + 2) return false;
        if (fragments.Length == 1 && MayMissEnding(original) && candidate.Length == original.Length + 1 &&
            candidate.StartsWith(original, StringComparison.Ordinal) && "。！？".Contains(candidate[^1]))
            return score >= .97f && endingScore >= .85f;
        if (!overlapping && score >= .99f && HasBrokenHost(original) && IsLink(candidate))
        {
            int slash = original.IndexOf('/');
            if (Regex.Replace(original[..slash], @"[ .:=-]+", ".") + original[slash..] == candidate) return true;
            if (!IsLink(original.Replace(" ", ""))) return false;
        }
        if (fragments.Length == 1)
        {
            if (candidate == original || score < previous + .01f || !Numbers(original).SequenceEqual(Numbers(candidate)))
                return false;
        }
        int indent = original.Length - original.TrimStart().Length;
        if (!candidate.AsSpan().StartsWith(original.AsSpan(0, indent))) return false;
        if (original.Length > 0 && "。，、：；！？".Contains(original[^1]) && !candidate.EndsWith(original[^1])) return false;
        // 接缝处同一段数字或标点可能被读两次，逐片核对，避免拼出不存在的长数字。
        if (overlapping) return fragments.All(part => candidate.Length >= part.Length && PreservesSymbols(part, candidate));
        return candidate.Length >= original.Length * .9f && PreservesSymbols(original, candidate);
    }

    private static bool PreservesSymbols(string original, string candidate)
    {
        foreach (char separator in original.Where(c => "/_@=.:?&-[]{}()".Contains(c)).Distinct())
            if (original.Count(c => c == separator) > candidate.Count(c => c == separator)) return false;
        foreach (Match digits in Regex.Matches(original, "[0-9]{4,}"))
            if (!candidate.Contains(digits.Value, StringComparison.Ordinal)) return false;
        return true;
    }
}
