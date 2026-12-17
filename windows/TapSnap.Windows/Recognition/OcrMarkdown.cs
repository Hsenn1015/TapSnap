using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;

namespace TapSnap.Windows;

internal sealed record OcrTable(string?[][] Cells, HashSet<RecognizedLine> Lines, bool HasPartialLine)
{
    internal static OcrTable Read(TableGrid grid, IReadOnlyList<RecognizedLine> lines)
    {
        var cells = Enumerable.Range(0, grid.RowCount).Select(_ => new string?[grid.ColumnCount]).ToArray();
        var contained = new HashSet<RecognizedLine>();
        bool partial = false;
        (int Row, int Column) Cell(RectangleF bounds) =>
            (grid.Row(OcrTextDocument.MidY(bounds)), grid.Column(bounds.X + bounds.Width / 2d));

        void Append((int Row, int Column) cell, string value)
        {
            if (cell.Row < 0 || cell.Column < 0) return;
            ref var text = ref cells[cell.Row][cell.Column];
            text = text is null ? value : text + " " + value;
        }

        foreach (var line in lines)
        {
            var positions = line.Words.Select(word => Cell(word.Bounds)).ToArray();
            if (positions.Length == 0) positions = [Cell(line.Bounds)];
            int inside = positions.Count(cell => cell.Row >= 0 && cell.Column >= 0);
            if (inside == 0) continue;
            if (inside == positions.Length) contained.Add(line);
            else partial = true;

            // OCR 词框可能细到单个汉字。仅跨格时切分，格内保留识别行原有的标点和空白。
            if (positions.All(cell => cell == positions[0]))
            {
                Append(positions[0], line.Text);
                continue;
            }
            var offsets = new int[positions.Length];
            int cursor = 0;
            for (int i = 0; i < positions.Length; i++)
            {
                string word = line.Words[i].Text;
                offsets[i] = line.Text.IndexOf(word, cursor, StringComparison.Ordinal);
                if (offsets[i] < 0) break;
                int end = offsets[i] + word.Length;
                // 有些标点没有独立的词框，跨格空白后的负号或币种必须留在数值一侧。
                if (i > 0 && positions[i] != positions[i - 1])
                {
                    int space = line.Text.AsSpan(cursor, offsets[i] - cursor).LastIndexOfAny(' ', '\t', '　');
                    if (space >= 0) offsets[i] = cursor + space + 1;
                }
                cursor = end;
            }
            if (offsets.Contains(-1))
            {
                partial = true;
                for (int i = 0; i < positions.Length; i++) Append(positions[i], line.Words[i].Text);
                continue;
            }
            int start = 0;
            for (int i = 1; i <= positions.Length; i++)
            {
                if (i < positions.Length && positions[i] == positions[i - 1]) continue;
                int end = i == positions.Length ? line.Text.Length : offsets[i];
                Append(positions[i - 1], line.Text[start..end].Trim());
                start = end;
            }
        }
        return new OcrTable(cells, contained, partial);
    }

    // 无框表的列宽可能不同。保留每个识别框的物理位置，不能按一行中的出现顺序填空格。
    internal static IEnumerable<OcrTable> AlignedTables(RecognizedLine[][] rows)
    {
        for (int start = 0; start + 1 < rows.Length; start++)
        {
            var header = rows[start];
            if (header.Length < 2 || header.Any(cell => !Compact(cell) || cell.Text.EndsWith('：') || cell.Text.EndsWith(':')) ||
                header.Length == 2 && header.Any(cell => Numeric(cell.Text)))
                continue;
            double height = OcrTextDocument.Quantile(header.Select(cell => (double)cell.Bounds.Height), .5) ?? 0;
            if (height <= 0 || header.Zip(header.Skip(1)).Any(pair =>
                    pair.Second.Bounds.Left - pair.First.Bounds.Right < height * .55)) continue;

            var columns = new RectangleF?[header.Length];
            var cells = new List<string?[]> { header.Select(cell => (string?)cell.Text).ToArray() };
            double pitch = 0;
            for (int i = start + 1; i < rows.Length; i++)
            {
                var row = rows[i];
                double gap = OcrTextDocument.MidY(row[0].Bounds) - OcrTextDocument.MidY(rows[i - 1][0].Bounds);
                if (gap < height * .65 || gap > height * 4 || (pitch > 0 && Math.Abs(gap - pitch) > pitch * .45) ||
                    row.Count(cell => cell.Bounds.Height > height * 1.35) * 2 > row.Length || row.Length > columns.Length)
                    break;
                // 单独的说明文字不能把两张表连接起来。只保留数据行之间的稀疏行。
                if (row.Length == 1 && (i + 1 == rows.Length || rows[i - 1].Length == 1 ||
                    row[0].Bounds.Height > height * 1.2 || !rows[i + 1].Any(cell => Numeric(cell.Text))))
                    break;
                var aligned = Align(row, header, columns, height * .65);
                if (aligned is null) break;
                cells.Add(aligned.Select(cell => cell?.Text).ToArray());
                if (cells.Count == 5 && !HasTableStructure(cells, height, rows[start..(i + 1)])) break;
                // 表头可能左对齐，金额列却靠右。用实际数据框校准后续行。
                if (pitch == 0) pitch = gap;
                for (int c = 0; c < columns.Length; c++) columns[c] ??= aligned[c]?.Bounds;
            }

            if (rows[start + cells.Count - 1].Length == 1) cells.RemoveAt(cells.Count - 1);
            if (cells.Count < 2) continue;
            var matched = rows[start..(start + cells.Count)];
            if (!HasTableStructure(cells, height, matched)) continue;
            yield return new OcrTable(cells.ToArray(), matched.SelectMany(row => row).ToHashSet(), false);
            start += cells.Count - 1;
        }
    }

