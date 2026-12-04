using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using TapSnap.Windows;
using DrawingRect = System.Drawing.Rectangle;

internal static partial class Program
{
    private static int RunCaptureFeatureChecks()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        app.Startup += async (_, _) =>
        {
            try
            {
                SnapTheme.Initialize(app, false);
                CheckLongShotTiles();
                await CheckHorizontalLongShotImmediateFinish();
                CheckScrollStitcherDisambiguation();
                CheckBottomMarginCrop();
                CheckDetachedCropReleasesSource();
                await CheckPinActions();
                app.Shutdown(0);
            }
            catch (Exception error)
            {
                Console.Error.WriteLine(error);
                app.Shutdown(1);
            }
        };
        return app.Run();
    }

    private static void CheckDetachedCropReleasesSource()
    {
        var (crop, parentRef) = CreateDetachedCropWithWeakParent();
        for (int i = 0; i < 4 && parentRef.IsAlive; i++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
        }
        Require(crop is not CroppedBitmap && crop.PixelWidth == 64 && crop.PixelHeight == 64,
            "Detached crop must return a standalone BitmapSource of exact cropped dimensions.");
        var sample = new byte[4];
        crop.CopyPixels(new Int32Rect(10, 10, 1, 1), sample, 4, 0);
        Require(sample[0] == 0x22 && sample[1] == 0x88 && sample[2] == 0xEE,
            "Detached crop must preserve exact source pixels.");
        Require(!parentRef.IsAlive,
            "Detached crop must not retain the full-screen source BitmapSource.");
        Console.WriteLine("PASS detached crop preserves pixels and releases full-screen source.");
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static (BitmapSource Crop, WeakReference ParentRef) CreateDetachedCropWithWeakParent()
    {
        const int width = 2048, height = 1024;
        var pixels = new byte[width * height * 4];
        for (int y = 100; y < 164; y++)
            for (int x = 200; x < 264; x++)
            {
                int i = (y * width + x) * 4;
                pixels[i] = 0x22;
                pixels[i + 1] = 0x88;
                pixels[i + 2] = 0xEE;
                pixels[i + 3] = 0xFF;
            }
        var fullScreen = BitmapSource.Create(width, height, 192, 192, PixelFormats.Bgr32, null, pixels, width * 4);
        fullScreen.Freeze();
        var crop = Images.CropDetached(fullScreen, new Int32Rect(200, 100, 64, 64));
        return (crop, new WeakReference(fullScreen));
    }

    private static async Task CheckPinActions()
    {
        Require(!JsonSerializer.Deserialize<Settings>("{}")!.IncludePinsInScreenshots,
            "Existing installations must keep pins excluded by default.");
        var settings = new Settings { IncludePinsInScreenshots = true };
        Require(JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(settings))!.IncludePinsInScreenshots,
            "The pin capture preference must survive settings serialization.");

        // Verify smooth proportional zoom math & cursor-anchored atomic bounds, plus editor double-click copy rules.
        double smallStep = PinWindow.ZoomScaleFactor(30, 400, 300, 32, 32, 2800, 1800);
        double fullStep = PinWindow.ZoomScaleFactor(120, 400, 300, 32, 32, 2800, 1800);
        Require(smallStep > 1.0 && smallStep < fullStep && Math.Abs(fullStep - 1.12) < 0.001,
            "Wheel zoom should scale proportionally for precision touchpads and smooth-scroll mice.");
        var anchored = PinWindow.ComputeAnchoredBounds(448, 336, anchorScreenX: 200, anchorScreenY: 175, ratioX: 0.25, ratioY: 0.5);
        Require(anchored == (88, 7, 448, 336), $"Anchored zoom bounds mismatch: {anchored}");
        Require(EditorWindow.AllowsDoubleClickCopy(null) && EditorWindow.AllowsDoubleClickCopy(AnnotationTool.Arrow) &&
                EditorWindow.AllowsDoubleClickCopy(AnnotationTool.Rectangle) && !EditorWindow.AllowsDoubleClickCopy(AnnotationTool.Number) &&
                !EditorWindow.AllowsDoubleClickCopy(AnnotationTool.Polygon) && !EditorWindow.AllowsDoubleClickCopy(AnnotationTool.Text),
            "Editor double-click copy should allow drag/idle tools and stay out of single-click or polygon tools.");

        var screen = Desktop.CursorMonitor;
        var info = new PinInfo(Guid.NewGuid(), "test", screen.Left + 40, screen.Top + 40, 200, 100, 1, true, false);
        var preferences = new PinPreferences(Shadow: false);
        var toast = new StatusToast();
        var original = PinTextRenderer.Render("SAMPLE TEXT", false, 3)!;
        var textPin = new PinWindow(info with { SourceText = "original text" }, original, preferences, toast);
        var imagePin = new PinWindow(info, original, preferences, toast);
        var blank = BitmapSource.Create(1, 1, 96, 96, PixelFormats.Bgr32, null, new byte[] { 83, 43, 213, 255 }, 4);
        var blankPin = new PinWindow(info, blank, preferences, toast);
        var language = RecognitionService.Settings.OcrLanguages;
        try
        {
            MenuItem Menu(PinWindow pin, string label) =>
                pin.ContextMenu.Items.OfType<MenuItem>().Single(item => Equals(item.Header, label));
            void Click(MenuItem item) => item.RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));

            Click(Menu(textPin, "复制文字"));
            Require(Clipboard.GetText() == "original text", "Text pins should copy the exact source.");
            Click(Menu(imagePin, "复制"));
            Require(Clipboard.ContainsImage(), "The original image-copy action must still copy an image.");

            RecognitionService.Settings.OcrLanguages = "eng";
            var recognize = Menu(imagePin, "识别并复制文字");
            Click(recognize);
            await Until(() => recognize.IsEnabled, "pin OCR", 30);
            Require(Clipboard.GetText().Contains("SAMPLE", StringComparison.OrdinalIgnoreCase),
                "The image-pin action must copy text recognized from the pixels.");
            Clipboard.SetText("keep this value");
            recognize = Menu(blankPin, "识别并复制文字");
            Click(recognize);
            await Until(() => recognize.IsEnabled, "empty pin OCR");
            Require(Clipboard.GetText() == "keep this value", "Empty OCR must preserve the clipboard.");
            toast.Dismiss();
            Console.WriteLine("PASS pin text source, image copy, local OCR and empty-result clipboard preservation.");

            blankPin.Show();
            await blankPin.Dispatcher.InvokeAsync(() => { }, DispatcherPriority.ApplicationIdle);
            var center = blankPin.PointToScreen(new Point(blankPin.ActualWidth / 2, blankPin.ActualHeight / 2));
            var pixel = new DrawingRect((int)center.X, (int)center.Y, 1, 1);
            bool ShowsPin(bool includePins)
            {
                var bytes = new byte[4];
                Desktop.CaptureDesktop(pixel, false, includePins).CopyPixels(bytes, 4, 0);
                return Math.Abs(bytes[0] - 83) < 6 && Math.Abs(bytes[1] - 43) < 6 && Math.Abs(bytes[2] - 213) < 6;
            }

            Desktop.AllowSelfCapture = true;
            Desktop.RefreshCaptureVisibility(Application.Current);
            Desktop.Flush();
            if (!ShowsPin(false))
            {
                Console.WriteLine("SKIP pin screen pixels: this session cannot capture the visible marker in demo mode.");
                return;
            }
            Desktop.AllowSelfCapture = false;
            Desktop.RefreshCaptureVisibility(Application.Current);
            Desktop.Flush();
            Require(!ShowsPin(false), "Excluded pins must not appear in ordinary screenshots.");
            Require(ShowsPin(true), "Enabling the pin option must include an existing visible pin.");
            Require(!ShowsPin(false), "Including a pin once must restore normal capture protection.");
            blankPin.Hide();
            Require(!ShowsPin(true), "An explicitly hidden pin must stay hidden.");
            Console.WriteLine("PASS pin screenshot inclusion, exclusion, hidden pins and demo mode.");
        }
        finally
        {
            RecognitionService.Settings.OcrLanguages = language;
            Desktop.AllowSelfCapture = false;
            textPin.Close();
            imagePin.Close();
            blankPin.Close();
            toast.Dismiss();
        }
    }
}
