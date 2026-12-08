using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using RapidOcrNet;
using SkiaSharp;

namespace TapSnap.Windows;

internal sealed record RapidOcrModelStatus(bool Ready, bool IsBundled, string Summary, bool IsServer = false);

internal static class RapidOcrService
{
    private const int SinglePassMaxSide = 2200;
    private const int TileSize = 1800;
    private static readonly TimeSpan IdleUnloadDelay = TimeSpan.FromMinutes(5);
    private static readonly SemaphoreSlim Gate = new(1, 1);
    private static readonly HttpClient Downloader = new() { Timeout = TimeSpan.FromMinutes(5) };
    private static readonly Timer IdleTimer = new(_ => ReleaseIfIdle(), null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);

    private static RapidOcr? cachedEngine;
    private static string? cachedKey;
    private static long lastActivityTicks;

    internal static string UserModelsDirectory => Path.Combine(RecognitionService.SettingsDirectory, "ocr-models", "v5");
    internal static string BundledModelsDirectory => Path.Combine(AppContext.BaseDirectory, "models", "v5");
    private static string ManifestPath => Path.Combine(AppContext.BaseDirectory, "Recognition", "ocr-models.json");

    internal static RapidOcrModelStatus GetChineseModelStatus()
    {
        var resolved = RapidOcrModelCatalog.Resolve("", UserModelsDirectory, BundledModelsDirectory);
        if (resolved is null)
            return new RapidOcrModelStatus(false, false, "未安装中文模型（将自动回退系统 OCR）");
        if (resolved.IsServer)
            return new RapidOcrModelStatus(true, resolved.IsBundled, "已就绪（PP-OCRv5 Server 极致精度模型）", IsServer: true);
        return resolved.IsBundled
            ? new RapidOcrModelStatus(true, true, "已就绪（内置 PP-OCRv5 中英高精度模型）")
            : new RapidOcrModelStatus(true, false, "已就绪（本机已下载 PP-OCRv5 中英高精度模型）");
    }

    internal static async Task DownloadServerModelsAsync(IProgress<(string FileName, double Fraction)>? progress,
        CancellationToken cancellationToken)
    {
        Directory.CreateDirectory(UserModelsDirectory);
        var entries = RapidOcrModelCatalog.ServerModels;
        for (int index = 0; index < entries.Length; index++)
        {
            var (name, url) = entries[index];
            cancellationToken.ThrowIfCancellationRequested();
            string target = Path.Combine(UserModelsDirectory, name);
            if (File.Exists(target) && new FileInfo(target).Length > 1024 * 1024)
            {
                progress?.Report((name, (index + 1d) / entries.Length));
                continue;
            }

            string temp = $"{target}.{Guid.NewGuid():N}.download";
            try
            {
                using var response = await Downloader.GetAsync(url, HttpCompletionOption.ResponseHeadersRead, cancellationToken)
                    .ConfigureAwait(false);
                response.EnsureSuccessStatusCode();
                long? totalBytes = response.Content.Headers.ContentLength;
                await using var input = await response.Content.ReadAsStreamAsync(cancellationToken).ConfigureAwait(false);
                await using var output = new FileStream(temp, FileMode.Create, FileAccess.Write, FileShare.None, 65536, useAsync: true);
                var buffer = new byte[65536];
                long downloaded = 0;
                int read;
                while ((read = await input.ReadAsync(buffer, cancellationToken).ConfigureAwait(false)) > 0)
                {
                    await output.WriteAsync(buffer.AsMemory(0, read), cancellationToken).ConfigureAwait(false);
                    downloaded += read;
                    if (totalBytes is > 0)
                    {
                        double fileFraction = Math.Clamp((double)downloaded / totalBytes.Value, 0, 1);
                        progress?.Report((name, (index + fileFraction) / entries.Length));
                    }
                }
                await output.FlushAsync(cancellationToken).ConfigureAwait(false);
                output.Close();
                File.Move(temp, target, overwrite: true);
                progress?.Report((name, (index + 1d) / entries.Length));
            }
            finally
            {
                if (File.Exists(temp))
                {
                    try { File.Delete(temp); }
                    catch (IOException) { }
                }
            }
        }

        Release();
    }

    internal static void RemoveServerModels()
    {
        Release();
        foreach (var (name, _) in RapidOcrModelCatalog.ServerModels)
        {
            string target = Path.Combine(UserModelsDirectory, name);
            if (File.Exists(target))
            {
                try { File.Delete(target); }
                catch (IOException) { }
            }
        }
    }

