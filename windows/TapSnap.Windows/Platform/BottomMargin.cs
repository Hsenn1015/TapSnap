using System;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace TapSnap.Windows;

internal static class BottomMargin
{
    // Only trim fully white or transparent rows. A single mark at either edge
    // protects the entire row, including very faint text and narrow table rules.
    internal static int BlankRows(BitmapSource source)
    {
        BitmapSource image = source.Format == PixelFormats.Bgra32 || source.Format == PixelFormats.Pbgra32
            ? source : new FormatConvertedBitmap(source, PixelFormats.Bgra32, null, 0);
        int stride = checked(image.PixelWidth * 4);
        int chunk = Math.Min(image.PixelHeight, Math.Max(1, 262144 / stride));
        var pixels = new byte[checked(chunk * stride)];
        for (int end = image.PixelHeight; end > 0;)
        {
            int rows = Math.Min(chunk, end);
            image.CopyPixels(new Int32Rect(0, end - rows, image.PixelWidth, rows), pixels, stride, 0);
            for (int row = rows - 1; row >= 0; row--)
            {
                int limit = (row + 1) * stride;
                for (int i = row * stride; i < limit; i += 4)
                    if (pixels[i + 3] != 0 && (pixels[i + 3] != 255 || pixels[i] != 255 || pixels[i + 1] != 255 || pixels[i + 2] != 255))
                        return image.PixelHeight - (end - rows + row + 1);
            }
            end -= rows;
        }
        return 0; // A completely blank capture has no content boundary.
    }
}
