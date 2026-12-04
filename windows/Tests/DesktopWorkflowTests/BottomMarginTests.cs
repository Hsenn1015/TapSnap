using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using TapSnap.Windows;

internal static partial class Program
{
    private static void CheckBottomMarginCrop()
    {
        const int w = 64, h = 48;
        ushort[] samples = Enumerable.Repeat(ushort.MaxValue, w * h * 4).ToArray();
        samples[0] = 0;
        samples[(40 * w + 20) * 4]--;
        var deep = BitmapSource.Create(w, h, 96, 96, PixelFormats.Rgba64, null, samples, w * 8);
        Require(BottomMargin.BlankRows(deep) == 7, "Preserve a 65534/65535 edge in a 16-bit image.");
        var deepEditor = new EditorWindow(deep, _ => { }, _ => { }, _ => { }, () => { }, () => { }, _ => { });
        try
        {
            var mark = new Annotation(AnnotationTool.Arrow, [new Point(8, 8), new Point(18, 18)], new AnnotationStyle());
            deepEditor.RestoreDraft(new(deep, DateTime.Now, [mark], new Rect(4, 2, 56, 42)));
            deepEditor.TrimBottomMargin();
            Require(deepEditor.PixelCrop == new Int32Rect(4, 2, 56, 39), "Keep deep-color detail when annotations render at 8 bits.");
        }
        finally { deepEditor.Close(); }

        const int width = 19, height = 1501;
        byte[] pixels = Enumerable.Repeat((byte)255, width * height * 4).ToArray();
        BitmapSource Image() => BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, pixels, width * 4);
        Require(BottomMargin.BlankRows(Image()) == 0, "Keep a completely white image.");
        Array.Clear(pixels, width * (height - 1) * 4, width * 4);
        Require(BottomMargin.BlankRows(Image()) == 0, "An entirely empty image with transparent rows must stay intact.");
        pixels[(width * 3 - 1) * 4] = 254;
        var source = Image();
        Require(BottomMargin.BlankRows(source) == height - 3, "Preserve a faint rightmost pixel.");
        var editor = new EditorWindow(source, _ => { }, _ => { }, _ => { }, () => { }, () => { }, _ => { });
        try
        {
            editor.TrimBottomMargin();
            Require(editor.PixelCrop == new Int32Rect(0, 0, width, 3), "Screenshot trim must keep the last mark.");
        }
        finally { editor.Close(); }
        BitmapSource? result = null;
        var preview = new LongShotResultWindow(source, image => result = image, _ => false, image => result = image, _ => { });
        try
        {
            preview.Show();
            void Click(string name) => ButtonNamed(preview, name).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Click("首尾裁切");
            Click("去除底部留白");
            Click("复制");
            Require(result?.PixelHeight == 3, "Long-shot output should use the exact pixel boundary even beyond 95%.");
            Click("还原底部留白");
            Click("贴图");
            Require(ReferenceEquals(result, source), "Restoring bottom margin should return the prior crop.");
            Click("去除底部留白");
            Click("重置裁切");
            Click("贴图");
            Require(ReferenceEquals(result, source), "Reset must restore the complete original on output.");
        }
        finally { if (preview.IsVisible) preview.Close(); }
        var wide = new TransformedBitmap(source, new RotateTransform(-90));
        var horizontal = new LongShotResultWindow(wide, image => result = image, _ => false, _ => { }, _ => { }, horizontal: true);
        try
        {
            horizontal.Show();
            ButtonNamed(horizontal, "首尾裁切").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            ButtonNamed(horizontal, "去除右侧留白").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            ButtonNamed(horizontal, "复制").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Require(result?.PixelWidth == 3 && result.PixelHeight == width, "Horizontal trim must keep the last marked column.");
        }
        finally { horizontal.Close(); }
        pixels[(height - 1) * width * 4 + 3] = 1;
        var noBlank = Image();
        Require(BottomMargin.BlankRows(noBlank) == 0, "A partially transparent mark on the last row must survive.");
        var noBlankPreview = new LongShotResultWindow(noBlank, _ => { }, _ => false, _ => { }, _ => { });
        try
        {
            noBlankPreview.Show();
            ButtonNamed(noBlankPreview, "首尾裁切").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            ButtonNamed(noBlankPreview, "去除底部留白").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Require(Descendants<TextBlock>(noBlankPreview).Any(tb => tb.Visibility == Visibility.Visible && tb.Text.Contains("未检测到")),
                "Clicking trim on an image with no blank margin should display inline feedback.");
        }
        finally { if (noBlankPreview.IsVisible) noBlankPreview.Close(); }
        Console.WriteLine("PASS bottom margin crop in editor and long-shot output, blank image and edge marks.");
    }
}