    internal static RapidOcrResolvedModels? ResolveModels(string language) =>
        RapidOcrModelCatalog.Resolve(language, UserModelsDirectory, BundledModelsDirectory);

    internal static async Task<IReadOnlyList<RecognizedLine>?> TryReadAsync(BitmapSource source, string language,
        CancellationToken cancellationToken)
    {
        var resolved = ResolveModels(language);
        if (resolved is null)
            return null;
        return await ReadWithResolvedAsync(source, resolved, cancellationToken).ConfigureAwait(false);
    }

    internal static async Task<IReadOnlyList<RecognizedLine>> ReadRequiredAsync(BitmapSource source, string language,
        CancellationToken cancellationToken)
    {
        var resolved = ResolveModels(language)
            ?? throw new InvalidOperationException("PP-OCRv5 高精度模型尚未安装。请在「识别设置」中点击下载模型，或运行 Install-RapidOcrModels.ps1。");
        return await ReadWithResolvedAsync(source, resolved, cancellationToken).ConfigureAwait(false);
    }

    internal static async Task DownloadChineseModelsAsync(IProgress<(string FileName, double Fraction)>? progress,
        CancellationToken cancellationToken)
    {
        Directory.CreateDirectory(UserModelsDirectory);
        var manifest = RapidOcrModelCatalog.LoadManifest(ManifestPath);
        bool needAll = !File.Exists(Path.Combine(BundledModelsDirectory, RapidOcrModelCatalog.DetModelName)) ||
                       !File.Exists(Path.Combine(BundledModelsDirectory, RapidOcrModelCatalog.ClsModelName));
        var required = manifest.Where(entry => entry.Required || needAll).ToArray();

        for (int index = 0; index < required.Length; index++)
        {
            var entry = required[index];
            cancellationToken.ThrowIfCancellationRequested();
            string target = Path.Combine(UserModelsDirectory, entry.Name);
            if (File.Exists(target) && VerifySha256(target, entry.Sha256))
            {
                progress?.Report((entry.Name, (index + 1d) / required.Length));
                continue;
            }

            string temp = $"{target}.{Guid.NewGuid():N}.download";
            try
            {
                using var response = await Downloader.GetAsync(entry.Url, HttpCompletionOption.ResponseHeadersRead, cancellationToken)
                    .ConfigureAwait(false);
                response.EnsureSuccessStatusCode();
                long? totalBytes = response.Content.Headers.ContentLength;
                await using var input = await response.Content.ReadAsStreamAsync(cancellationToken).ConfigureAwait(false);
                await using var output = new FileStream(temp, FileMode.Create, FileAccess.Write, FileShare.None, 65536, useAsync: true);
                using var hasher = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                var buffer = new byte[65536];
                long downloaded = 0;
                int read;
                while ((read = await input.ReadAsync(buffer, cancellationToken).ConfigureAwait(false)) > 0)
                {
                    await output.WriteAsync(buffer.AsMemory(0, read), cancellationToken).ConfigureAwait(false);
                    hasher.AppendData(buffer, 0, read);
                    downloaded += read;
                    if (totalBytes is > 0)
                    {
                        double fileFraction = Math.Clamp((double)downloaded / totalBytes.Value, 0, 1);
                        progress?.Report((entry.Name, (index + fileFraction) / required.Length));
                    }
                }
                await output.FlushAsync(cancellationToken).ConfigureAwait(false);
                output.Close();

                string actualHash = Convert.ToHexString(hasher.GetHashAndReset()).ToLowerInvariant();
                if (!string.Equals(actualHash, entry.Sha256, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidOperationException($"模型 {entry.Name} 校验失败，请重试下载。");

                File.Move(temp, target, overwrite: true);
                progress?.Report((entry.Name, (index + 1d) / required.Length));
            }
            finally
            {
                if (File.Exists(temp))
                {
                    try { File.Delete(temp); }
                    catch (IOException) { }
                }
            }
        }

        Release();
    }

    internal static void Release()
    {
        if (!Gate.Wait(0))
            return;
        try
        {
            DisposeEngineNoLock();
        }
        finally
        {
            Gate.Release();
        }
    }

    private static void ReleaseIfIdle()
    {
        if (!Gate.Wait(0))
            return;
        try
        {
            if (cachedEngine is null)
                return;
            long elapsedTicks = DateTime.UtcNow.Ticks - Volatile.Read(ref lastActivityTicks);
            long remainingTicks = IdleUnloadDelay.Ticks - elapsedTicks;
            if (remainingTicks <= 0)
                DisposeEngineNoLock();
            else
                IdleTimer.Change(TimeSpan.FromTicks(remainingTicks) + TimeSpan.FromMilliseconds(200), Timeout.InfiniteTimeSpan);
        }
        finally
        {
            Gate.Release();
        }
    }

    private static void ScheduleIdleUnloadNoLock()
    {
        Volatile.Write(ref lastActivityTicks, DateTime.UtcNow.Ticks);
        IdleTimer.Change(IdleUnloadDelay, Timeout.InfiniteTimeSpan);
    }

    private static void DisposeEngineNoLock()
    {
        cachedEngine?.Dispose();
        cachedEngine = null;
        cachedKey = null;
        IdleTimer.Change(Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
    }

    private static async Task<IReadOnlyList<RecognizedLine>> ReadWithResolvedAsync(BitmapSource source,
        RapidOcrResolvedModels resolved, CancellationToken cancellationToken)
    {
        if (source.PixelWidth < 2 || source.PixelHeight < 2)
            return [];

        return await Task.Run(() =>
        {
            Gate.Wait(cancellationToken);
            try
            {
                cancellationToken.ThrowIfCancellationRequested();
                var engine = GetOrInitEngineNoLock(resolved);
                var options = CreateScreenshotOptions();
                var output = new List<RecognizedLine>();

                if (source.PixelWidth <= SinglePassMaxSide && source.PixelHeight <= SinglePassMaxSide)
                {
                    var plan = RapidOcrModelCatalog.ComputePreprocessPlan(source.PixelWidth, source.PixelHeight, SinglePassMaxSide);
                    using var bitmap = PrepareBitmap(source, plan);
                    var result = engine.Detect(bitmap, options, cancellationToken);
                    AppendBlocks(output, result, offsetX: 0, offsetY: 0, source.PixelWidth, source.PixelHeight, plan, accept: null);
                }
                else
                {
                    foreach (var tile in RecognitionEngine.Tiles(source, TileSize))
                    {
                        cancellationToken.ThrowIfCancellationRequested();
                        if (tile.Image.PixelWidth < 2 || tile.Image.PixelHeight < 2)
                            continue;
                        var plan = RapidOcrModelCatalog.ComputePreprocessPlan(tile.Image.PixelWidth, tile.Image.PixelHeight, SinglePassMaxSide);
                        using var bitmap = PrepareBitmap(tile.Image, plan);
                        var result = engine.Detect(bitmap, options, cancellationToken);
                        AppendBlocks(output, result, tile.X, tile.Y, tile.Image.PixelWidth, tile.Image.PixelHeight, plan, tile.Accept);
                    }
                }

                return RecognitionEngine.OrderLines(output);
            }
            finally
            {
                if (cachedEngine is not null)
                    ScheduleIdleUnloadNoLock();
                Gate.Release();
            }
        }, cancellationToken).ConfigureAwait(false);
    }

    private static RapidOcr GetOrInitEngineNoLock(RapidOcrResolvedModels resolved)
    {
        if (cachedEngine is not null && cachedKey == resolved.CacheKey)
            return cachedEngine;

        DisposeEngineNoLock();
        var engine = new RapidOcr();
        try
        {
            var modelSet = RapidOcrModelSet.PPOCRv5Latin with
            {
                DetModelPath = resolved.DetPath,
                ClsModelPath = resolved.ClsPath,
                RecModelPath = resolved.RecPath,
                KeysPath = resolved.KeysPath
            };
            int threads = Math.Clamp(Environment.ProcessorCount / 2, 1, 4);
            using var sessionOptions = RapidOcr.GetDefaultSessionOptions(threads);
            engine.InitModels(modelSet, sessionOptions);
            cachedEngine = engine;
            cachedKey = resolved.CacheKey;
            ScheduleIdleUnloadNoLock();
            return engine;
        }
        catch
        {
            engine.Dispose();
            throw;
        }
    }

    private static RapidOcrOptions CreateScreenshotOptions() => RapidOcrOptions.PythonCompat with
    {
        Padding = 0,
        ImgResize = 0,
        LimitSideLen = 2048,
        MaxSideLen = SinglePassMaxSide,
        MinSideLen = 12,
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

    private static void AppendBlocks(List<RecognizedLine> output, OcrResult result, int offsetX, int offsetY,
        int tileWidth, int tileHeight, OcrPreprocessPlan plan, Func<Rect, bool>? accept)
    {
        if (result.TextBlocks is null || result.TextBlocks.Length == 0)
            return;

        int preWidth = (tileWidth + plan.Pad * 2) * plan.Scale;
        int preHeight = (tileHeight + plan.Pad * 2) * plan.Scale;
        foreach (var block in result.TextBlocks)
        {
            if (string.IsNullOrWhiteSpace(block.Text) || block.BoxPoints is not { Length: >= 4 })
                continue;
            var rawLineRect = BoundingBox(block.BoxPoints, preWidth, preHeight);
            var lineRect = RapidOcrModelCatalog.MapBoxFromPreprocessed(rawLineRect, plan, tileWidth, tileHeight);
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
                    var wordRect = RapidOcrModelCatalog.MapBoxFromPreprocessed(rawWordRect, plan, tileWidth, tileHeight);
                    if (wordRect.Width > 0 && wordRect.Height > 0)
                        wordBoxes.Add((word.Text, wordRect));
                }
            }

            if (RapidOcrModelCatalog.BuildLine(block.Text, lineRect, wordBoxes, offsetX, offsetY) is { } line &&
                (accept is null || accept(RecognitionService.ToRect(line.Bounds))))
            {
                output.Add(line);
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

    private static SKBitmap PrepareBitmap(BitmapSource source, OcrPreprocessPlan plan)
    {
        var raw = ToSkBitmap(source);
        if (plan.Pad == 0 && plan.Scale <= 1)
            return raw;

        try
        {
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
        finally
        {
            raw.Dispose();
        }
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

    private static SKBitmap ToSkBitmap(BitmapSource source)
    {
        int width = source.PixelWidth;
        int height = source.PixelHeight;
        bool hasAlpha = source.Format == PixelFormats.Bgra32 ||
                        source.Format == PixelFormats.Pbgra32 ||
                        source.Format == PixelFormats.Rgba64 ||
                        source.Format == PixelFormats.Prgba64 ||
                        source.Format == PixelFormats.Rgba128Float ||
                        source.Format == PixelFormats.Prgba128Float;

        if (!hasAlpha)
        {
            var bgr = source.Format == PixelFormats.Bgr32
                ? source
                : new FormatConvertedBitmap(source, PixelFormats.Bgr32, null, 0);
            var bitmap = new SKBitmap(new SKImageInfo(width, height, SKColorType.Bgra8888, SKAlphaType.Opaque));
            bgr.CopyPixels(Int32Rect.Empty, bitmap.GetPixels(), bitmap.ByteCount, bitmap.RowBytes);
            return bitmap;
        }

        var premul = source.Format == PixelFormats.Pbgra32
            ? source
            : new FormatConvertedBitmap(source, PixelFormats.Pbgra32, null, 0);
        using var transparent = new SKBitmap(new SKImageInfo(width, height, SKColorType.Bgra8888, SKAlphaType.Premul));
        premul.CopyPixels(Int32Rect.Empty, transparent.GetPixels(), transparent.ByteCount, transparent.RowBytes);

        // Choose a contrasting backdrop for transparent captures (dark backdrop for light text, white for dark text).
        var backdrop = ChooseAlphaBackdrop(transparent);
        var opaque = new SKBitmap(new SKImageInfo(width, height, SKColorType.Bgra8888, SKAlphaType.Opaque));
        using (var canvas = new SKCanvas(opaque))
        {
            canvas.Clear(backdrop);
            canvas.DrawBitmap(transparent, 0, 0);
        }
        return opaque;
    }

    private static SKColor ChooseAlphaBackdrop(SKBitmap transparent)
    {
        int stepX = Math.Max(1, transparent.Width / 32);
        int stepY = Math.Max(1, transparent.Height / 32);
        long lumaSum = 0, opaqueCount = 0;
        for (int y = 0; y < transparent.Height; y += stepY)
        {
            for (int x = 0; x < transparent.Width; x += stepX)
            {
                var c = transparent.GetPixel(x, y);
                if (c.Alpha >= 96)
                {
                    lumaSum += (c.Red * 299 + c.Green * 587 + c.Blue * 114) / 1000;
                    opaqueCount++;
                }
            }
        }
        return opaqueCount > 0 && (lumaSum / opaqueCount) > 175
            ? new SKColor(24, 26, 32)
            : SKColors.White;
    }

    private static bool VerifySha256(string filePath, string expectedHex)
    {
        try
        {
            using var stream = File.OpenRead(filePath);
            string actual = Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
            return string.Equals(actual, expectedHex, StringComparison.OrdinalIgnoreCase);
        }
        catch (IOException)
        {
            return false;
        }
    }
}
