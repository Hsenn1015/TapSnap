using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using ImageMagick;
using TapSnap.Windows;

internal static partial class Program
{
    private const BindingFlags Private = BindingFlags.Instance | BindingFlags.NonPublic;

    [STAThread]
    private static int Main(string[] args)
    {
        if (args is ["--capture-features"]) return RunCaptureFeatureChecks();
        bool recordingOnly = args is ["--recording-orientation"];
        if (!recordingOnly && args.Length != 3) throw new ArgumentException("Expected v0.2.3 TapSnap.dll, fixture artwork and output folder.");
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        app.Startup += async (_, _) =>
        {
            try
            {
                if (recordingOnly)
                {
                    await CheckRecordingOrientation();
                    app.Shutdown(0);
                    return;
                }
                args[2] = Path.GetFullPath(args[2]);
                Directory.CreateDirectory(args[2]);
                // Initialize the production WPF resources before loading the old
                // encoder, whose assembly has the same name and pack URI.
                using var host = new TapSnapHost(app);
                var legacy = new AssemblyLoadContext("v0.2.3").LoadFromAssemblyPath(Path.GetFullPath(args[0]));
                var before = Export(legacy, args[1], Path.Combine(args[2], "v0.2.3.gif"));
                var after = Export(typeof(RecordingPreview).Assembly, args[1], Path.Combine(args[2], "current.gif"));
                var json = JsonSerializer.Serialize(new { before.Report, Current = after.Report }, new JsonSerializerOptions { WriteIndented = true });
                File.WriteAllText(Path.Combine(args[2], "gif-comparison.json"), json);
                Console.WriteLine(json);
                Require(after.Report.Bytes < before.Report.Bytes * .60, "Expected at least 40% savings on this desktop recording.");
                Require(after.Report.MeanRgbError <= before.Report.MeanRgbError + 2, "GIF color error regressed.");
                using var preview = (RecordingPreview)after.Preview;
                await CheckStaticFrameEdits(args[2]);
                CheckAnnotationHits();
                CheckPinTextCopy();
                await CheckRecognitionImagePreview();
                await CheckTextRecognitionWindow();
                await CheckEditorZoom();
                await CheckSelection(host, args[2]);
                await CheckHistoryFilters(host, args[2]);
                await CheckClipboard(preview, Path.Combine(args[2], "current.gif"));
                Console.WriteLine("PASS selection dock, one-click editor handoff and recording clipboard.");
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

    private sealed record Measurement(long Bytes, long EncodingMs, int Width, int Height, int Frames, int Centiseconds, double MeanRgbError);

    // Run each version's own JPEG spool, sampler and GIF writer. Only the timed
    // SaveGif call is measured. Waiting for the spool keeps all 75 input samples.
    private static (object Preview, Measurement Report) Export(Assembly assembly, string artwork, string target)
    {
        var type = assembly.GetType("TapSnap.Windows.RecordingFrames", true)!;
        var frames = Activator.CreateInstance(type, GifFixture.Width, GifFixture.Height)!;
        var add = type.GetMethod("Add")!;
        var count = type.GetProperty("Count")!;
        int i = 0;
        foreach (var pixels in GifFixture.Frames(artwork))
        {
            var shot = BitmapSource.Create(GifFixture.Width, GifFixture.Height, 96, 96, PixelFormats.Bgra32, null, pixels, GifFixture.Width * 4);
            shot.Freeze();
            add.Invoke(frames, [TimeSpan.FromTicks(TimeSpan.TicksPerSecond * i / GifFixture.Fps), shot]);
            i++;
            Require(SpinWait.SpinUntil(() => (int)count.GetValue(frames)! == i, 10000), "Recording spool dropped a fixture frame.");
        }
        type.GetMethod("Stop")!.Invoke(frames, null);
        ((Task)type.GetProperty("Completion")!.GetValue(frames)!).GetAwaiter().GetResult();
        var previewType = assembly.GetType("TapSnap.Windows.RecordingPreview", true)!;
        var preview = Activator.CreateInstance(previewType, frames, TimeSpan.FromSeconds(5), GifFixture.Fps, null)!;
        var write = previewType.GetMethod("SaveGif", Private)!;
        var timer = Stopwatch.StartNew();
        object[] arguments = [target, 0d, 5d, GifFixture.Fps, 1280, CancellationToken.None];
        write.Invoke(preview, assembly == typeof(RecordingPreview).Assembly ? [.. arguments, Array.Empty<RecordingOverlay>()] : arguments);
        timer.Stop();
        if (assembly != typeof(RecordingPreview).Assembly) type.GetMethod("Clean")!.Invoke(frames, null);
        using var gif = new MagickImageCollection(target);
        Require(gif[0].AnimationIterations == 0, "GIF must loop.");
        int duration = gif.Sum(f => (int)f.AnimationDelay);
        Require(duration == 500, "GIF did not preserve the 5-second duration.");
        gif.Coalesce();
        Require(gif[0].Width == GifFixture.Width && gif[0].Height == GifFixture.Height, "Output resolution changed.");
        int current = 0, until = (int)gif[0].AnimationDelay;
        long error = 0, samples = 0;
        i = 0;
        foreach (var frame in GifFixture.Frames(artwork))
        {
            double center = (i++ + .5) * 100 / GifFixture.Fps;
            while (center >= until && current + 1 < gif.Count) until += (int)gif[++current].AnimationDelay;
            if (i % 7 != 1 && i != GifFixture.Count) continue;
            var decoded = gif[current].ToByteArray(MagickFormat.Bgra);
            for (int j = 0; j < frame.Length; j += 4)
                for (int c = 0; c < 3; c++) error += Math.Abs(frame[j + c] - decoded[j + c]);
            samples += frame.Length / 4 * 3;
        }
        var report = new Measurement(new FileInfo(target).Length, timer.ElapsedMilliseconds, GifFixture.Width, GifFixture.Height,
            gif.Count, duration, Math.Round((double)error / samples, 3));
        return (preview, report);
    }

    [DllImport("user32.dll")]
    private static extern bool SetCursorPos(int x, int y);

    private static void CheckAnnotationHits()
    {
        var style = new AnnotationStyle { LineWidth = 8 };
        var arrow = new Annotation(AnnotationTool.Arrow, [new Point(10, 10), new Point(150, 100)], style);
        Require(!arrow.Hit(new Point(30, 90), 3), "Blank area inside the arrow's bounds should accept a new mark.");
        Require(arrow.Hit(new Point(80, 55), 3), "The arrow's shaft should be selectable.");
        var horizontal = new Annotation(AnnotationTool.Arrow, [new Point(10, 40), new Point(160, 40)], style);
        Require(horizontal.Hit(new Point(134, 50), 1), "The filled arrow head outside its shaft should be selectable.");
        var oval = new Annotation(AnnotationTool.Ellipse, [new Point(20, 20), new Point(140, 100)], style);
        Require(!oval.Hit(new Point(80, 60), 3) && oval.Hit(new Point(80, 20), 3),
            "An outlined ellipse should be selectable along its outline.");
        Require((oval with { Style = style with { Fill = ShapeFill.Fill } }).Hit(new Point(80, 60), 3),
            "A filled ellipse should be selectable from its interior.");
    }

    private static void CheckPinTextCopy()
    {
        var overlay = new PinTextSelectionOverlay(_ => { });
        const string text = "  foo.bar  🖥️";
        overlay.SetLines([new RecognizedLine(text, new(0, 0, 110, 16),
            [new("foo", new(20, 0, 30, 16)), new(".", new(50, 0, 5, 16)),
             new("bar", new(55, 0, 30, 16)), new("🖥️", new(95, 0, 15, 16))])], 110, 16);
        typeof(PinTextSelectionOverlay).GetField("anchorIndex", Private)!.SetValue(overlay, 0);
        int last = new System.Globalization.StringInfo(text).LengthInTextElements - 1;
        typeof(PinTextSelectionOverlay).GetField("currentIndex", Private)!.SetValue(overlay, last);
        Require(overlay.SelectedText == text, "Pin copy should preserve indentation, punctuation and whole graphemes.");
        typeof(PinTextSelectionOverlay).GetField("anchorIndex", Private)!.SetValue(overlay, last);
        Require(overlay.SelectedText == "🖥️", "A character selection should include the full emoji.");
    }

    private static async Task CheckRecognitionImagePreview()
    {
        const int width = 160, height = 1200;
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, new byte[width * height * 4], width * 4);
        var preview = new RecognitionImagePreview(bitmap);
        var window = new Window { Content = preview, Width = 340, Height = 300, ShowInTaskbar = false };
        window.Show();
        try
        {
            window.UpdateLayout();
            var viewport = Descendants<ScrollViewer>(preview).Single();
            var artwork = (Canvas)viewport.Content;
            var highlight = artwork.Children.OfType<System.Windows.Shapes.Rectangle>().Single();
            var area = new Rect(24, 1120, 88, 26);
            preview.Locate(area);
            await Until(() => viewport.VerticalOffset > 0, "the OCR image scrolled to the line");
            double y = Canvas.GetTop(highlight);
            Require(Math.Abs(y - area.Y * artwork.Width / width) < 1, "The OCR line was mapped to the wrong image coordinates.");
            Require(y >= viewport.VerticalOffset - 1 && y + highlight.Height <= viewport.VerticalOffset + viewport.ViewportHeight + 1,
                "The highlighted line is outside the original-image viewport.");
        }
        finally { window.Close(); }
    }

    private static async Task CheckTextRecognitionWindow()
    {
        const int width = 280, height = 640;
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, new byte[width * height * 4], width * 4);
        var lines = Enumerable.Range(0, 250).Select(index => new RecognizedLine(
            index == 0 ? "# OCR 示例" : index == 18 ? "需要核对的这一行" : $"测试行 {index:000}",
            new System.Drawing.RectangleF(12, 5 + index * 32, 150, 16), [])).ToArray();
        var window = new TextRecognitionWindow(bitmap);
        await window.SetDocumentAsync(OcrTextDocument.From(lines));
        window.Show();
        try
        {
            var rows = (ListBox)window.FindName("Rows");
            var search = (TextBox)window.FindName("Search");
            await Until(() => rows.ItemContainerGenerator.ContainerFromIndex(0) is not null, "OCR result rows render");
            Require(Descendants<ListBoxItem>(rows).Count() < lines.Length / 2, "The OCR reader must virtualize long lists.");
            ((RadioButton)window.FindName("LineMode")).IsChecked = true;
            search.Text = "需要核对";
            await Until(() => rows.Items.Count == 1 && rows.ItemContainerGenerator.ContainerFromIndex(0) is not null, "OCR search filters results");
            var locate = Descendants<Button>(rows).Single(button => AutomationProperties.GetName(button) == "在原图定位");
            locate.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            var original = (ContentControl)window.FindName("OriginalHost");
            var viewport = Descendants<ScrollViewer>(original).Single();
            await Until(() => viewport.VerticalOffset > 0, "OCR row locates the image");

            ((RadioButton)window.FindName("MarkdownMode")).IsChecked = true;
            var reader = (FlowDocumentScrollViewer)window.FindName("MarkdownReader");
            await Until(() => reader.Visibility == Visibility.Visible && reader.Document is not null, "Markdown is rendered without a browser");
            ((RadioButton)window.FindName("SourceMode")).IsChecked = true;
            var editor = (TextBox)window.FindName("MarkdownEditor");
            Require(editor.IsVisible && editor.Text.StartsWith("# OCR 示例"), "The Markdown source is readable and editable.");
            editor.Text = "## 改过的标题";
            ((RadioButton)window.FindName("PreviewMode")).IsChecked = true;
            await Until(() => reader.Visibility == Visibility.Visible, "Markdown preview refreshes after editing");
            var text = new System.Windows.Documents.TextRange(reader.Document!.ContentStart, reader.Document.ContentEnd);
            Require(text.Text.Contains("改过的标题"), "The same edited Markdown is used for preview and copy.");
        }
        finally { window.Close(); }
    }

    private static async Task CheckEditorZoom()
    {
        const int width = 600, height = 400;
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, new byte[width * height * 4], width * 4);
        var editor = new EditorWindow(bitmap, _ => { }, _ => { }, _ => { }, () => { }, () => { }, _ => { })
            { Width = 520, Height = 410 };
        editor.ApplyOperationHotkeys(new Dictionary<string, Hotkey>(OperationShortcut.Defaults)
        {
            [OperationShortcut.FitImage.Id] = new(0, (uint)KeyInterop.VirtualKeyFromKey(Key.F6))
        });
        editor.Show();
        try
        {
            editor.UpdateLayout();
            var viewport = Descendants<ScrollViewer>(editor).Single();
            var canvas = Descendants<AnnotationSurface>(viewport).Single();
            var controls = Descendants<Button>(editor).Where(button => AutomationProperties.GetName(button) is "适合窗口" or "放大画布")
                .ToDictionary(AutomationProperties.GetName);
            double fitScale = canvas.Scale;
            Require(viewport.ScrollableWidth == 0 && viewport.ScrollableHeight == 0, "Fit should show the whole image.");
            var center = new Point(viewport.ViewportWidth / 2, viewport.ViewportHeight / 2);
            Point original = canvas.ToImage(viewport.TranslatePoint(center, canvas));

            Invoke(controls["放大画布"]);
            await Until(() => canvas.Scale > fitScale && viewport.HorizontalOffset > 0 && viewport.VerticalOffset > 0,
                "zoom in around the viewport center");
            Point anchored = canvas.ToImage(viewport.TranslatePoint(center, canvas));
            Require((anchored - original).Length * canvas.Scale < 2, "Zoom moved the image point under the anchor.");
            viewport.ScrollToRightEnd();
            viewport.ScrollToBottom();
            await Until(() => Math.Abs(viewport.HorizontalOffset - viewport.ScrollableWidth) < 1 &&
                Math.Abs(viewport.VerticalOffset - viewport.ScrollableHeight) < 1, "bottom-right of enlarged image");

            var crop = new Rect(23, 31, 103, 79);
            editor.RestoreDraft(new EditorWindow.Draft(bitmap, DateTime.Now, [], crop));
            BitmapSource full = canvas.Render(crop: false), cropped = canvas.Render(crop: true);
            Require(full.PixelWidth == width && full.PixelHeight == height && cropped.PixelWidth == crop.Width &&
                cropped.PixelHeight == crop.Height, "Zoom changed the export or crop dimensions.");

            Require(controls["适合窗口"].ToolTip is ToolTip { Content: "适合窗口 F6" }, "Fit hint did not update to the recorded key.");
            Press(editor, Key.F6);
            await Until(() => Math.Abs(canvas.Scale - fitScale) < .001 && viewport.ScrollableWidth == 0 &&
                viewport.ScrollableHeight == 0, "restore fit and remove both scroll ranges");
            Console.WriteLine("PASS image zoom anchor, viewport edges, original crop pixels and reset to fit.");
        }
        finally { editor.Close(); }
    }

