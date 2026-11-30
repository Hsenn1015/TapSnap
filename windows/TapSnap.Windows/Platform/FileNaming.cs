using System;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;

namespace TapSnap.Windows;

internal enum CaptureFileNamingMode
{
    DefaultTimestamp,
    TimestampOnly,
    CustomPrefixSequence,
    SourceAppTimestamp
}

internal static class FileNaming
{
    public static readonly (CaptureFileNamingMode Mode, string DisplayName)[] Modes =
    [
        (CaptureFileNamingMode.DefaultTimestamp, "TapSnap_日期时间"),
        (CaptureFileNamingMode.TimestampOnly, "仅日期时间"),
        (CaptureFileNamingMode.CustomPrefixSequence, "自定义前缀 + 序号"),
        (CaptureFileNamingMode.SourceAppTimestamp, "来源应用 + 日期时间")
    ];

    public static CaptureFileNamingMode ParseMode(string? raw) =>
        Enum.TryParse<CaptureFileNamingMode>(raw, ignoreCase: true, out var mode)
            ? mode
            : CaptureFileNamingMode.DefaultTimestamp;

    public static string DisplayName(CaptureFileNamingMode mode) =>
        Modes.FirstOrDefault(item => item.Mode == mode).DisplayName ?? "TapSnap_日期时间";

    public static string TimestampString(DateTime? now = null) =>
        (now ?? DateTime.Now).ToString("yyyy-MM-dd_HH-mm-ss", CultureInfo.InvariantCulture);

    public static string DefaultFileName(DateTime? now = null) =>
        $"TapSnap_{TimestampString(now)}";

    /// 清洗文件名片段，移除路径分隔符、非法字符、控制字符和首尾空白/点号，并限制长度。
    public static string SanitizeComponent(string? raw, int maxLength = 40)
    {
        if (string.IsNullOrWhiteSpace(raw)) return "";
        var sb = new StringBuilder(raw.Length);
        foreach (char ch in raw)
        {
            if (ch is '/' or '\\' or ':' or '*' or '?' or '"' or '<' or '>' or '|' ||
                char.IsControl(ch) || ch is '\r' or '\n')
                sb.Append('-');
            else
                sb.Append(ch);
        }
        string cleaned = sb.ToString().Trim(' ', '\t', '.');
        while (cleaned.Contains("--", StringComparison.Ordinal))
            cleaned = cleaned.Replace("--", "-", StringComparison.Ordinal);
        cleaned = cleaned.Trim('-', ' ');
        if (cleaned.Length > maxLength)
            cleaned = cleaned[..maxLength].Trim('-', ' ', '.');
        return cleaned;
    }

    /// 按「前缀-001」扫描目录中的最大序号并递增，例如 退款流程-001、退款流程-002。
    public static string NextSequentialFileName(string? prefix, string directory, string format)
    {
        string safePrefix = SanitizeComponent(prefix);
        string effectivePrefix = safePrefix.Length == 0 ? "TapSnap" : safePrefix;
        string ext = NormalizeExtension(format);
        string prefixWithDash = effectivePrefix + "-";
        int maxIndex = 0;

        if (!string.IsNullOrWhiteSpace(directory) && Directory.Exists(directory))
        {
            try
            {
                foreach (string file in Directory.EnumerateFiles(directory))
                {
                    if (!Path.GetExtension(file).Equals(ext, StringComparison.OrdinalIgnoreCase)) continue;
                    string stem = Path.GetFileNameWithoutExtension(file);
                    if (!stem.StartsWith(prefixWithDash, StringComparison.Ordinal)) continue;
                    string remainder = stem[prefixWithDash.Length..];
                    if (remainder.Length > 0 && remainder.All(c => c is >= '0' and <= '9') &&
                        int.TryParse(remainder, NumberStyles.None, CultureInfo.InvariantCulture, out int number) &&
                        number > maxIndex)
                    {
                        maxIndex = number;
                    }
                }
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }

        return $"{effectivePrefix}-{maxIndex + 1:D3}";
    }

    /// 按命名方式解析不含扩展名的基础文件名。
    public static string ResolveFileName(
        CaptureFileNamingMode mode,
        string? customPrefix,
        string directory,
        string format,
        string? sourceAppName = null,
        DateTime? now = null)
    {
        return mode switch
        {
            CaptureFileNamingMode.TimestampOnly => TimestampString(now),
            CaptureFileNamingMode.CustomPrefixSequence => NextSequentialFileName(customPrefix, directory, format),
            CaptureFileNamingMode.SourceAppTimestamp =>
                SanitizeComponent(sourceAppName) is { Length: > 0 } app
                    ? $"{app}_{TimestampString(now)}"
                    : TimestampString(now),
            _ => DefaultFileName(now)
        };
    }

    /// 生成设置页的实时文件名示例（含扩展名）。
    public static string ExampleFileName(CaptureFileNamingMode mode, string? customPrefix, string format, DateTime? now = null)
    {
        string ext = NormalizeExtension(format);
        string stem = mode switch
        {
            CaptureFileNamingMode.TimestampOnly => TimestampString(now),
            CaptureFileNamingMode.CustomPrefixSequence =>
                $"{(SanitizeComponent(customPrefix) is { Length: > 0 } p ? p : "TapSnap")}-001",
            CaptureFileNamingMode.SourceAppTimestamp => $"Chrome_{TimestampString(now)}",
            _ => DefaultFileName(now)
        };
        return stem + ext;
    }

    /// 原子排他写入文件；遇重名自动按 _2、_3 递增，绝不覆盖已有截图。
    public static string WriteUniqueBytes(string directory, string baseName, string format, byte[] data)
    {
        Directory.CreateDirectory(directory);
        string safeBase = SanitizeComponent(baseName, maxLength: 120);
        if (safeBase.Length == 0) safeBase = DefaultFileName();
        string ext = NormalizeExtension(format);

        for (int attempt = 1; attempt <= 10_000; attempt++)
        {
            string candidateName = attempt == 1 ? safeBase : $"{safeBase}_{attempt}";
            string candidatePath = Path.Combine(directory, candidateName + ext);
            if (File.Exists(candidatePath)) continue;
            try
            {
                using var stream = new FileStream(candidatePath, FileMode.CreateNew, FileAccess.Write, FileShare.None);
                stream.Write(data, 0, data.Length);
                return candidatePath;
            }
            catch (IOException) when (File.Exists(candidatePath))
            {
                continue;
            }
        }

        string fallback = Path.Combine(directory, $"{safeBase}_{Guid.NewGuid():N}{ext}");
        using (var stream = new FileStream(fallback, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            stream.Write(data, 0, data.Length);
        return fallback;
    }

    public static string NormalizeExtension(string? format)
    {
        string cleaned = (format ?? "png").Trim().TrimStart('.').ToLowerInvariant();
        if (cleaned.Length == 0) cleaned = "png";
        if (cleaned == "jpeg") cleaned = "jpg";
        return "." + cleaned;
    }
}
