using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using TapSnap.Windows;

internal static partial class Program
{
    internal static void CheckLongShotTiles()
    {
        const int edge = 2048;
        foreach (var (width, height) in new[] { (8193, 73), (71, 8201), (2139, 2213), (190, 100) })
        {
            var original = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null,
                new byte[width * height * 4], width * 4);
            original.Freeze();
            var window = new LongShotResultWindow(original, _ => { }, _ => false, _ => { }, _ => { });
            try
            {
                window.Show();
                window.UpdateLayout();
                var tiles = Descendants<Image>(window).Where(image => ReferenceEquals(image.Source, original) ||
                    image.Source is CroppedBitmap cropped && ReferenceEquals(cropped.Source, original)).ToList();
                int cols = (width + edge - 1) / edge, rows = (height + edge - 1) / edge;
                var occupied = new HashSet<(int X, int Y)>();
                Require(tiles.Count == cols * rows, "Wide and tall long-shot previews must tile both axes.");
                foreach (var tile in tiles)
                {
                    int x = Grid.GetColumn(tile), y = Grid.GetRow(tile);
                    Require(x < cols && y < rows && occupied.Add((x, y)), "Missing or overlapping tile.");
                    var expected = new Int32Rect(x * edge, y * edge, Math.Min(edge, width - x * edge),
                        Math.Min(edge, height - y * edge));
                    var grid = (Grid)tile.Parent;
                    Require(grid.ActualWidth > 0 && grid.ActualHeight > 0 &&
                        Math.Abs(tile.ActualWidth - grid.ActualWidth * expected.Width / width) <= 1.5 &&
                        Math.Abs(tile.ActualHeight - grid.ActualHeight * expected.Height / height) <= 1.5,
                        "Partial tiles must keep their original proportions when the preview fits to width.");
                    if (tiles.Count == 1)
                        Require(ReferenceEquals(tile.Source, original), "A small preview must use its original bitmap.");
                    else
                        Require(tile.Source is CroppedBitmap crop && ReferenceEquals(crop.Source, original) && crop.SourceRect == expected,
                            "Preview tile does not cover the corresponding original pixels.");
                }
            }
            finally { window.Close(); }
        }
        Console.WriteLine("PASS wide, tall and two-dimensional long-shot preview tile coverage.");
    }

    internal static async Task CheckHorizontalLongShotImmediateFinish()
    {
        const int width = 240, height = 96, shift = 57;
        var sheet = new byte[(width + shift) * height * 4];
        new Random(991).NextBytes(sheet);
        for (int i = 3; i < sheet.Length; i += 4) sheet[i] = 255;
        var full = BitmapSource.Create(width + shift, height, 96, 96, PixelFormats.Bgra32, null, sheet, (width + shift) * 4);
        var first = Images.CropDetached(full, new Int32Rect(0, 0, width, height));
        var latest = Images.CropDetached(full, new Int32Rect(shift, 0, width, height));
        latest.Freeze();

        foreach (bool auto in new[] { false, true })
        {
            // Off-desktop coordinates keep UIA from detecting scrollable controls on the test runner.
            var area = new System.Drawing.Rectangle(-90000, -90000, width, height);
            var result = new TaskCompletionSource<BitmapSource>();
            var window = new LongShotWindow(area, _ => latest, image => result.TrySetResult(image),
                new Settings { LongShotAutoScroll = auto }, first, horizontal: true);
            window.Loaded += (_, _) => ButtonNamed(window, "完成").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            try
            {
                window.Show();
                var output = await result.Task.WaitAsync(TimeSpan.FromSeconds(10));
                Require(output.PixelWidth == width + shift && output.PixelHeight == height,
                    "Finishing during initial viewport resolution must capture the first rightward scroll.");
                var actual = new byte[sheet.Length];
                output.CopyPixels(actual, (width + shift) * 4, 0);
                Require(actual.AsSpan().SequenceEqual(sheet), "Immediate completion dropped or duplicated the last scroll.");
            }
            finally { if (window.IsVisible) window.Close(); }
        }

        // Simulate a compositor that loses the panel's display affinity after initialization.
        var monitor = Desktop.CursorMonitor;
        var selection = new System.Drawing.Rectangle(monitor.Left + 80, monitor.Top + 100, width, height);
        var completed = new TaskCompletionSource<BitmapSource>();
        IntPtr handle = IntPtr.Zero;
        var panel = new LongShotWindow(selection, _ => IsWindowVisible(handle) ? first : latest,
            image => completed.TrySetResult(image), new Settings { LongShotAutoScroll = false }, first, horizontal: true);
        panel.SourceInitialized += (_, _) =>
        {
            handle = new System.Windows.Interop.WindowInteropHelper(panel).Handle;
            Desktop.RemoveFromCapture(panel);
        };
        panel.Loaded += (_, _) =>
        {
            Desktop.Place(panel, selection, keepSize: true);
            Desktop.Flush();
            ButtonNamed(panel, "完成").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        };
        try
        {
            panel.Show();
            var output = await completed.Task.WaitAsync(TimeSpan.FromSeconds(10));
            Require(output.PixelWidth == width + shift, "An overlapping preview must be hidden before the final capture.");
        }
        finally { if (panel.IsVisible) panel.Close(); }
    }

    internal static async Task CheckLongShotAcrossMonitorSeam()
    {
        var region = FindMonitorSeam(320, 180);
        if (region.IsEmpty)
        {
            Console.WriteLine("SKIP cross-monitor long-shot pixels: two adjacent monitors are required.");
            return;
        }
        // Exclude rounded window corners and shadow from the physical source rectangle.
        var outer = System.Drawing.Rectangle.Inflate(region, 16, 16);
        const int shift = 48;
        foreach (bool horizontal in new[] { false, true })
        {
            int w = outer.Width + (horizontal ? shift : 0);
            int h = outer.Height + (horizontal ? 0 : shift);
            var pixels = new byte[w * h * 4];
            new Random(127).NextBytes(pixels);
            for (int i = 3; i < pixels.Length; i += 4) pixels[i] = 255;
            var source = BitmapSource.Create(w, h, 96, 96, PixelFormats.Bgra32, null, pixels, w * 4);
            BitmapSource At(int offset) => Images.CropDetached(source,
                new Int32Rect(horizontal ? offset : 0, horizontal ? 0 : offset, outer.Width, outer.Height));
            var image = new Image { Source = At(0), Stretch = Stretch.Fill };
            RenderOptions.SetBitmapScalingMode(image, BitmapScalingMode.NearestNeighbor);
            var sheet = new Window { Content = image, WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize,
                Topmost = true, ShowInTaskbar = false, WindowStartupLocation = WindowStartupLocation.Manual };
            LongShotWindow? panel = null;
            try
            {
                sheet.Show();
                Desktop.Place(sheet, outer);
                await sheet.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.ApplicationIdle);
                Desktop.Flush();
                var first = Desktop.Capture(region);
                // A single-monitor-sized handoff must be repaired using a full desktop acquisition.
                var partial = Images.CropDetached(first, new Int32Rect(0, 0, region.Width / 2, region.Height));
                var completed = new TaskCompletionSource<BitmapSource>();
                panel = new LongShotWindow(region, bounds =>
                {
                    Require(bounds == region, "Every frame must request the complete physical selection.");
                    return Desktop.Capture(bounds);
                }, bitmap => completed.TrySetResult(bitmap), new Settings { LongShotAutoScroll = false }, partial, horizontal);
                panel.Show();
                image.Source = At(shift);
                await sheet.Dispatcher.InvokeAsync(() => { }, System.Windows.Threading.DispatcherPriority.ApplicationIdle);
                Desktop.Flush();
                var latest = Desktop.Capture(region);
                ButtonNamed(panel, "完成").RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                var output = await completed.Task.WaitAsync(TimeSpan.FromSeconds(10));
                Require(output.PixelWidth == region.Width + (horizontal ? shift : 0) &&
                        output.PixelHeight == region.Height + (horizontal ? 0 : shift), "Cross-monitor long-shot was clipped.");
                // Compare both ends of the original view and the newly exposed strip against actual desktop pixels.
                foreach (int y in new[] { 12, output.PixelHeight - 12 })
                    foreach (int x in new[] { 12, output.PixelWidth - 12 })
                    {
                        bool fromFirst = (horizontal ? x : y) < shift;
                        int dx = !fromFirst && horizontal ? shift : 0, dy = !fromFirst && !horizontal ? shift : 0;
                        byte[] actual = new byte[4], expected = new byte[4];
                        output.CopyPixels(new Int32Rect(x, y, 1, 1), actual, 4, 0);
                        (fromFirst ? first : latest).CopyPixels(new Int32Rect(x - dx, y - dy, 1, 1), expected, 4, 0);
                        Require(actual.AsSpan(0, 3).SequenceEqual(expected.AsSpan(0, 3)),
                            "Pixels from both physical displays must survive stitching.");
                    }
            }
            finally
            {
                if (panel?.IsVisible == true) panel.Close();
                sheet.Close();
            }
        }
        Console.WriteLine("PASS real cross-monitor vertical and horizontal long-shot frames.");
    }

    internal static void CheckScrollStitcherDisambiguation()
    {
        const int width = 320, height = 240, cardHeight = 40;
        static byte[] BuildRepeatingCards(int scrollOffset, bool uniqueBadges, int scrollbarTop, int jitter)
        {
            var pixels = new byte[width * height * 4];
            for (int y = 0; y < height; y++)
            {
                int docY = y + scrollOffset;
                int card = docY / cardHeight;
                int localY = docY % cardHeight;
                byte bg = localY == 0 ? (byte)210 : (localY < 6 ? (byte)242 : (byte)255);
                for (int x = 0; x < width; x++)
                {
                    int i = (y * width + x) * 4;
                    byte b = bg, g = bg, r = bg;
                    // Shared card border & avatar block across every card so coarse grayscale ties across periods.
                    if (x is >= 16 and < 280 && localY is >= 10 and < 14) { b = g = r = 180; }
                    if (uniqueBadges && x is >= 24 and < 52 && localY is >= 20 and < 30)
                    {
                        int bit = (x - 24) / 4;
                        if (((card + 1) & (1 << bit)) != 0)
                        {
                            b = 40; g = 80; r = 200;
                        }
                    }
                    // Moving scrollbar thumb on the right edge (within right 16px).
                    if (x >= width - 14 && y >= scrollbarTop && y < scrollbarTop + 36)
                    {
                        b = g = r = 140;
                    }
                    else if (jitter != 0 && localY >= 10 && x < width - 14)
                    {
                        b = (byte)Math.Clamp(b + jitter, 0, 255);
                    }
                    pixels[i] = b; pixels[i + 1] = g; pixels[i + 2] = r; pixels[i + 3] = 255;
                }
            }
            return pixels;
        }

        // Case 1: Repeating cards with distinct interior badges + moving scrollbar + mild subpixel jitter.
        var first = new ScrollFrame(width, height, BuildRepeatingCards(0, uniqueBadges: true, scrollbarTop: 20, jitter: 0));
        var second = new ScrollFrame(width, height, BuildRepeatingCards(40, uniqueBadges: true, scrollbarTop: 48, jitter: 2));
        var stitcher = new ScrollStitcher(first);
        var status = stitcher.Append(second);
        Require(status == ScrollAppendStatus.Added && stitcher.AddedPixels == 40,
            $"Expected tolerant interior disambiguation to stitch 40 rows despite moving scrollbar (got {status}, {stitcher.AddedPixels}).");

        // Case 2: Truly identical repeating cards everywhere must still be rejected as ambiguous.
        var identicalFirst = new ScrollFrame(width, height, BuildRepeatingCards(0, uniqueBadges: false, scrollbarTop: 20, jitter: 0));
        var identicalSecond = new ScrollFrame(width, height, BuildRepeatingCards(40, uniqueBadges: false, scrollbarTop: 48, jitter: 0));
        var identicalStitcher = new ScrollStitcher(identicalFirst);
        var identicalStatus = identicalStitcher.Append(identicalSecond);
        Require(identicalStatus == ScrollAppendStatus.Mismatch,
            $"Truly identical repeating cards must stay rejected (got {identicalStatus}).");

        Console.WriteLine("PASS tolerant interior disambiguation for repeating cards with moving scrollbar.");
    }
}
