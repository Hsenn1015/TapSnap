using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text.Json;

namespace TapSnap.Windows;

internal enum RapidOcrLanguagePack { Chinese, Latin }

internal sealed record RapidOcrModelFile(string Name, string Url, string Sha256, bool Required);

internal sealed record RapidOcrResolvedModels(
    RapidOcrLanguagePack Pack,
    string DetPath,
    string ClsPath,
    string RecPath,
    string KeysPath,
    bool IsBundled,
    bool IsServer = false)
{
    public string CacheKey => $"{Pack}|{IsServer}|{DetPath}|{ClsPath}|{RecPath}|{KeysPath}";
}

internal readonly record struct OcrPreprocessPlan(int Scale, int Pad);

internal static class RapidOcrModelCatalog
{
    internal const string DetModelName = "ch_PP-OCRv5_mobile_det.onnx";
    internal const string ClsModelName = "ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx";
    internal const string ChineseRecModelName = "ch_PP-OCRv5_rec_mobile.onnx";
    internal const string ChineseDictName = "ppocrv5_dict.txt";
    internal const string LatinRecModelName = "latin_PP-OCRv5_rec_mobile_infer.onnx";
    internal const string LatinDictName = "ppocrv5_latin_dict.txt";
    internal const string ServerDetModelName = "ch_PP-OCRv5_server_det.onnx";
    internal const string ServerRecModelName = "ch_PP-OCRv5_rec_server_infer.onnx";

    internal static readonly RapidOcrModelFile[] ResampledModels =
    [
        new("PP-OCRv6_rec_small.onnx",
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
            "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884", true),
        new("ppocrv6_dict.txt",
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/paddle/PP-OCRv6/rec/PP-OCRv6_rec_small/ppocrv6_dict.txt",
            "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d", true)
    ];

    // Keep the v5 detector. A partial download must never pair a v6 recognizer with the v5 dictionary.
    internal static RapidOcrResolvedModels? ResolveResampled(RapidOcrResolvedModels source, string directory)
    {
        if (source.Pack != RapidOcrLanguagePack.Chinese || source.IsServer) return null;
        string rec = Path.Combine(directory, ResampledModels[0].Name);
        string keys = Path.Combine(directory, ResampledModels[1].Name);
        return File.Exists(rec) && File.Exists(keys)
            ? source with { RecPath = rec, KeysPath = keys, IsBundled = false } : null;
    }

    internal static readonly RapidOcrModelFile[] ServerModels =
    [
        new(
            ServerDetModelName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_server.onnx",
            "0f8846b1d4bba223a2a2f9d9b44022fbc22cc019051a602b41a7fda9667e4cad",
            true),
        new(
            ServerRecModelName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_server.onnx",
            "e09385400eaaaef34ceff54aeb7c4f0f1fe014c27fa8b9905d4709b65746562a",
            true)
    ];

    internal static readonly RapidOcrModelFile[] DefaultManifest =
    [
        new(
            ChineseRecModelName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_mobile.onnx",
            "5825fc7ebf84ae7a412be049820b4d86d77620f204a041697b0494669b1742c5",
            true),
        new(
            ChineseDictName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/paddle/PP-OCRv5/rec/ch_PP-OCRv5_rec_mobile/ppocrv5_dict.txt",
            "d1979e9f794c464c0d2e0b70a7fe14dd978e9dc644c0e71f14158cdf8342af1b",
            true),
        new(
            DetModelName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx",
            "4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae",
            false),
        new(
            ClsModelName,
            "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/cls/ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx",
            "54379ae5174d026780215fc748a7f31910dee36818e63d49e17dc598ecc82df7",
            false)
    ];