    private static bool HasTableStructure(List<string?[]> cells, double height, RecognizedLine[][] rows)
    {
        var lines = rows.SelectMany(row => row).ToArray();
        if (lines.Count(Compact) * 3 < lines.Length * 2) return false;
        // 双栏正文、设置项和快捷键也常成对出现，要求同列至少两个数值。
        if (cells[0].Length == 2)
            return Enumerable.Range(0, 2).Any(c => cells.Skip(1).Count(r => Numeric(r[c])) >= 2);
        if (cells.Count == 2)
            return cells[1].All(value => value is not null) && cells[1].Any(Numeric) && !cells[0].Any(Numeric);
        // 仅由等宽短标签或少量纯文本组成的多栏菜单和页脚缺乏表格证据。
        return cells.Skip(1).Any(row => row.Any(value => value is null || Numeric(value))) ||
            cells.Count >= 4 && lines.Max(cell => cell.Bounds.Width) - lines.Min(cell => cell.Bounds.Width) >= height * .5;
    }

    private static bool Compact(RecognizedLine cell) =>
        cell.Bounds.Width <= cell.Bounds.Height * 10 && cell.Text.Length <= 42 && cell.Text.Count(char.IsWhiteSpace) <= 5 &&
        !"。，！？；".Contains(cell.Text[^1]);

    private static bool Numeric(string? text) => text is not null && text.Any(char.IsNumber) &&
        text.All(c => char.IsNumber(c) || char.IsWhiteSpace(c) || ".,:/-−–+%‰$¥￥€£()年月日".Contains(c));

    private static RecognizedLine?[]? Align(RecognizedLine[] row, RecognizedLine[] header, RectangleF?[] columns, double tolerance)
    {
        var result = new RecognizedLine?[columns.Length];
        int next = 0;
        for (int i = 0; i < row.Length; i++)
        {
            var cell = row[i];
            var box = cell.Bounds;
            int match = -1, numeric = -1;
            double best = tolerance;
            for (int c = next; c <= columns.Length - row.Length + i; c++)
            {
                var anchor = columns[c] ?? header[c].Bounds;
                if (!columns[c].HasValue && box.Left >= anchor.Left - tolerance &&
                    (c + 1 == columns.Length || box.Right <= header[c + 1].Bounds.Left) && Numeric(cell.Text))
                    numeric = c;
                if (anchor.Left > box.Right + tolerance) break;
                if (c + 1 < columns.Length && box.Right > (columns[c + 1] ?? header[c + 1].Bounds).Left + tolerance) continue;
                double distance = Math.Min(Math.Abs(box.Left - anchor.Left), Math.Min(Math.Abs(box.Right - anchor.Right),
                    Math.Abs(box.Left + box.Right - anchor.Left - anchor.Right) / 2));
                if (distance <= best)
                {
                    match = c;
                    best = distance;
                }
            }
            if (match < 0) match = numeric;
            if (match < 0) return null;
            result[match] = cell;
            next = match + 1;
        }
        return result;
    }
}