    private static async Task CheckSelection(TapSnapHost host, string? output = null)
    {
        var shortcuts = (Dictionary<string, (string Title, Action Action)>)typeof(TapSnapHost).GetField("hotkeyActions", Private)!.GetValue(host)!;
        var screen = Desktop.Monitors().First().Bounds;
        var seam = FindMonitorSeam(640, 320);
        var region = seam.IsEmpty ? System.Drawing.Rectangle.FromLTRB(screen.Left + 60, screen.Top + 80,
            screen.Left + screen.Width * 2 / 3, screen.Top + screen.Height / 2) : seam;
        async Task<(SelectionWindow Overlay, Task Opening)> DrawSelection(string shortcut = "capture")
        {
            var opening = Application.Current.Dispatcher.InvokeAsync(shortcuts[shortcut].Action);
            await Until(() => Application.Current.Windows.OfType<SelectionWindow>().Any(w => w.IsVisible), "selection window");
            SelectionWindow At(int x, int y) => Application.Current.Windows.OfType<SelectionWindow>()
                .Single(w => w.IsVisible && Desktop.TryWindowBounds(w, out var bounds) && bounds.Contains(x, y));
            var overlay = At(region.Left, region.Top);
            var canvas = (Canvas)overlay.Content;
            Require(SetCursorPos(region.Left, region.Top), "Cannot set cursor on the capture desktop.");
            canvas.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
                { RoutedEvent = UIElement.MouseLeftButtonDownEvent });
            Require(SetCursorPos(region.Right, region.Bottom), "Cannot move cursor.");
            canvas.RaiseEvent(new MouseEventArgs(Mouse.PrimaryDevice, Environment.TickCount) { RoutedEvent = Mouse.MouseMoveEvent });
            canvas.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left)
                { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
            overlay = At(region.Right, region.Bottom);
            overlay.UpdateLayout();
            return (overlay, opening.Task);
        }

