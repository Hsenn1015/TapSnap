using System;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace TapSnap.Windows;

internal static class BottomMargin
{
    internal static bool NeedsNativePrecision(PixelFormat format) => format.BitsPerPixel > 32 ||
        format == PixelFormats.Gray16 || format == PixelFormats.Gray32Float || format == PixelFormats.Bgr101010;

    // Only trim fully white or transparent rows. A single mark at either edge
    // protects the entire row, including very faint text and narrow table rules.
    internal static int BlankRows(BitmapSource source)
    {
        var format = source.Format;
        bool raw16 = format == PixelFormats.Gray16 || format == PixelFormats.Rgb48 ||
            format == PixelFormats.Rgba64 || format == PixelFormats.Prgba64;
        if (NeedsNativePrecision(format) && !raw16) return 0; // Never round HDR highlights to 8-bit white.
        BitmapSource image = raw16 || format == PixelFormats.Bgra32 || format == PixelFormats.Pbgra32
            ? source : new FormatConvertedBitmap(source, PixelFormats.Bgra32, null, 0);
        int pixelSize = image.Format.BitsPerPixel / 8;
        int stride = checked(image.PixelWidth * pixelSize);
        int chunk = Math.Min(image.PixelHeight, Math.Max(1, 262144 / stride));
        var pixels = new byte[checked(chunk * stride)];
        for (int end = image.PixelHeight; end > 0;)
        {
            int rows = Math.Min(chunk, end);
            image.CopyPixels(new Int32Rect(0, end - rows, image.PixelWidth, rows), pixels, stride, 0);
            for (int row = rows - 1; row >= 0; row--)
            {
                int limit = (row + 1) * stride;
                for (int i = row * stride; i < limit; i += pixelSize)
                {
                    bool transparent = raw16 ? pixelSize == 8 && pixels[i + 6] == 0 && pixels[i + 7] == 0 : pixels[i + 3] == 0;
                    if (!transparent && pixels.AsSpan(i, pixelSize).IndexOfAnyExcept(byte.MaxValue) >= 0)
                        return image.PixelHeight - (end - rows + row + 1);
                }
            }
            end -= rows;
        }
        return 0; // A completely blank capture has no content boundary.
    }
}
