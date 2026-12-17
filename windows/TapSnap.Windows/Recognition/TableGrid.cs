using System;
using System.Collections.Generic;
using System.Linq;

namespace TapSnap.Windows;

internal sealed class TableGrid(int[] rows, int[] columns)
{
    public int RowCount => rows.Length - 1;
    public int ColumnCount => columns.Length - 1;

    public int Row(double y) => Cell(y, rows);
    public int Column(double x) => Cell(x, columns);

    private static int Cell(double position, IReadOnlyList<int> edges)
    {
        for (int cell = 0; cell + 1 < edges.Count; cell++)
            if (position >= edges[cell] && position < edges[cell + 1]) return cell;
        return -1;
    }

    public static TableGrid? Detect(ReadOnlySpan<byte> gray, int width, int height)
    {
        if (width <= 32 || height <= 32 || gray.Length != (long)width * height)
            return null;
        var horizontal = Lines(gray, height, width, width, 1);
        if (horizontal.Count < 2) return null;
        var vertical = Lines(gray, width, height, 1, width);
        if (vertical.Count < 2) return null;

        // Only keep mutually supported rules from one grid. Unframed internal dividers
        // must not turn the middle of a table into a smaller, apparently complete grid.
        horizontal.RemoveAll(h => vertical.Count(h.Crosses) < 2);
        vertical.RemoveAll(v => horizontal.Count(v.Crosses) < 2);
        if (horizontal.Count < 2 || vertical.Count < 2 ||
            !Framed(horizontal, vertical) || !Framed(vertical, horizontal) ||
            horizontal.Sum(h => (long)vertical.Count(h.Crosses)) * 4 < 3L * horizontal.Count * vertical.Count)
            return null;
        return new TableGrid(horizontal.Select(h => h.Position).ToArray(), vertical.Select(v => v.Position).ToArray());
    }

    private static bool Framed(List<Stroke> rules, List<Stroke> edges) =>
        rules.Any(rule => Math.Abs(rule.Start - edges[0].Position) <= MaxStroke) &&
        rules.Any(rule => Math.Abs(rule.End - edges[^1].Position) <= MaxStroke);

    private const int MaxStroke = 10;
    private readonly record struct Stroke(int Position, int Start, int End)
    {
        private bool Covers(int value) => Start - MaxStroke <= value && value <= End + MaxStroke;
        internal bool Crosses(Stroke other) => Covers(other.Position) && other.Covers(Position);
    }

    private static List<Stroke> Lines(ReadOnlySpan<byte> pixels, int count, int length, int across, int along)
    {
        int required = Math.Min((int)(length * .4), 72);
        int radius = Math.Min(MaxStroke, count / 8);
        var lines = new List<Stroke>();
        for (int pos = 0; pos < count; pos++)
        {
            // Compare both sides of the leading edge. At the crop edge sample twice inward.
            int here = pos * across;
            int before = (pos == 0 ? radius : pos - 1) * across;
            int after = pos == 0 ? radius + 1 : pos + radius;
            after = (after < count ? after : pos - radius - 1) * across;
            int start = 0, end = -radius - 2, votes = 0;
            var best = new Stroke(pos, 0, -1);
            for (int i = 0; i < length; i++)
            {
                int offset = i * along;
                int value = pixels[here + offset];
                int a = value - pixels[before + offset];
                if (Math.Abs(a) < 8) continue;
                int b = value - pixels[after + offset];
                if (a < 0 ? b > -8 : b < 8) continue;
                // Intersections leave short gaps. Require consistent contrast along the rule.
                if (i - end > radius + 1) { start = i; votes = 0; }
                end = i;
                votes += Math.Sign(a);
                int span = end - start + 1;
                if (span >= required && span > best.End - best.Start + 1 && Math.Abs(votes) * 3 >= span * 2)
                    best = new Stroke(pos, start, end);
            }
            if (best.End < 0) continue;
            lines.Add(best);
            pos += 3;
        }
        return lines;
    }
}