        var (overlay, opening) = await DrawSelection();
        var canvas = (Canvas)overlay.Content;
        var dock = Descendants<Border>(canvas).Single(b => AutomationProperties.GetName(b) == "标注工具栏");
        Require(dock.IsVisible && dock.ActualWidth > 0 && dock.ActualHeight == 44, "Dock missing on first drag release.");
        var buttons = Descendants<Button>(dock).ToDictionary(AutomationProperties.GetName);
        foreach (var name in new[] { "箭头", "编辑 ↵", "长截图", "横向长截", "录屏", "更多工具与操作", "复制 Ctrl+C" })
            Require(buttons.ContainsKey(name), "Missing first-stage button " + name);
        Require(buttons["箭头"].ToolTip is ToolTip { Content: "箭头 A" }, "Arrow button does not show its key.");
        if (output != null)
        {
            var size = new Size(Math.Ceiling(dock.ActualWidth), Math.Ceiling(dock.ActualHeight));
            var visual = new DrawingVisual();
            using (var graphics = visual.RenderOpen()) graphics.DrawRectangle(new VisualBrush(dock), null, new Rect(size));
            var bitmap = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
            bitmap.Render(visual);
            var png = new PngBitmapEncoder();
            png.Frames.Add(BitmapFrame.Create(bitmap));
            using var file = File.Create(Path.Combine(output, "selection-toolbar.png"));
            png.Save(file);
        }
        Invoke(buttons["箭头"]);
        await Until(() => Application.Current.Windows.OfType<EditorWindow>().Any(w => w.IsVisible), "editor after selecting arrow");
        await opening;
        var editor = Application.Current.Windows.OfType<EditorWindow>().Single(w => w.IsVisible);
        Require(editor.PixelCrop == new Int32Rect(0, 0, region.Width, region.Height), "Editor lost part of the selected image.");
        if (!seam.IsEmpty)
            Require(Desktop.TryWindowBounds(editor, out var frame) &&
                Desktop.Monitors().Count(screen => screen.Bounds.IntersectsWith(frame)) >= 2,
                "The screenshot editor jumped to one monitor.");
        Require(Equals(typeof(EditorWindow).GetField("tool", Private)!.GetValue(editor), AnnotationTool.Arrow),
            "Editor did not start with arrow selected.");
        editor.Close();
        Console.WriteLine("PASS native screenshot action, drag, first-stage toolbar and editor with arrow selected.");

