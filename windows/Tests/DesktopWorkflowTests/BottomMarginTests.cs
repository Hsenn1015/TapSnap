using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using TapSnap.Windows;

internal static partial class Program
{
    private static void CheckBottomMarginCrop()
    {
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
            Click("重置裁切");
            Click("贴图");
            Require(ReferenceEquals(result, source), "Reset must restore the complete original on output.");
        }
        finally { if (preview.IsVisible) preview.Close(); }
        pixels[(height - 1) * width * 4 + 3] = 1;
        Require(BottomMargin.BlankRows(Image()) == 0, "A partially transparent mark on the last row must survive.");
        Console.WriteLine("PASS bottom margin crop in editor and long-shot output, blank image and edge marks.");
    }
}
