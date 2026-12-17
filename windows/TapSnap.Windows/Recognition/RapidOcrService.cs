using System;
using System.Collections.Generic;
using Rectangle = System.Drawing.Rectangle;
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
    private static readonly TimeSpan IdleUnloadDelay = TimeSpan.FromMinutes(5);
    private static readonly SemaphoreSlim Gate = new(1, 1);
    private static readonly HttpClient Downloader = new() { Timeout = TimeSpan.FromMinutes(5) };
    private static readonly Timer IdleTimer = new(_ => ReleaseIfIdle(), null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);

    private static RapidOcr? cachedEngine;
    private static TextRecognizer? cachedRecognizer;
    private static RapidOcr? resampledEngine;
    private static TextRecognizer? resampledRecognizer;
    private static string? cachedKey;
    private static long lastActivityTicks;

    internal static string UserModelsDirectory => Path.Combine(RecognitionService.SettingsDirectory, "ocr-models", "v5");
    private static string ResampledDirectory => Path.Combine(RecognitionService.SettingsDirectory, "ocr-models", "v6");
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

    internal static Task DownloadServerModelsAsync(IProgress<(string FileName, double Fraction)>? progress,
        CancellationToken cancellationToken) =>
        DownloadModelsAsync(RapidOcrModelCatalog.ServerModels, progress, cancellationToken);

    internal static bool HasResampledModels => RapidOcrModelCatalog.ResampledModels.All(model =>
        File.Exists(Path.Combine(ResampledDirectory, model.Name)));

    internal static Task DownloadResampledModelsAsync(IProgress<(string FileName, double Fraction)>? progress,
        CancellationToken cancellationToken) =>
        DownloadModelsAsync(RapidOcrModelCatalog.ResampledModels, progress, cancellationToken, ResampledDirectory);

    internal static void RemoveResampledModels() => RemoveModels(RapidOcrModelCatalog.ResampledModels, ResampledDirectory);
    internal static void RemoveServerModels() => RemoveModels(RapidOcrModelCatalog.ServerModels, UserModelsDirectory);

    private static void RemoveModels(RapidOcrModelFile[] models, string directory)
    {
        Release();
        foreach (var model in models)
        {
            string target = Path.Combine(directory, model.Name);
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

    internal static Task DownloadChineseModelsAsync(IProgress<(string FileName, double Fraction)>? progress,
        CancellationToken cancellationToken)
    {
        var manifest = RapidOcrModelCatalog.LoadManifest(ManifestPath);
        bool needAll = !File.Exists(Path.Combine(BundledModelsDirectory, RapidOcrModelCatalog.DetModelName)) ||
                       !File.Exists(Path.Combine(BundledModelsDirectory, RapidOcrModelCatalog.ClsModelName));
        var required = manifest.Where(entry => entry.Required || needAll).ToArray();

        return DownloadModelsAsync(required, progress, cancellationToken);
    }

    private static async Task DownloadModelsAsync(RapidOcrModelFile[] required,
        IProgress<(string FileName, double Fraction)>? progress, CancellationToken cancellationToken, string? directory = null)
    {
        directory ??= UserModelsDirectory;
        Directory.CreateDirectory(directory);
        for (int index = 0; index < required.Length; index++)
        {
            var entry = required[index];
            cancellationToken.ThrowIfCancellationRequested();
            string target = Path.Combine(directory, entry.Name);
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
        resampledRecognizer?.Dispose();
        resampledRecognizer = null;
        resampledEngine?.Dispose();
        resampledEngine = null;
        cachedRecognizer?.Dispose();
        cachedRecognizer = null;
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
                SKBitmap Crop(Rectangle area) => ToSkBitmap(
                    area.Width == source.PixelWidth && area.Height == source.PixelHeight ? source :
                    new CroppedBitmap(source, new Int32Rect(area.X, area.Y, area.Width, area.Height)));
                var extra = RapidOcrModelCatalog.ResolveResampled(resolved, ResampledDirectory);
                IReadOnlyList<RecognizedLine> ReadResampled()
                {
                    if (resampledEngine is null)
                    {
                        if (!RapidOcrModelCatalog.ResampledModels.All(m =>
                            VerifySha256(Path.Combine(ResampledDirectory, m.Name), m.Sha256)))
                            return [];
                        resampledEngine = CreateEngine(extra!);
                    }
                    return RapidOcrPipeline.Read(source.PixelWidth, source.PixelHeight, Crop, resampledEngine,
                        cancellationToken, () => resampledRecognizer ??= CreateRecognizer(extra!));
                }
                return RapidOcrPipeline.Read(source.PixelWidth, source.PixelHeight, Crop, engine, cancellationToken,
                    () => cachedRecognizer ??= CreateRecognizer(resolved), extra is null ? null : ReadResampled);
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
        cachedEngine = CreateEngine(resolved);
        cachedKey = resolved.CacheKey;
        ScheduleIdleUnloadNoLock();
        return cachedEngine;
    }

    private static RapidOcr CreateEngine(RapidOcrResolvedModels resolved)
    {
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
            return engine;
        }
        catch
        {
            engine.Dispose();
            throw;
        }
    }

    private static TextRecognizer CreateRecognizer(RapidOcrResolvedModels resolved)
    {
        var recognizer = new TextRecognizer();
        try
        {
            recognizer.InitModel(resolved.RecPath, resolved.KeysPath, Math.Clamp(Environment.ProcessorCount / 2, 1, 4));
            return recognizer;
        }
        catch
        {
            recognizer.Dispose();
            throw;
        }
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