internal static class OcrMarkdown
{
    private static readonly Regex TableDelimiter = new(@"^\s*\|?\s*:?-+:?(?:\s*\|\s*:?-+:?)+\s*\|?\s*$");
    private static readonly Regex Syntax = new(
        @"^\s*(?:#{1,6}(?:\s|$)|\x60{3,}[^\x60]*$|~{3,}|>\s|(?:[-*_]\s*){3,}$)|!?\[[^\]]+\]\([^)]+\)|\*\*[^*]+\*\*|__[^_]+__|~~[^~]+~~|(?<!\w)\*[^*\s][^*]*\*(?!\w)|(?<!\w)_[^_\s][^_]*_(?!\w)|\x60[^\x60]+\x60");
    private static readonly Regex ListMarker = new(@"^(?:[-+*]\s+|[•●▪‣◦]\s*|(\d{1,9}[.)])(?:[ \t]+|(?=[\u3400-\u9fff])))");

    internal static string Source(OcrTextDocument document, Func<OcrTable?>? readTable = null)
    {
        var rows = CombineFragments(document.OriginalLines);
        if (rows.Any(row => TableDelimiter.IsMatch(row.Text))) return Literal(rows);

        bool literal = rows.Any(row => Syntax.IsMatch(row.Text));
        var tables = new List<OcrTable>();
        if (!rows.Any(row => Regex.IsMatch(row.Text, @"^\s*(?:\x60{3,}|~{3,})")))
            tables.AddRange(OcrTable.AlignedTables(document.PhysicalRows));
        if (readTable?.Invoke() is { HasPartialLine: false } grid && grid.Cells.Length >= 2 && grid.Cells[0].Length >= 2 &&
            grid.Cells.Count(row => row.Any(cell => cell is not null)) >= 2 &&
            !tables.Any(table => table.Lines.IsSupersetOf(grid.Lines) &&
                (table.Lines.Count > grid.Lines.Count || table.Cells.Length > grid.Cells.Length ||
                 table.Cells[0].Length > grid.Cells[0].Length)))
        {
            tables.RemoveAll(table => table.Lines.Overlaps(grid.Lines));
            tables.Add(grid);
        }
        if (tables.Count == 0) return literal ? Literal(rows) : Formatted(document.Paragraphs);

        var output = new List<string>();
        var prose = new List<OcrReviewRow>();
        var byLine = tables.SelectMany(table => table.Lines.Select(line => (line, table))).ToDictionary(p => p.line, p => p.table);
        var emitted = new HashSet<OcrTable>();
        void FlushProse()
        {
            if (prose.Count == 0) return;
            output.Add(literal ? Literal(CombineFragments(prose.SelectMany(row => row.Lines).ToArray())) : Formatted(prose));
            prose.Clear();
        }
        var blocks = literal ? document.LineRows : document.Paragraphs;
        foreach (var block in blocks)
        {
            if (!block.Lines.Any(byLine.ContainsKey))
            {
                prose.Add(block);
                continue;
            }
            var remaining = new List<RecognizedLine>();
            foreach (var line in block.Lines)
            {
                if (!byLine.TryGetValue(line, out var table)) remaining.Add(line);
                else
                {
                    if (remaining.Count > 0)
                    {
                        prose.Add(new OcrReviewRow(remaining.ToArray()));
                        remaining.Clear();
                    }
                    if (!emitted.Add(table)) continue;
                    FlushProse();
                    output.Add(PipeTable(table.Cells));
                }
            }
            if (remaining.Count > 0) prose.Add(new OcrReviewRow(remaining.ToArray()));
        }
        FlushProse();
        return string.Join("\n\n", output);
    }

    private static (string Text, RectangleF Bounds)[] CombineFragments(IReadOnlyList<RecognizedLine> lines)
    {
        var rows = new List<(string Text, RectangleF Bounds)>();
        foreach (var line in lines)
        {
            if (rows.Count > 0)
            {
                var last = rows[^1];
                double height = Math.Min(last.Bounds.Height, line.Bounds.Height);
                double gap = line.Bounds.Left - last.Bounds.Right;
                double characterWidth = CharacterWidth(last.Text, last.Bounds) ??
                                        CharacterWidth(line.Text, line.Bounds) ?? height * .55;
                if (height > 0 && Math.Abs(OcrTextDocument.MidY(last.Bounds) - OcrTextDocument.MidY(line.Bounds)) <= height * .4 &&
                    gap >= height * -.15 && gap <= characterWidth * 6)
                {
                    int spaces = Math.Max(0, (int)Math.Round(gap / characterWidth, MidpointRounding.AwayFromZero));
                    rows[^1] = (last.Text + new string(' ', spaces) + line.Text, RectangleF.Union(last.Bounds, line.Bounds));
                    continue;
                }
            }
            rows.Add((line.Text, line.Bounds));
        }
        return rows.ToArray();
    }

