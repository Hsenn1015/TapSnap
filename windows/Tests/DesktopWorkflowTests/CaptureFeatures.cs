using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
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
                await CheckLongShotAcrossMonitorSeam();
                CheckFrozenDesktopCrop();
                CheckScrollStitcherDisambiguation();
                CheckBottomMarginCrop();
                CheckDetachedCropReleasesSource();
                CheckGalleryDrop();
                await CheckInPlacePixels();
                await CheckInPlaceEditor();
                await CheckPinActions();
                if (!FindMonitorSeam(640, 320).IsEmpty)
                {
                    using var host = new TapSnapHost(app);
                    await CheckSelection(host);
                }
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

    private static void CheckGalleryDrop()
    {
        Require(DropGalleryCanvas.IsDesktopRoot("Progman") && DropGalleryCanvas.IsDesktopRoot("WorkerW") &&
                !DropGalleryCanvas.IsDesktopRoot("CabinetWClass") && !DropGalleryCanvas.IsDesktopRoot("SHELLDLL_DefView"),
                "Explorer folders must not be treated as the desktop.");
        var pin = (DragAction.Cancel, true);
        Require(DropGalleryCanvas.DropDecision(false, false, false, true) == pin &&
                DropGalleryCanvas.DropDecision(false, false, true, false) == pin,
                "Desktop and Alt must cancel the OLE file drop before pinning.");
        Require(DropGalleryCanvas.DropDecision(false, false, false, false) == (DragAction.Drop, true),
                "Applications must get the first chance to receive the drag before pin fallback.");
        Require(DropGalleryCanvas.DropDecision(true, false, false, true) == (DragAction.Cancel, false) &&
                DropGalleryCanvas.DropDecision(false, true, true, false) == (DragAction.Cancel, false),
                "Escape and returning to the gallery must not create a file or pin.");
        using var history = new ClipboardHistory();
        var pins = new List<DrawingRect?>();
        var gallery = new DropGalleryWindow(history, new Settings(), _ => { }, (_, region) => pins.Add(region),
            _ => { }, () => { }, () => { }, _ => { });
        try
        {
            var canvas = (DropGalleryCanvas)gallery.Content;
            var image = BitmapSource.Create(80, 80, 96, 96, PixelFormats.Bgra32, null, new byte[80 * 80 * 4], 320);
            canvas.OnDraggedCopy!();
            Require(!gallery.IsRetracting && pins.Count == 0, "An accepted transfer must keep the gallery open without pinning.");
            var point = Desktop.Cursor;
            canvas.OnPin!(image, point);
            canvas.OnPin!(image, point);
            Require(!gallery.IsRetracting && pins.Count == 2 && pins.All(frame => frame?.Contains(point) == true),
                "Consecutive drag pins should stay near the drop point and leave the gallery open.");
        }
        finally { gallery.Close(); }
        Console.WriteLine("PASS gallery desktop, application, Alt and cancelled drops.");
    }

    private static async Task CheckInPlacePixels()
    {
        foreach (var (_, screen) in Desktop.Monitors())
        {
            const int width = 413, height = 97;
            var capture = new DrawingRect(screen.Left + (screen.Width - width) / 2,
                screen.Top + (screen.Height - height) / 2, width, height);
            double dpi = 96 * Desktop.ScaleForMonitor(screen);
            var pixels = new byte[width * height * 4];
            pixels[^4] = 255;
            var bitmap = BitmapSource.Create(width, height, dpi, dpi, PixelFormats.Bgr32, null, pixels, width * 4);
            var editor = new EditorWindow(bitmap, _ => { }, _ => { }, _ => { }, () => { }, () => { }, _ => { });
            editor.AnchorInPlace(capture, false);
            editor.Show();
            try
            {
                await editor.Dispatcher.InvokeAsync(editor.UpdateLayout, DispatcherPriority.ApplicationIdle);
                var canvas = Descendants<AnnotationSurface>(editor).Single();
                var start = canvas.PointToScreen(canvas.ToWindow(new Point()));
                var end = canvas.PointToScreen(canvas.ToWindow(new Point(width, height)));
                Require(Desktop.TryWindowBounds(editor, out var actual) && actual == capture &&
                    (start - new Point(capture.Left, capture.Top)).Length < 1 &&
                    (end - new Point(capture.Right, capture.Bottom)).Length < 1,
                    $"Editor at {dpi} DPI must cover {capture} pixel for pixel, got {actual}, image {start} to {end}.");
                var rendered = canvas.Render(crop: true);
                var corner = new byte[4];
                rendered.CopyPixels(new Int32Rect(width - 1, height - 1, 1, 1), corner, 4, 0);
                Require(rendered.PixelWidth == width && rendered.PixelHeight == height && corner[0] == 255 &&
                    rendered.DpiX == dpi && rendered.DpiY == dpi, "Editor changed export pixels or display density.");
            }
            finally { editor.Close(); }
        }
    }

    private static async Task CheckInPlaceEditor()
    {
        static DrawingRect Frame(Window window) => Desktop.TryWindowBounds(window, out var frame)
            ? frame : throw new InvalidOperationException("Cannot read editor window bounds.");

        const int width = 360, height = 200;
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, new byte[width * height * 4], width * 4);
        bitmap.Freeze();
        var cursor = Desktop.Cursor;
        var screen = Desktop.CursorMonitor;
        var capture = new DrawingRect(screen.Left + (screen.Width - width) / 2, screen.Top + (screen.Height - height) / 3, width, height);
        var editor = new EditorWindow(bitmap, _ => { }, _ => { }, _ => { }, () => { }, () => { }, _ => { });
        editor.AnchorInPlace(capture, false);
        editor.Show();
        try
        {
            await editor.Dispatcher.InvokeAsync(editor.UpdateLayout, DispatcherPriority.ApplicationIdle);
            var canvas = Descendants<AnnotationSurface>(editor).Single();
            var toolbar = editor.OwnedWindows.OfType<Window>().Single(w => w.IsVisible);
            var initial = Frame(editor);
            var bar = Frame(toolbar);
            var crop = new Rect(10, 15, 320, 165);
            editor.RestoreDraft(new EditorWindow.Draft(bitmap, DateTime.Now, [], crop));
            var start = new Point(70, 65);
            var end = new Point(120, 95);
            var from = canvas.ToWindow(start);
            var to = canvas.ToWindow(end);
            var delta = canvas.PointToScreen(to) - canvas.PointToScreen(from);
            await Drag(canvas, from, to);
            await Until(() => Math.Abs(Frame(editor).Left - initial.Left - delta.X) <= 2 &&
                Math.Abs(Frame(editor).Top - initial.Top - delta.Y) <= 2 &&
                Math.Abs(Frame(toolbar).Top - bar.Top - delta.Y) <= 2, "editor and floating toolbar follow the pointer");
            var moved = Frame(editor);
            Require(moved.Size == initial.Size && editor.PixelCrop == new Int32Rect(10, 15, 320, 165) &&
                    canvas.Items.Count == 0 && !canvas.IsMouseCaptured, "Moving the screenshot changed its document or kept the mouse captured.");

            editor.PickTool(AnnotationTool.Arrow);
            await Drag(canvas, from, to);
            Require(Frame(editor) == moved && canvas.Items is [{ Tool: AnnotationTool.Arrow } arrow] &&
                    (arrow.Points[0] - start).Length < 2 && (arrow.Points[^1] - end).Length < 2,
                    "The arrow tool must draw in image coordinates after moving the editor.");
            editor.PickTool(AnnotationTool.Arrow);
            await Drag(canvas, canvas.ToWindow(new Point(95, 80)), canvas.ToWindow(new Point(115, 90)));
            Require(Frame(editor) == moved && canvas.Items.Count == 1 &&
                    (canvas.Items[0].Points[0] - new Point(90, 75)).Length < 3,
                    "Dragging an existing arrow should move the annotation alone.");

            var grip = Descendants<Border>(toolbar).Single(b => AutomationProperties.GetName(b) == "移动标注工具栏");
            var before = Frame(toolbar);
            var arrowBefore = canvas.Items.Single();
            await Drag(grip, new Point(10, 12), new Point(10, -48));
            var after = Frame(toolbar);
            Require(after.Top < before.Top - 40 && Frame(editor) == moved && !grip.IsMouseCaptured &&
                    canvas.Items.Single() == arrowBefore && editor.PixelCrop == new Int32Rect(10, 15, 320, 165),
                    "Moving the toolbar must leave the screenshot, crop and annotation alone.");
            editor.PickTool(AnnotationTool.Rectangle);
            await editor.Dispatcher.InvokeAsync(editor.UpdateLayout, DispatcherPriority.ApplicationIdle);
            Require(Frame(toolbar) == after, "Changing tools must not reset a dragged toolbar.");
        }
        finally
        {
            editor.Close();
            SetCursorPos(cursor.X, cursor.Y);
        }

        Clipboard.SetText("before automatic copy");
        await Images.CopyOriginalAsync(bitmap, () => true);
        Require(Clipboard.ContainsData("PNG") && Images.ClipboardImage() is { PixelWidth: width, PixelHeight: height },
                "Automatic copy must preserve the original screenshot dimensions and PNG format.");
        var pending = Images.CopyOriginalAsync(bitmap, () => true);
        Require(!pending.IsCompleted, "Automatic copy must yield to the editor before committing the clipboard.");
        Clipboard.SetText("newer clipboard content");
        await pending;
        Require(Clipboard.GetText() == "newer clipboard content", "Delayed screenshot encoding overwrote a newer clipboard write.");
        await Images.CopyOriginalAsync(bitmap, () => false);
        Require(Clipboard.GetText() == "newer clipboard content", "A superseded capture should not update the clipboard.");
        Console.WriteLine("PASS in-place editor drag, drawing coordinates and clipboard ordering.");
    }

    private static void CheckFrozenDesktopCrop()
    {
        BitmapSource Tile(int dpi, byte red)
        {
            var pixels = new byte[4 * 4 * 4];
            for (int i = 0; i < 16; i++)
            {
                pixels[i * 4 + 1] = (byte)i;
                pixels[i * 4 + 2] = red;
                pixels[i * 4 + 3] = 255;
            }
            return BitmapSource.Create(4, 4, dpi, dpi, PixelFormats.Bgr32, null, pixels, 16);
        }
        var shot = Images.CropDesktop(new DrawingRect(-2, -1, 5, 3),
            [(new DrawingRect(-4, -2, 4, 4), Tile(144, 120)), (new DrawingRect(0, 0, 4, 4), Tile(96, 200))]);
        var bytes = new byte[5 * 3 * 4];
        new FormatConvertedBitmap(shot, PixelFormats.Bgra32, null, 0).CopyPixels(bytes, 5 * 4, 0);
        for (int y = 0; y < 3; y++)
            for (int x = 0; x < 5; x++)
            {
                int i = (y * 5 + x) * 4;
                int green = x < 2 ? (y + 1) * 4 + x + 2 : y == 0 ? 0 : (y - 1) * 4 + x - 2;
                int red = x < 2 ? 120 : y == 0 ? 0 : 200;
                Require(bytes[i] == 0 && bytes[i + 1] == green && bytes[i + 2] == red && bytes[i + 3] == 255,
                    $"Unexpected desktop pixel at {x},{y} across the staggered, mixed-DPI seam.");
            }
        Console.WriteLine("PASS frozen screenshot preserves both monitors' physical pixels and fills desktop gaps.");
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

        var acrossGap = new DrawingRect(-8, -20, 200, 80);
        Require(PinWindow.FrameInset(new PinPreferences(ShadowStyle: "电光聚焦微晕")) == 13,
            "The focus-glow border occupies a DIP in addition to its shadow margin.");
        foreach (var dpi in new[] { 1d, 1.25, 1.5, 2 })
        {
            int pad = (int)Math.Round(12 * dpi);
            var outer = PinWindow.CaptureBounds(acrossGap, 12, dpi, singleMonitor: false);
            Require(DrawingRect.Inflate(outer, -pad, -pad) == acrossGap,
                "The capture stays in its physical coordinates even when its shadow starts in a monitor gap.");
        }
        var thin = new DrawingRect(-3, -10, 6, 40);
        Require(PinWindow.CaptureBounds(thin, 0, 2, singleMonitor: false) == thin &&
                PinWindow.CaptureBounds(thin, 0, 2, singleMonitor: true).Width == 64,
            "A thin cross-screen pin preserves its source pixels, and single-screen pins retain their minimum size.");

        var upper = Desktop.Monitors().OrderBy(m => m.Bounds.Top).First().Bounds;
        var edge = new DrawingRect(upper.Left + 1, upper.Top + 1, 200, 100);
        foreach (var capture in new[] { edge, FindMonitorSeam(200, 100) }.Where(r => !r.IsEmpty))
        {
            var bitmap = BitmapSource.Create(capture.Width, capture.Height, 96, 96, PixelFormats.Bgr32, null,
                new byte[capture.Width * capture.Height * 4], capture.Width * 4);
            var pinned = new PinWindow(new PinInfo(Guid.NewGuid(), "test", 0, 0, 200, 100, 1, false, false,
                SourceText: "placement test"), bitmap, new PinPreferences(), new StatusToast(), captured: capture);
            try
            {
                pinned.Show();
                await pinned.Dispatcher.InvokeAsync(() => pinned.UpdateLayout(), DispatcherPriority.ApplicationIdle);
                var view = Descendants<Image>(pinned).Single();
                var topLeft = view.PointToScreen(new Point(0, 0));
                var bottomRight = view.PointToScreen(new Point(view.ActualWidth, view.ActualHeight));
                Require(Math.Abs(topLeft.X - capture.Left) <= 1 && Math.Abs(topLeft.Y - capture.Top) <= 1 &&
                        Math.Abs(bottomRight.X - capture.Right) <= 1 && Math.Abs(bottomRight.Y - capture.Bottom) <= 1,
                    $"Pinned image {topLeft}..{bottomRight} departed from the source capture {capture}.");
            }
            finally { pinned.Close(); }
        }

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