    internal static RapidOcrLanguagePack SelectPack(string language)
    {
        if (string.IsNullOrWhiteSpace(language))
            return RapidOcrLanguagePack.Chinese;

        var tokens = language.Split(['+', ',', ';', ' '], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        if (tokens.Length == 0)
            return RapidOcrLanguagePack.Chinese;

        foreach (string token in tokens)
        {
            string lower = token.ToLowerInvariant();
            if (lower is not ("en" or "eng" or "en-us" or "en-gb" or "en-au" or "en-ca" or "latin"))
                return RapidOcrLanguagePack.Chinese;
        }
        return RapidOcrLanguagePack.Latin;
    }

    internal static RapidOcrResolvedModels? Resolve(string language, string userModelsDirectory, string bundledModelsDirectory)
    {
        string[] roots = [userModelsDirectory, bundledModelsDirectory];
        string? cls = FindFile(roots, ClsModelName);
        if (cls is null)
            return null;

        string? mobileDet = FindFile(roots, DetModelName);
        var requested = SelectPack(language);
        if (requested == RapidOcrLanguagePack.Latin && mobileDet is not null)
        {
            if (FindFile(roots, LatinRecModelName) is { } latinRec && FindFile(roots, LatinDictName) is { } latinDict)
                return new RapidOcrResolvedModels(RapidOcrLanguagePack.Latin, mobileDet, cls, latinRec, latinDict,
                    IsUnder(latinRec, bundledModelsDirectory));
        }

        string? chDict = FindFile(roots, ChineseDictName);
        if (chDict is not null)
        {
            if (FindFile(roots, ServerDetModelName) is { } serverDet && FindFile(roots, ServerRecModelName) is { } serverRec)
                return new RapidOcrResolvedModels(RapidOcrLanguagePack.Chinese, serverDet, cls, serverRec, chDict,
                    IsUnder(serverRec, bundledModelsDirectory), IsServer: true);
            if (mobileDet is not null && FindFile(roots, ChineseRecModelName) is { } chRec)
                return new RapidOcrResolvedModels(RapidOcrLanguagePack.Chinese, mobileDet, cls, chRec, chDict,
                    IsUnder(chRec, bundledModelsDirectory));
        }

        return null;
    }

    internal static OcrPreprocessPlan ComputePreprocessPlan(int width, int height, int maxSide)
    {
        int longest = Math.Max(width, height);
        int shortest = Math.Min(width, height);
        int pad = Math.Clamp(shortest / 6, 12, 20);
        bool smallOrNarrow = longest < 1000 || shortest < 240;
        int scale = smallOrNarrow && (longest + pad * 2) * 2 <= maxSide ? 2 : 1;
        if (longest + pad * 2 > maxSide)
            pad = Math.Max(0, (maxSide - longest) / 2);
        return new OcrPreprocessPlan(scale, pad);
    }

    internal static RectangleF MapBoxFromPreprocessed(RectangleF box, OcrPreprocessPlan plan, int sourceWidth, int sourceHeight)
    {
        float inv = 1f / Math.Max(1, plan.Scale);
        float left = Math.Clamp(box.Left * inv - plan.Pad, 0f, sourceWidth);
        float top = Math.Clamp(box.Top * inv - plan.Pad, 0f, sourceHeight);
        float right = Math.Clamp(box.Right * inv - plan.Pad, left, sourceWidth);
        float bottom = Math.Clamp(box.Bottom * inv - plan.Pad, top, sourceHeight);
        return new RectangleF(left, top, right - left, bottom - top);
    }

    internal static IReadOnlyList<RecognizedLine> OrderVisualLines(IEnumerable<RecognizedLine> lines)
    {
        var items = lines.ToList();
        if (items.Count <= 1)
            return items;

        items.Sort((a, b) =>
        {
            float cyA = a.Bounds.Top + a.Bounds.Height * 0.5f;
            float cyB = b.Bounds.Top + b.Bounds.Height * 0.5f;
            int cmp = cyA.CompareTo(cyB);
            return cmp != 0 ? cmp : a.Bounds.Left.CompareTo(b.Bounds.Left);
        });

        var rows = new List<(float SumCenterY, float MinHeight, float MinTop, List<RecognizedLine> Members)>();
        foreach (var item in items)
        {
            float itemCy = item.Bounds.Top + item.Bounds.Height * 0.5f;
            float itemH = Math.Max(1f, item.Bounds.Height);
            int matchedRow = -1;
            for (int i = rows.Count - 1; i >= 0; i--)
            {
                var row = rows[i];
                float avgCy = row.SumCenterY / row.Members.Count;
                float tol = Math.Max(4f, Math.Min(row.MinHeight, itemH) * 0.45f);
                if (Math.Abs(itemCy - avgCy) <= tol)
                {
                    bool overlaps = row.Members.Any(m =>
                        Math.Min(m.Bounds.Bottom, item.Bounds.Bottom) > Math.Max(m.Bounds.Top, item.Bounds.Top));
                    if (overlaps)
                    {
                        matchedRow = i;
                        break;
                    }
                }
            }

            if (matchedRow >= 0)
            {
                var row = rows[matchedRow];
                row.Members.Add(item);
                rows[matchedRow] = (
                    row.SumCenterY + itemCy,
                    Math.Min(row.MinHeight, itemH),
                    Math.Min(row.MinTop, item.Bounds.Top),
                    row.Members);
            }
            else
            {
                rows.Add((itemCy, itemH, item.Bounds.Top, new List<RecognizedLine> { item }));
            }
        }

        rows.Sort((a, b) => a.MinTop.CompareTo(b.MinTop));
        var ordered = new List<RecognizedLine>(items.Count);
        foreach (var row in rows)
        {
            row.Members.Sort((a, b) => a.Bounds.Left.CompareTo(b.Bounds.Left));
            ordered.AddRange(row.Members);
        }
        return ordered;
    }

    internal static IReadOnlyList<RapidOcrModelFile> LoadManifest(string? manifestPath)
    {
        if (string.IsNullOrWhiteSpace(manifestPath) || !File.Exists(manifestPath))
            return DefaultManifest;
        try
        {
            using var document = JsonDocument.Parse(File.ReadAllText(manifestPath));
            if (!document.RootElement.TryGetProperty("files", out var files) || files.ValueKind != JsonValueKind.Array)
                return DefaultManifest;
            var entries = new List<RapidOcrModelFile>();
            foreach (var item in files.EnumerateArray())
            {
                string? name = item.TryGetProperty("name", out var n) ? n.GetString() : null;
                string? url = item.TryGetProperty("url", out var u) ? u.GetString() : null;
                string? sha = item.TryGetProperty("sha256", out var s) ? s.GetString() : null;
                bool required = item.TryGetProperty("required", out var r) && r.ValueKind == JsonValueKind.True;
                if (!string.IsNullOrWhiteSpace(name) && !string.IsNullOrWhiteSpace(url) && !string.IsNullOrWhiteSpace(sha))
                    entries.Add(new RapidOcrModelFile(name, url, sha.ToLowerInvariant(), required));
            }
            return entries.Count > 0 ? entries : DefaultManifest;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            return DefaultManifest;
        }
    }

    internal static RecognizedLine? BuildLine(string text, RectangleF lineBounds,
        IReadOnlyList<(string Text, RectangleF Bounds)>? words, int offsetX, int offsetY)
    {
        string trimmed = text.TrimEnd();
        if (trimmed.Length == 0 || lineBounds.Width <= 0 || lineBounds.Height <= 0)
            return null;

        var shiftedLine = new RectangleF(lineBounds.X + offsetX, lineBounds.Y + offsetY, lineBounds.Width, lineBounds.Height);
        var recognizedWords = new List<RecognizedWord>();
        if (words is { Count: > 0 })
        {
            foreach (var word in words)
            {
                string token = word.Text.Trim();
                if (token.Length == 0 || word.Bounds.Width <= 0 || word.Bounds.Height <= 0)
                    continue;
                recognizedWords.Add(new RecognizedWord(token,
                    new RectangleF(word.Bounds.X + offsetX, word.Bounds.Y + offsetY, word.Bounds.Width, word.Bounds.Height)));
            }
        }

        if (recognizedWords.Count == 0)
            recognizedWords.Add(new RecognizedWord(trimmed, shiftedLine));

        return new RecognizedLine(trimmed, shiftedLine, recognizedWords);
    }

    private static string? FindFile(IEnumerable<string> roots, string fileName)
    {
        foreach (string root in roots)
        {
            if (string.IsNullOrWhiteSpace(root)) continue;
            string candidate = Path.Combine(root, fileName);
            if (File.Exists(candidate))
                return candidate;
        }
        return null;
    }

    private static bool IsUnder(string path, string directory)
    {
        if (string.IsNullOrWhiteSpace(directory)) return false;
        string fullPath = Path.GetFullPath(path);
        string fullDirectory = Path.GetFullPath(directory).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
            + Path.DirectorySeparatorChar;
        return fullPath.StartsWith(fullDirectory, StringComparison.OrdinalIgnoreCase);
    }
}
