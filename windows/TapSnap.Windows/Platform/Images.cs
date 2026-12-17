using System;
using System.Collections.Generic;
using System.IO;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;
using DrawingRect = System.Drawing.Rectangle;

namespace TapSnap.Windows;

internal static class Images
{
    public static BitmapSource? ClipboardImage()
    {
        if (Clipboard.GetData("PNG") is MemoryStream png)
        {
            try { png.Position = 0; return Decode(png); }
            catch (Exception error) when (error is IOException or NotSupportedException or ArgumentException) { }
        }
        return Clipboard.GetImage();
    }

    public static BitmapSource? OpenImage(bool pngOnly = false)
    {
        var dialog = new OpenFileDialog { Filter = pngOnly ? "PNG 图片|*.png" :
            "图片|*.png;*.jpg;*.jpeg;*.webp;*.avif;*.heic;*.tif;*.tiff;*.bmp;*.gif" };
        if (dialog.ShowDialog() != true) return null;
        try { return Read(dialog.FileName); }
        catch (Exception error) { MessageBox.Show(error.Message, "无法打开图片"); return null; }
    }
    public static void Copy(BitmapSource image) => SetClipboard(image, EncodePng(image));

    internal static async Task CopyOriginalAsync(BitmapSource image, Func<bool> isCurrent, ClipboardHistory? history = null)
    {
        try
        {
            var dispatcher = Dispatcher.CurrentDispatcher;
            uint sequence = ClipboardHistory.GetClipboardSequenceNumber();
            var source = image.IsFrozen ? image : (BitmapSource)image.GetAsFrozen();
            var png = await Task.Run(() => EncodePng(source)).ConfigureAwait(false);
            await dispatcher.InvokeAsync(() =>
            {
                // A later user copy, another capture or a privacy scan supersedes the original.
                if (!isCurrent() || ClipboardHistory.GetClipboardSequenceNumber() != sequence) return;
                SetClipboard(source, png);
                history?.RememberPng(source, png);
            }, DispatcherPriority.Background);
        }
        catch { } // Automatic copy is best effort, even when the clipboard is busy.
    }

    private static byte[] EncodePng(BitmapSource image)
    {
        using var stream = new MemoryStream();
        Encode(image, stream, ".png");
        return stream.ToArray();
    }

    private static void SetClipboard(BitmapSource image, byte[] png)
    {
        var data = new DataObject();
        data.SetData("PNG", new MemoryStream(png), false);
        data.SetImage(image);
        Clipboard.SetDataObject(data, true);
    }

    public static bool SaveWithDialog(BitmapSource image, string? directory = null, string format = "png", string? suggestedFileName = null)
    {
        var picker = new SaveFileDialog
        {
            FileName = string.IsNullOrWhiteSpace(suggestedFileName)
                ? FileNaming.DefaultFileName()
                : suggestedFileName,
            Filter = "PNG 图片|*.png|JPEG 图片|*.jpg|WebP 图片|*.webp|AVIF 图片|*.avif|HEIC 图片|*.heic|TIFF 图片|*.tiff|BMP 图片|*.bmp|GIF 图片|*.gif",
            AddExtension = true
        };
        picker.FilterIndex = Math.Max(1, Array.IndexOf(Settings.SaveFormats, format) + 1);
        if (Directory.Exists(directory)) picker.InitialDirectory = directory;
        if (picker.ShowDialog() != true) return false;
        try { Save(image, picker.FileName); return true; }
        catch (NotSupportedException ex)
        {
            MessageBox.Show(ex.Message, "无法保存图片", MessageBoxButton.OK, MessageBoxImage.Warning);
            return false;
        }
    }

    /// 原子排他保存截图到目标目录；遇重名自动按 _2、_3 递增，返回最终文件路径。
    public static string SaveUnique(BitmapSource image, string directory, string baseName, string format)
    {
        string ext = FileNaming.NormalizeExtension(format);
        using var encoded = new MemoryStream();
        Encode(image, encoded, ext);
        return FileNaming.WriteUniqueBytes(directory, baseName, ext, encoded.ToArray());
    }

