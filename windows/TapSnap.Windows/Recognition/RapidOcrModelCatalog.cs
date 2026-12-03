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
    bool IsBundled)
{
    public string CacheKey => $"{Pack}|{DetPath}|{ClsPath}|{RecPath}|{KeysPath}";
}

internal static class RapidOcrModelCatalog
{
    internal const string DetModelName = "ch_PP-OCRv5_mobile_det.onnx";
    internal const string ClsModelName = "ch_PP-LCNet_x0_25_textline_ori_cls_mobile.onnx";
    internal const string ChineseRecModelName = "ch_PP-OCRv5_rec_mobile.onnx";
    internal const string ChineseDictName = "ppocrv5_dict.txt";
    internal const string LatinRecModelName = "latin_PP-OCRv5_rec_mobile_infer.onnx";
    internal const string LatinDictName = "ppocrv5_latin_dict.txt";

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
        string? det = FindFile(roots, DetModelName);
        string? cls = FindFile(roots, ClsModelName);
        if (det is null || cls is null)
            return null;

        var requested = SelectPack(language);
        if (requested == RapidOcrLanguagePack.Latin)
        {
            if (FindFile(roots, LatinRecModelName) is { } latinRec && FindFile(roots, LatinDictName) is { } latinDict)
                return new RapidOcrResolvedModels(RapidOcrLanguagePack.Latin, det, cls, latinRec, latinDict,
                    IsUnder(latinRec, bundledModelsDirectory));
        }

        if (FindFile(roots, ChineseRecModelName) is { } chRec && FindFile(roots, ChineseDictName) is { } chDict)
            return new RapidOcrResolvedModels(RapidOcrLanguagePack.Chinese, det, cls, chRec, chDict,
                IsUnder(chRec, bundledModelsDirectory));

        return null;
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
        string trimmed = text.Trim();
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