        var (shortcutOverlay, shortcutOpening) = await DrawSelection();
        Press(shortcutOverlay, Key.W);
        await Until(() => Application.Current.Windows.OfType<EditorWindow>().Any(w => w.IsVisible), "editor after watermark shortcut");
        await shortcutOpening;
        var shortcutEditor = Application.Current.Windows.OfType<EditorWindow>().Single(w => w.IsVisible);
        var selectedTool = typeof(EditorWindow).GetField("tool", Private)!;
        Require(Equals(selectedTool.GetValue(shortcutEditor), AnnotationTool.Watermark), "W did not select the overflow tool.");
        Press(shortcutEditor, Key.B);
        Require(Equals(selectedTool.GetValue(shortcutEditor), AnnotationTool.Pen), "B did not switch to the brush in the editor.");
        shortcutEditor.Close();
        Console.WriteLine("PASS stage-one watermark shortcut and in-editor brush shortcut.");

        var (longShotOverlay, longShotOpening) = await DrawSelection("longShot");
        var choices = Descendants<Button>(longShotOverlay).Where(button => button.IsVisible).ToList();
        var vertical = choices.Single(button => Equals(button.Tag, CaptureAction.LongShot));
        var horizontal = choices.Single(button => Equals(button.Tag, CaptureAction.HorizontalLongShot));
        Require(Math.Abs(vertical.ActualWidth - horizontal.ActualWidth) <= 1 && vertical.ToolTip is string enter && enter.Contains("Enter") &&
                choices.Any(b => AutomationProperties.GetName(b) == "取消" && b.ToolTip is string hint && hint.Contains("Esc")),
                "Long-shot choices should be balanced and expose the Enter and Esc shortcuts.");
        foreach (var (choice, title) in new[] { (vertical, "纵向长截"), (horizontal, "横向长截") })
        {
            var icon = Descendants<Viewbox>(choice).Single();
            var label = Descendants<TextBlock>(choice).Single(t => t.Text == title);
            double iconLeft = icon.TranslatePoint(new Point(), choice).X;
            double labelLeft = label.TranslatePoint(new Point(), choice).X;
            Require(AutomationProperties.GetName(choice) == title && iconLeft >= 10 &&
                    labelLeft >= iconLeft + icon.ActualWidth + 4 && choice.ActualWidth - labelLeft - label.ActualWidth >= 10,
                    $"Missing spacing or accessible name in {title}.");
        }
        Invoke(horizontal);
        await Until(() => Application.Current.Windows.OfType<LongShotWindow>().Any(w => w.IsVisible), "horizontal long-shot from shortcut");
        await longShotOpening;
        var longShot = Application.Current.Windows.OfType<LongShotWindow>().Single(w => w.IsVisible);
        Require(longShot.Title.Contains("横向") && Equals(typeof(LongShotWindow).GetField("selection", Private)!.GetValue(longShot), region),
            "Direct horizontal choice did not retain the selected desktop region.");
        longShot.Close();

