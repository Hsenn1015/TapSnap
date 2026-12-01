using System;
using System.Text.Json;

namespace TapSnap.Windows;

internal readonly record struct SemVer(int Major, int Minor, int Patch, string? Prerelease) : IComparable<SemVer>
{
    public int CompareTo(SemVer other)
    {
        int cmp = Major.CompareTo(other.Major);
        if (cmp != 0) return cmp;
        cmp = Minor.CompareTo(other.Minor);
        if (cmp != 0) return cmp;
        cmp = Patch.CompareTo(other.Patch);
        if (cmp != 0) return cmp;

        bool thisPre = !string.IsNullOrEmpty(Prerelease);
        bool otherPre = !string.IsNullOrEmpty(other.Prerelease);
        if (!thisPre && !otherPre) return 0;
        if (!thisPre) return 1;
        if (!otherPre) return -1;
        return string.Compare(Prerelease, other.Prerelease, StringComparison.OrdinalIgnoreCase);
    }

    public static bool TryParse(string? raw, out SemVer version)
    {
        version = default;
        if (string.IsNullOrWhiteSpace(raw)) return false;
        string text = raw.Trim();
        if (text.StartsWith('v') || text.StartsWith('V')) text = text[1..];
        int plus = text.IndexOf('+');
        if (plus >= 0) text = text[..plus];

        string? prerelease = null;
        int dash = text.IndexOf('-');
        if (dash >= 0)
        {
            prerelease = text[(dash + 1)..];
            text = text[..dash];
        }

        string[] parts = text.Split('.');
        if (parts.Length is < 2 or > 4) return false;
        if (!int.TryParse(parts[0], out int major) || major < 0) return false;
        if (!int.TryParse(parts[1], out int minor) || minor < 0) return false;
        int patch = 0;
        if (parts.Length >= 3 && (!int.TryParse(parts[2], out patch) || patch < 0)) return false;
        version = new SemVer(major, minor, patch, prerelease);
        return true;
    }
}

internal sealed record ReleaseAssetInfo(string Name, string DownloadUrl, long Size);

internal sealed record UpdateReleaseInfo(
    string Tag,
    string HtmlUrl,
    string Notes,
    bool IsPrerelease,
    ReleaseAssetInfo? InstallerAsset,
    ReleaseAssetInfo? PortableAsset,
    ReleaseAssetInfo? ChecksumAsset);

internal static class UpdateMetadata
{
    public const string LatestReleaseApiUrl = "https://api.github.com/repos/Hsenn1015/TapSnap/releases/latest";
    public const string ReleasesPageUrl = "https://github.com/Hsenn1015/TapSnap/releases";

    public static string FormatDisplayVersion(string raw) =>
        raw.StartsWith('v') || raw.StartsWith('V') ? raw : $"v{raw}";

    public static bool IsNewerVersion(string currentRaw, string candidateRaw) =>
        SemVer.TryParse(currentRaw, out var current) &&
        SemVer.TryParse(candidateRaw, out var candidate) &&
        candidate.CompareTo(current) > 0;

    public static bool IsTrustedDownloadUrl(string? url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps)
            return false;
        string host = uri.Host;
        return host.Equals("github.com", StringComparison.OrdinalIgnoreCase) ||
               host.EndsWith(".githubusercontent.com", StringComparison.OrdinalIgnoreCase);
    }

    public static UpdateReleaseInfo? ParseReleaseJson(string json, string archTag)
    {
        using var doc = JsonDocument.Parse(json);
        var root = doc.RootElement;
        if (root.TryGetProperty("draft", out var draftProp) && draftProp.ValueKind == JsonValueKind.True)
            return null;

        string tag = root.TryGetProperty("tag_name", out var tagProp) ? (tagProp.GetString() ?? "").Trim() : "";
        if (tag.Length == 0) return null;

        string htmlUrl = root.TryGetProperty("html_url", out var htmlProp) ? (htmlProp.GetString() ?? ReleasesPageUrl) : ReleasesPageUrl;
        if (!IsTrustedDownloadUrl(htmlUrl)) htmlUrl = ReleasesPageUrl;

        string body = root.TryGetProperty("body", out var bodyProp) ? (bodyProp.GetString() ?? "").Trim() : "";
        bool prerelease = root.TryGetProperty("prerelease", out var preProp) && preProp.ValueKind == JsonValueKind.True;

        ReleaseAssetInfo? installer = null;
        ReleaseAssetInfo? portable = null;
        ReleaseAssetInfo? checksum = null;
        string setupSuffix = $"-windows-{archTag}-Setup.exe";
        string zipSuffix = $"-windows-{archTag}.zip";

        if (root.TryGetProperty("assets", out var assetsProp) && assetsProp.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in assetsProp.EnumerateArray())
            {
                string name = item.TryGetProperty("name", out var n) ? (n.GetString() ?? "") : "";
                string url = item.TryGetProperty("browser_download_url", out var u) ? (u.GetString() ?? "") : "";
                long size = item.TryGetProperty("size", out var s) && s.TryGetInt64(out long bytes) ? bytes : 0;
                if (name.Length == 0 || !IsTrustedDownloadUrl(url)) continue;

                if (name.EndsWith(setupSuffix, StringComparison.OrdinalIgnoreCase))
                    installer = new ReleaseAssetInfo(name, url, size);
                else if (name.EndsWith(zipSuffix, StringComparison.OrdinalIgnoreCase))
                    portable = new ReleaseAssetInfo(name, url, size);
                else if (name.Equals("SHA256SUMS.txt", StringComparison.OrdinalIgnoreCase))
                    checksum = new ReleaseAssetInfo(name, url, size);
            }
        }

        return new UpdateReleaseInfo(tag, htmlUrl, body, prerelease, installer, portable, checksum);
    }

    public static string? ParseSha256Sums(string content, string fileName)
    {
        foreach (string rawLine in content.Split('\n'))
        {
            string line = rawLine.Trim();
            if (line.Length < 66) continue;
            int split = line.IndexOfAny([' ', '\t']);
            if (split != 64) continue;
            string hash = line[..64];
            string target = line[split..].TrimStart(' ', '\t', '*');
            if (target.Equals(fileName, StringComparison.OrdinalIgnoreCase))
                return hash.ToLowerInvariant();
        }
        return null;
    }
}