    public static void Save(BitmapSource image, string path)
    {
        var extension = Path.GetExtension(path).ToLowerInvariant();
        if (AdvancedImageFormats.Supports(extension))
        {
            // Do not replace an existing file if an optional codec fails.
            using var encoded = new MemoryStream();
            Encode(image, encoded, extension);
            encoded.Position = 0;
            using var file = File.Create(path);
            encoded.CopyTo(file);
            return;
        }
        using var stream = File.Create(path);
        Encode(image, stream, extension);
    }

    public static void Encode(BitmapSource image, Stream stream, string extension)
    {
        extension = extension.ToLowerInvariant();
        if (AdvancedImageFormats.Supports(extension))
        {
            AdvancedImageFormats.Encode(image, stream, extension);
            return;
        }
        BitmapEncoder encoder = extension switch
        {
            ".jpg" or ".jpeg" => new JpegBitmapEncoder { QualityLevel = 95 },
            ".gif" => new GifBitmapEncoder(),
            ".bmp" => new BmpBitmapEncoder(),
            ".tiff" or ".tif" => new TiffBitmapEncoder(),
            _ => new PngBitmapEncoder()
        };
        encoder.Frames.Add(BitmapFrame.Create(image));
        encoder.Save(stream);
    }

    public static BitmapSource Read(string path)
    {
        using var stream = File.OpenRead(path);
        var extension = Path.GetExtension(path).ToLowerInvariant();
        return AdvancedImageFormats.Supports(extension) ? AdvancedImageFormats.Decode(stream, extension) : Decode(stream);
    }

    internal static BitmapSource Decode(Stream stream)
    {
        var bitmap = BitmapFrame.Create(stream, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad);
        bitmap.Freeze();
        return bitmap;
    }

    internal static BitmapSource CropDesktop(DrawingRect region, IEnumerable<(DrawingRect Bounds, BitmapSource Image)> screens)
    {
        // Desktop.Capture supplies Bgr32 frames in physical pixels. Zeroes are opaque black
        // for the uncovered gaps between staggered displays.
        int stride = checked(region.Width * 4);
        var pixels = new byte[checked(stride * region.Height)];
        foreach (var (bounds, image) in screens)
        {
            if (!bounds.IntersectsWith(region)) continue;
            var part = DrawingRect.Intersect(bounds, region);
            var source = new Int32Rect(part.X - bounds.X, part.Y - bounds.Y, part.Width, part.Height);
            int offset = (part.Y - region.Y) * stride + (part.X - region.X) * 4;
            image.CopyPixels(source, pixels, stride, offset);
        }
        var result = BitmapSource.Create(region.Width, region.Height, 96, 96, PixelFormats.Bgr32, null, pixels, stride);
        result.Freeze();
        return result;
    }

    /// 将子区域像素独立拷贝为新的冻结 BitmapSource，彻底断开对原整屏/大图（CroppedBitmap.Source）的强引用。
    public static BitmapSource CropDetached(BitmapSource source, Int32Rect rect)
    {
        if (source.PixelWidth <= 0 || source.PixelHeight <= 0) return source;
        int x = Math.Clamp(rect.X, 0, source.PixelWidth - 1);
        int y = Math.Clamp(rect.Y, 0, source.PixelHeight - 1);
        int width = Math.Clamp(rect.Width, 1, source.PixelWidth - x);
        int height = Math.Clamp(rect.Height, 1, source.PixelHeight - y);
        var format = source.Format;
        int stride = (width * format.BitsPerPixel + 7) / 8;
        var pixels = new byte[stride * height];
        source.CopyPixels(new Int32Rect(x, y, width, height), pixels, stride, 0);
        var detached = BitmapSource.Create(
            width, height,
            source.DpiX > 0 ? source.DpiX : 96,
            source.DpiY > 0 ? source.DpiY : 96,
            format, source.Palette, pixels, stride);
        detached.Freeze();
        return detached;
    }
}