        if (!seam.IsEmpty)
        {
            var (recordOverlay, recordOpening) = await DrawSelection("record");
            Invoke(Descendants<Button>(recordOverlay).Single(b => b.IsVisible && Equals(b.Tag, CaptureAction.Record)));
            await recordOpening;
            var recorder = Application.Current.Windows.OfType<RecordingWindow>().Single(w => w.IsVisible);
            Require(Equals(typeof(RecordingWindow).GetField("captureRegion", Private)!.GetValue(recorder), region),
                "Recording shortcut lost part of the cross-monitor selection.");
            recorder.Close();
        }
    }

    private static async Task CheckClipboard(RecordingPreview preview, string saved)
    {
        Clipboard.Clear();
        preview.Show();
        var panel = Application.Current.Windows.Cast<Window>().Single(w => w.Title == "录屏预览");
        panel.UpdateLayout();
        var copy = Descendants<Button>(panel).Single(b => Equals(b.Content, "复制 GIF"));
        Invoke(copy);
        await Until(() => Clipboard.ContainsData("GIF") && Clipboard.ContainsFileDropList(), "GIF clipboard formats", 90);
        var file = Clipboard.GetFileDropList().Cast<string>().Single();
        using var data = (Stream)Clipboard.GetData("GIF")!;
        using var memory = new MemoryStream();
        data.CopyTo(memory);
        var bytes = File.ReadAllBytes(file);
        Require(bytes.SequenceEqual(memory.ToArray()) && bytes.SequenceEqual(File.ReadAllBytes(saved)),
            "Clipboard bytes, its file and the regular GIF export differ.");
        Console.WriteLine($"PASS Windows clipboard GIF bytes and file match saved export ({bytes.Length} bytes).");

        // Exercise the same trim controls and downscaling as the preview UI.
        EditField(panel, "开始秒数", "1");
        EditField(panel, "结束秒数", "3");
        await GifOption(panel, "最长边", "640 像素");
        Invoke(copy);
        await Until(() => Clipboard.GetFileDropList().Cast<string>().Any(p => p != file && p.EndsWith(".gif")),
            "cropped and resized GIF", 90);
        using (var trimmed = new MagickImageCollection(Clipboard.GetFileDropList()[0]!))
            Require(trimmed[0].Width == 640 && trimmed[0].Height == 360 && trimmed.Sum(f => (int)f.AnimationDelay) == 200,
                "Preview range or GIF downscaling was lost.");
        Console.WriteLine("PASS selected GIF range 1–3 s, 640 × 360, exactly two seconds.");

        var videoButton = Descendants<Button>(panel).Single(b => Equals(b.Content, "复制视频"));
        Invoke(videoButton);
        await Until(() =>
        {
            var status = Descendants<TextBlock>(panel).FirstOrDefault(t => t.Text.StartsWith("导出失败"));
            Require(status == null, status?.Text ?? "");
            return Clipboard.GetFileDropList().Cast<string>().Any(p => p.EndsWith(".mp4"));
        }, "trimmed MP4 clipboard file", 90);
        var video = await Windows.Storage.StorageFile.GetFileFromPathAsync(Clipboard.GetFileDropList()[0]!);
        var info = await video.Properties.GetVideoPropertiesAsync();
        Require(Math.Abs(info.Duration.TotalSeconds - 2) < .1 && !Clipboard.ContainsData("GIF"),
            "MP4 clipboard file did not preserve the selected range.");
        Console.WriteLine($"PASS copied MP4 duration {info.Duration.TotalSeconds:F2} s.");
        await CheckTimedAnnotation(panel, Path.GetDirectoryName(saved)!);
        panel.Close();
    }

    private static IEnumerable<T> Descendants<T>(DependencyObject root) where T : DependencyObject
    {
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(root); i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T match) yield return match;
            foreach (var nested in Descendants<T>(child)) yield return nested;
        }
    }

    private static void Invoke(Button button) =>
        ((IInvokeProvider)new ButtonAutomationPeer(button).GetPattern(PatternInterface.Invoke)!).Invoke();

    private static void Press(Window window, Key key)
    {
        var source = PresentationSource.FromVisual(window) ?? throw new InvalidOperationException("Window not ready for key input.");
        var args = new KeyEventArgs(Keyboard.PrimaryDevice, source, Environment.TickCount, key)
            { RoutedEvent = Keyboard.PreviewKeyDownEvent };
        window.RaiseEvent(args);
        Require(args.Handled, $"The toolbar did not handle {key}.");
    }

    private static async Task Until(Func<bool> predicate, string description, int seconds = 15)
    {
        var timer = Stopwatch.StartNew();
        while (!predicate())
        {
            Require(timer.Elapsed.TotalSeconds < seconds, "Timed out waiting for " + description);
            await Task.Delay(50);
        }
    }

    private static void Require(bool passed, string detail)
    {
        if (!passed) throw new InvalidOperationException(detail);
    }
}