    private static double? CharacterWidth(string text, RectangleF bounds) =>
        text.Length >= 4 && bounds.Width > 0 && text.All(char.IsAscii) ? bounds.Width / text.Length : null;

    private static string Literal((string Text, RectangleF Bounds)[] rows)
    {
        double left = rows.Min(row => row.Bounds.Left);
        double height = OcrTextDocument.Quantile(rows.Select(row => (double)row.Bounds.Height).Where(value => value > 0), .5) ?? 1;
        double width = OcrTextDocument.Quantile(rows.Select(row => CharacterWidth(row.Text, row.Bounds)).OfType<double>(), .5) ?? height * .55;
        var gaps = rows.Zip(rows.Skip(1)).Select(pair => OcrTextDocument.MidY(pair.Second.Bounds) - OcrTextDocument.MidY(pair.First.Bounds)).ToArray();
        double pitch = OcrTextDocument.Quantile(gaps.Where(gap => gap >= height * .65 && gap <= height * 1.8), .5) ?? height * 1.35;
        var output = new List<string>();
        for (int i = 0; i < rows.Length; i++)
        {
            var (text, bounds) = rows[i];
            if (i > 0 && gaps[i - 1] >= pitch * 1.65)
                output.AddRange(Enumerable.Repeat("", Math.Min(12, (int)Math.Round(gaps[i - 1] / pitch) - 1)));
            double offset = (bounds.Left - left) / width;
            if (offset >= .85 && !char.IsWhiteSpace(text[0]))
                text = new string(' ', Math.Min(48, (int)Math.Round(offset))) + text;
            output.Add(text);
        }
        return string.Join('\n', output);
    }

    private static string Formatted(IReadOnlyList<OcrReviewRow> paragraphs)
    {
        var bodyLines = paragraphs.Where(row => row.Lines.Length > 1).SelectMany(row => row.Lines).ToArray();
        var reference = bodyLines.Length > 0 ? bodyLines : paragraphs.SelectMany(row => row.Lines).ToArray();
        double bodyHeight = OcrTextDocument.Quantile(reference.Select(line => (double)line.Bounds.Height), .5) ?? 0;
        var output = new StringBuilder();
        var indents = new List<(float X, int Spaces, int MarkerWidth)>();
        foreach (var block in paragraphs)
        {
            var marker = ListMarker.Match(block.Text);
            if (output.Length > 0) output.Append(marker.Success && indents.Count > 0 ? "\n" : "\n\n");
            if (marker.Success && marker.Length < block.Text.Length)
            {
                double tolerance = Math.Max(4, bodyHeight * .45);
                float x = block.Bounds.Left;
                while (indents.Count > 0 && x < indents[^1].X - tolerance) indents.RemoveAt(indents.Count - 1);
                int spaces = indents.Count == 0 ? 0 : indents[^1].Spaces;
                if (indents.Count > 0 && x > indents[^1].X + tolerance) spaces += indents[^1].MarkerWidth;
                else if (indents.Count > 0) indents.RemoveAt(indents.Count - 1);
                string bullet = marker.Groups[1].Success ? marker.Groups[1].Value + " " : "- ";
                indents.Add((x, spaces, bullet.Length));
                output.Append(' ', spaces).Append(bullet).Append(block.Text.AsSpan(marker.Length));
            }
            else
            {
                indents.Clear();
                if (bodyHeight > 0 && block.Lines.Length == 1 && block.Bounds.Height >= bodyHeight * 1.32 &&
                    block.Text.Length is >= 3 and <= 76 && !"。！？.!?".Contains(block.Text[^1]))
                    output.Append(block.Bounds.Height >= bodyHeight * 1.65 ? "# " : "## ");
                output.Append(block.Text);
            }
        }
        return output.ToString();
    }

    private static string PipeTable(string?[][] cells)
    {
        static string Line(IEnumerable<string> items) => "| " + string.Join(" | ", items) + " |";
        static string Escape(string? value) => value is null ? "" :
            Regex.Replace(value.Replace('\r', ' ').Replace('\n', ' '), @"[\\|\x60*_~\[\]<>]", @"\$&");
        return string.Join('\n', new[] { Line(cells[0].Select(Escape)), Line(Enumerable.Repeat("---", cells[0].Length)) }
            .Concat(cells.Skip(1).Select(row => Line(row.Select(Escape)))));
    }
}
