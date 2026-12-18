using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using ImageMagick;
using TapSnap.Windows;
using Windows.Graphics.Imaging;
using Windows.Media.Editing;
using Windows.Storage;

internal static partial class Program
{
    private static Button ButtonNamed(DependencyObject parent, string name) =>
        Descendants<Button>(parent).Single(b => AutomationProperties.GetName(b) == name || Equals(b.Content, name));

    private static void Snapshot(FrameworkElement panel, string path)
    {
        panel.UpdateLayout();
        var size = new Size(Math.Ceiling(panel.ActualWidth), Math.Ceiling(panel.ActualHeight));
        var visual = new DrawingVisual();
        using (var dc = visual.RenderOpen())
        {
            var bounds = new Rect(size);
            dc.DrawRectangle(Window.GetWindow(panel)?.Background, null, bounds);
            dc.DrawRectangle(new VisualBrush(panel), null, bounds);
        }
        var image = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
        image.Render(visual);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(image));
        using var output = File.Create(path);
        encoder.Save(output);
    }

    private static async Task CheckHistoryFilters(TapSnapHost host, string output)
    {
        var history = (ClipboardHistory)typeof(TapSnapHost).GetField("history", Private)!.GetValue(host)!;
        const string example = "TapSnap 分类测试";
        Clipboard.SetText(example);
        await Until(() => history.Entries.Any(e => e.Text == example), "fixture text in history");
        Images.Copy(BitmapSource.Create(40, 20, 96, 96, PixelFormats.Bgra32, null, Enumerable.Repeat((byte)255, 3200).ToArray(), 160));
        await Until(() => history.Entries.Any(e => e.ImagePath != null), "fixture image in history");
        var shortcuts = (Dictionary<string, (string Title, Action Action)>)typeof(TapSnapHost).GetField("hotkeyActions", Private)!.GetValue(host)!;
        shortcuts["history"].Action();
        var window = Application.Current.Windows.OfType<ClipboardHistoryWindow>().Single();
        window.UpdateLayout();
        var buttons = Descendants<RadioButton>(window).ToDictionary(b => (string)b.Content);
        Require(buttons.Count == 3 && buttons["全部"].IsChecked == true, "Missing history segments.");
        var surfaces = buttons.ToDictionary(pair => pair.Key, pair => pair.Value.Template.FindName("Segment", pair.Value) as Border);
        Require(surfaces.Values.All(b => b != null), "History filter is missing its segmented control template.");
        foreach (string filter in new[] { "文字", "图片", "全部" })
        {
            ((ISelectionItemProvider)new RadioButtonAutomationPeer(buttons[filter]).GetPattern(PatternInterface.SelectionItem)!).Select();
            window.UpdateLayout();
            Require(Equals(surfaces[filter]!.Background, window.FindResource("Snap.Panel")), "Selected history segment is not highlighted.");
            Require(Descendants<TextBlock>(window).Any(t => t.Text == example) == (filter != "图片") &&
                Descendants<Button>(window).Any(b => Equals(b.Content, "编辑")) == (filter != "文字"), "Wrong rows for " + filter);
        }
        Snapshot((FrameworkElement)window.Content, Path.Combine(output, "clipboard-filters.png"));
        window.Close();

        // 验证收藏置顶、清空保留已钉住项与侧边垂落画廊样式目录及呼出/收起生命周期
        Require(DropGalleryCatalog.Styles.SequenceEqual(["扭绞天然麻绳", "徕卡编织伞绳", "双轨垂绳画廊", "相机编织宽挂带", "暗房电影胶片", "日光白胶片"]),
            "Unexpected drop gallery styles.");
        Require(DropGalleryCatalog.ResolveMaxItems(0) == 6 && DropGalleryCatalog.ResolveMaxItems(10) == 10 && DropGalleryCatalog.ResolveMaxItems(99) == 12,
            "Unexpected drop gallery max items clamp.");
        var textEntry = history.Entries.First(e => e.Text == example);
        var imageEntry = history.Entries.First(e => e.ImagePath != null);
        history.TogglePin(textEntry.Id);
        Require(history.Entries.First(e => e.Id == textEntry.Id).Pinned, "Pin toggle did not persist in memory.");
        Require(history.ClearUnpinnedImages() >= 1, "ClearUnpinnedImages should remove unpinned images.");
        Require(history.Entries.Any(e => e.Id == textEntry.Id), "ClearUnpinnedImages must keep pinned text.");
        Require(!history.Entries.Any(e => e.Id == imageEntry.Id), "ClearUnpinnedImages must remove unpinned image.");
        history.Clear(keepPinned: true);
        Require(history.Entries.Any(e => e.Id == textEntry.Id && e.Pinned), "Clear(keepPinned: true) must keep pinned entries.");
        history.TogglePin(textEntry.Id);

        async Task<Guid> AddGalleryImage()
        {
            var before = history.Entries.Select(e => e.Id).ToHashSet();
            Images.Copy(BitmapSource.Create(24, 24, 96, 96, PixelFormats.Bgra32, null, new byte[24 * 24 * 4], 96));
            await Until(() => history.Entries.Any(e => e.ImagePath != null && !before.Contains(e.Id)), "gallery image");
            return history.Entries.Single(e => e.ImagePath != null && !before.Contains(e.Id)).Id;
        }
        var first = await AddGalleryImage();
        var second = await AddGalleryImage();
        var cursor = Desktop.Cursor;
        var screen = Desktop.CursorMonitor;
        SetCursorPos(screen.Left + screen.Width / 2, screen.Top + screen.Height / 2);
        shortcuts["gallery"].Action();
        var gallery = Application.Current.Windows.OfType<DropGalleryWindow>().Single();
        try
        {
            var canvas = (DropGalleryCanvas)gallery.Content;
            Rect Bounds(string name) => (Rect)typeof(DropGalleryCanvas).GetField(name, Private)!.GetValue(canvas)!;
            await Until(() => Bounds("handleRect").Width > 0 && !(bool)typeof(DropGalleryCanvas).GetField("loopRunning", Private)!.GetValue(canvas)!, "gallery settling");
            Require(Bounds("stylePillRect").IsEmpty, "Hidden gallery toolbar must not accept clicks.");
            var tray = Bounds("toolbarHoverRect");
            var center = canvas.PointToScreen(new Point(tray.Left + 20, tray.Bottom - 20));
            var below = canvas.PointToScreen(new Point(tray.Left + 20, tray.Bottom + 5));
            Require(canvas.InsideGallery(new System.Drawing.Point((int)center.X, (int)center.Y)) &&
                !canvas.InsideGallery(new System.Drawing.Point((int)below.X, (int)below.Y)),
                "An unused part of the window below the toolbar must allow pinning.");
            SetCursorPos((int)center.X, (int)center.Y);
            await Until(() => !Bounds("stylePillRect").IsEmpty, "hovering the transparent toolbar area");
            SetCursorPos(screen.Left + screen.Width / 2, screen.Top + screen.Height / 2);
            await Until(() => Bounds("stylePillRect").IsEmpty, "leaving the toolbar");

            int confirmations = 0;
            canvas.ConfirmDeletePinned = () => ++confirmations == 2;
            history.TogglePin(first);
            canvas.DeleteImage(first);
            Require(confirmations == 1 && history.Entries.Any(e => e.Id == first && e.Pinned), "A cancelled pinned delete must preserve the image.");
            canvas.DeleteImage(second);
            Require(confirmations == 1 && !history.Entries.Any(e => e.Id == second) && history.Entries.Any(e => e.Id == first),
                "A single delete must only remove the requested unpinned image.");
            canvas.DeleteImage(first);
            Require(confirmations == 2 && !history.Entries.Any(e => e.Id == first) && history.Entries.Any(e => e.Id == textEntry.Id) &&
                !gallery.IsRetracting, "Confirmed deletion must keep the gallery open and preserve unrelated history.");
        }
        finally
        {
            gallery.Close();
            SetCursorPos(cursor.X, cursor.Y);
        }
        Console.WriteLine("PASS one-click history segments, pinning, clear-protection, and side drop gallery lifecycle.");
    }

    private static void EditField(Window panel, string name, string text)
    {
        var field = Descendants<TextBox>(panel).Single(s => AutomationProperties.GetName(s) == name);
        field.Text = text;
        field.RaiseEvent(new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(field)!, Environment.TickCount, Key.Enter)
            { RoutedEvent = Keyboard.PreviewKeyDownEvent });
    }

    private static async Task<MenuItem> GifMenu(Window panel, string title)
    {
        var button = ButtonNamed(panel, "GIF 导出选项");
        Invoke(button);
        await Until(() => button.ContextMenu?.IsOpen == true, "GIF menu");
        return button.ContextMenu!.Items.OfType<MenuItem>().Single(i => Equals(i.Header, title));
    }

    private static async Task GifOption(Window panel, string group, string label)
    {
        var parent = await GifMenu(panel, group);
        var item = parent.Items.OfType<MenuItem>().Single(c => Equals(c.Header, label));
        item.RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
        ButtonNamed(panel, "GIF 导出选项").ContextMenu!.IsOpen = false;
    }

    private static async Task Drag(FrameworkElement view, Point from, Point to)
    {
        var p = view.PointToScreen(from);
        Require(SetCursorPos((int)Math.Round(p.X), (int)Math.Round(p.Y)), "Cannot position mouse.");
        await Task.Delay(65);
        view.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left) { RoutedEvent = UIElement.MouseLeftButtonDownEvent });
        p = view.PointToScreen(to);
        Require(SetCursorPos((int)Math.Round(p.X), (int)Math.Round(p.Y)), "Cannot move mouse.");
        await Task.Delay(65);
        view.RaiseEvent(new MouseEventArgs(Mouse.PrimaryDevice, Environment.TickCount) { RoutedEvent = Mouse.MouseMoveEvent });
        view.RaiseEvent(new MouseButtonEventArgs(Mouse.PrimaryDevice, Environment.TickCount, MouseButton.Left) { RoutedEvent = UIElement.MouseLeftButtonUpEvent });
    }

    private static async Task CheckTimedAnnotation(Window panel, string folder)
    {
        await GifOption(panel, "帧率", "10 FPS");
        var ink = Descendants<RecordingMarkupEditor>(panel).Single();
        var timeline = Descendants<RecordingTimeline>(panel).Single();
        panel.Activate();
        Invoke(ButtonNamed(panel, "打码"));
        await Task.Delay(100);
        await Drag(ink, new Point(ink.ActualWidth * .39, ink.ActualHeight * .39), new Point(ink.ActualWidth * .61, ink.ActualHeight * .61));
        Require(ink.Items is [{ Start: 0, End: 5 }], "Mask should cover the whole recording by default.");
        // Selecting the new annotation opens its inspector and moves the timeline.
        await panel.Dispatcher.InvokeAsync(panel.UpdateLayout, DispatcherPriority.ApplicationIdle);
        var seek = new Point(9 + (timeline.ActualWidth - 18) * 1.5 / 5, 19);
        await Drag(timeline, seek, seek);
        var clock = Descendants<TextBlock>(panel).Single(t => AutomationProperties.GetName(t) == "当前播放时间");
        double at = double.Parse(clock.Text.Split('/')[0], System.Globalization.CultureInfo.CurrentCulture);
        Require(Math.Abs(at - 1.5) < .025, $"Timeline click at 1.5 seconds reached {clock.Text}.");
        Invoke(ButtonNamed(panel, "上一帧"));
        await Until(() => clock.Text.StartsWith("1.400"), "previous frame");
        Invoke(ButtonNamed(panel, "下一帧"));
        await Until(() => clock.Text.StartsWith("1.467"), "next frame");
        Invoke(ButtonNamed(panel, "下一帧"));
        await Until(() => clock.Text.StartsWith("1.533"), "source frame at 23/15");
        Invoke(ButtonNamed(panel, "仅此帧"));
        await Until(() => ink.Items[0].Start > 1.53 && ink.Items[0].End <= 1.600001, "one-frame interval");
        Invoke(ButtonNamed(panel, "撤销"));
        await Until(() => ink.Items[0].End == 5, "undo range");
        Invoke(ButtonNamed(panel, "重做"));
        await Until(() => ink.Items[0].End < 2, "redo range");
        Snapshot((FrameworkElement)panel.Content, Path.Combine(folder, "recording-timeline.png"));

        async Task<string> Copy(string title, string extension)
        {
            string? old = Clipboard.GetFileDropList().Cast<string>().FirstOrDefault();
            Invoke(ButtonNamed(panel, title));
            await Until(() =>
            {
                var problem = Descendants<TextBlock>(panel).FirstOrDefault(t => t.Text.StartsWith("导出失败"));
                Require(problem == null, problem?.Text ?? "");
                return Clipboard.GetFileDropList().Cast<string>().Any(p => p != old && p.EndsWith(extension));
            }, title, 90);
            return Clipboard.GetFileDropList()[0]!;
        }
        var gifPath = await Copy("复制 GIF", ".gif");
        using (var gif = new MagickImageCollection(gifPath))
        {
            Require(gif.Sum(f => (int)f.AnimationDelay) == 200, "Inserting mask boundaries extended the GIF.");
            gif.Coalesce();
            int position = 0, covered = 0;
            foreach (var image in gif)
            {
                int next = position + (int)image.AnimationDelay;
                bool masked = position < 60 && next > 53;
                using var pixels = image.GetPixels();
                var color = pixels.GetPixel((int)image.Width / 2, (int)image.Height / 2).ToColor()!;
                Require((Math.Max(color.R, Math.Max(color.G, color.B)) < 10) == masked, $"Wrong GIF center pixel at {position} cs.");
                if (masked) covered += next - position;
                position = next;
            }
            Require(covered == 7, "A source frame between 10 FPS samples was lost.");
        }
        Console.WriteLine("PASS trimmed clipboard GIF shows the mask for exactly 7 centiseconds.");
        var mp4 = await Copy("复制视频", ".mp4");
        File.Copy(mp4, Path.Combine(folder, "clipboard-annotated.mp4"), true);
        string savedGif = Path.Combine(folder, "annotated.gif");
        var saveGif = await GifMenu(panel, "保存 GIF…");
        await SaveThroughDialog(panel, savedGif, () =>
            ((IInvokeProvider)new MenuItemAutomationPeer(saveGif).GetPattern(PatternInterface.Invoke)!).Invoke());
        Require(File.ReadAllBytes(savedGif).SequenceEqual(File.ReadAllBytes(gifPath)), "Saved and copied annotation GIFs differ.");
        string savedVideo = Path.Combine(folder, "annotated.mp4");
        await SaveThroughDialog(panel, savedVideo, () => Invoke(ButtonNamed(panel, "保存视频…")));
        Invoke(ButtonNamed(panel, "恢复全段"));
        await Until(() => Descendants<TextBox>(panel).Any(b => AutomationProperties.GetName(b) == "结束秒数" && b.Text == "5"), "reset full range");
        string full = await Copy("复制视频", ".mp4");
        File.Copy(full, Path.Combine(folder, "full-annotated.mp4"), true);
        await CheckMoviePixels(mp4, 1);
        await CheckMoviePixels(savedVideo, 1);
        await CheckMoviePixels(full, 0);
        Console.WriteLine("PASS source frame 23/15 appears only at 53–60 cs of the trimmed GIF, and in trimmed and full MP4. Native save dialogs and clipboard exports agree.");
    }

    private static async Task CheckMoviePixels(string path, int trimStart)
    {
        var movie = new MediaComposition();
        movie.Clips.Add(await MediaClip.CreateFromFileAsync(await StorageFile.GetFileFromPathAsync(path)));
        foreach (var (sourceTime, black) in new[] { (1.44, false), (1.54, true), (1.68, false) })
        {
            using var stream = await movie.GetThumbnailAsync(TimeSpan.FromSeconds(sourceTime - trimStart), 320, 180, VideoFramePrecision.NearestFrame);
            var decoder = await Windows.Graphics.Imaging.BitmapDecoder.CreateAsync(stream);
            var data = await decoder.GetPixelDataAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, new BitmapTransform(),
                ExifOrientationMode.IgnoreExifOrientation, ColorManagementMode.DoNotColorManage);
            var pixels = data.DetachPixelData();
            int at = (90 * 320 + 160) * 4;
            Require((Math.Max(pixels[at], Math.Max(pixels[at + 1], pixels[at + 2])) < 20) == black,
                $"MP4 center pixel wrong at source time {sourceTime} ({pixels[at]}, {pixels[at + 1]}, {pixels[at + 2]}).");
        }
    }

    private static System.Drawing.Rectangle FindMonitorSeam(int width, int height)
    {
        var monitors = Desktop.Monitors();
        System.Drawing.Rectangle seam = default;
        int best = -1;
        foreach (var (_, a) in monitors)
            foreach (var (_, b) in monitors)
            {
                int top = Math.Max(a.Top, b.Top), bottom = Math.Min(a.Bottom, b.Bottom);
                int left = Math.Max(a.Left, b.Left), right = Math.Min(a.Right, b.Right);
                System.Drawing.Rectangle region;
                if (a.Right == b.Left && bottom - top >= height)
                    region = new(a.Right - width / 2, top + (bottom - top - height) / 2, width, height);
                else if (a.Bottom == b.Top && right - left >= width)
                    region = new(left + (right - left - width) / 2, a.Bottom - height / 2, width, height);
                else continue;
                int priority = (Desktop.ScaleForMonitor(a) != Desktop.ScaleForMonitor(b) ? 2 : 0)
                    + (region.X < 0 || region.Y < 0 ? 1 : 0);
                if (priority <= best) continue;
                best = priority;
                seam = region;
            }
        return seam;
    }

    private static async Task<RecordingPreview?> RecordAcrossMonitorSeam(BitmapSource fixture)
    {
        Window? marker = null;
        RecordingWindow? recorder = null;
        var cursor = Desktop.Cursor;
        try
        {
            int w = fixture.PixelWidth, h = fixture.PixelHeight;
            var seam = FindMonitorSeam(w, h);
            if (seam.IsEmpty)
            {
                Console.WriteLine("SKIP live cross-monitor recording: no adjacent extended displays.");
                return null;
            }
            Require(!Desktop.Monitors().Any(screen => screen.Bounds.Contains(seam)), "Test region must cross the monitor seam.");
            marker = new Window
            {
                WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize, ShowActivated = false,
                Topmost = true, ShowInTaskbar = false, Content = new Image { Source = fixture, Stretch = Stretch.Fill }
            };
            marker.Show();
            Desktop.Place(marker, seam);
            await marker.Dispatcher.InvokeAsync(() => marker.UpdateLayout(), DispatcherPriority.ApplicationIdle);
            // WM_DPICHANGED may have resized the fixture when it moved from the primary screen.
            Desktop.Place(marker, seam);
            Desktop.Flush();
            var result = new TaskCompletionSource<RecordingPreview>();
            recorder = new RecordingWindow(seam, new Settings { RecordCursor = false, RecordFrameRate = 60 },
                preview => result.TrySetResult(preview));
            Require(SetCursorPos(seam.Left, seam.Top), "Cannot position cursor away from recording controls.");
            recorder.Show();
            await Until(() => !recorder.IsVisible, "idle recording controls hide");
            Require(Desktop.TryWindowBounds(recorder, out var controls), "Cannot locate hidden controls.");
            Require(SetCursorPos(controls.Left + controls.Width / 2, controls.Top + controls.Height / 2),
                "Cannot hover over recording controls.");
            await Until(() => recorder.IsVisible, "hover restores recording controls");
            var pause = ButtonNamed(recorder, "暂停录制");
            Invoke(pause);
            Require(SetCursorPos(seam.Left, seam.Top), "Cannot leave recording controls.");
            await Task.Delay(1700);
            Require(recorder.IsVisible && Equals(pause.ToolTip, "继续录制"), "Pause must keep the controls visible.");
            Invoke(pause);
            await Until(() => !recorder.IsVisible, "recording controls hide again after resume");
            recorder.Finish();
            return await result.Task.WaitAsync(TimeSpan.FromSeconds(10));
        }
        finally
        {
            if (recorder?.IsLoaded == true) recorder.Close();
            if (recorder != null) SetCursorPos(cursor.X, cursor.Y);
            marker?.Close();
        }
    }

    private static async Task CheckRecordingOrientation()
    {
        // Use an odd selection so that the MP4's even-size crop is exercised too.
        const int width = 161, height = 97;
        Color[] colors = [Colors.Red, Colors.Lime, Colors.Blue, Colors.Yellow];
        var pixels = new byte[width * height * 4];
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                var color = colors[(y >= height / 2 ? 2 : 0) + (x >= width / 2 ? 1 : 0)];
                int offset = (y * width + x) * 4;
                pixels[offset] = color.B;
                pixels[offset + 1] = color.G;
                pixels[offset + 2] = color.R;
                pixels[offset + 3] = 255;
            }
        var image = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgra32, null, pixels, width * 4);
        var frames = new RecordingFrames(width, height);
        using var preview = new RecordingPreview(frames, TimeSpan.FromSeconds(.5), 60, null);
        frames.Add(TimeSpan.Zero, image);
        frames.Stop();
        await frames.Completion;

        void CheckCorners(string format, int w, int h, Func<int, int, Color> pixel)
        {
            for (int corner = 0; corner < colors.Length; corner++)
            {
                var actual = pixel(w * ((corner & 1) * 2 + 1) / 4, h * ((corner >> 1) * 2 + 1) / 4);
                var expected = colors[corner];
                Require(Math.Abs(actual.R - expected.R) < 45 && Math.Abs(actual.G - expected.G) < 45 &&
                    Math.Abs(actual.B - expected.B) < 45, $"{format} corner {corner}: expected {expected}, got {actual}.");
            }
        }

        using var live = await RecordAcrossMonitorSeam(image);
        var recording = live ?? preview;
        string gifPath = Path.Combine(frames.Folder, "orientation.gif");
        recording.SaveGif(gifPath, 0, .5, 10, width, CancellationToken.None, []);
        using (var gif = new MagickImageCollection(gifPath))
        using (var gifPixels = gif[0].GetPixels())
        {
            Require(gif[0].Width == width && gif[0].Height == height, "Incorrect GIF dimensions.");
            CheckCorners("GIF", width, height, (x, y) =>
            {
                var rgb = gifPixels.GetPixel(x, y).ToColor()!;
                return Color.FromRgb(rgb.R, rgb.G, rgb.B);
            });
        }
        string mp4Path = Path.Combine(frames.Folder, "orientation.mp4");
        await recording.SaveMp4(mp4Path, 0, .5, CancellationToken.None);
        var movie = new MediaComposition();
        var clip = await MediaClip.CreateFromFileAsync(await StorageFile.GetFileFromPathAsync(mp4Path));
        var video = clip.GetVideoEncodingProperties();
        Require(video.Width == 160 && video.Height == 96, "Incorrect MP4 dimensions.");
        movie.Clips.Add(clip);
        using var stream = await movie.GetThumbnailAsync(TimeSpan.FromSeconds(.2), 160, 96, VideoFramePrecision.NearestFrame);
        var decoder = await Windows.Graphics.Imaging.BitmapDecoder.CreateAsync(stream);
        var data = await decoder.GetPixelDataAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, new BitmapTransform(),
            ExifOrientationMode.IgnoreExifOrientation, ColorManagementMode.DoNotColorManage);
        var decoded = data.DetachPixelData();
        CheckCorners("MP4", 160, 96, (x, y) =>
        {
            int offset = (y * 160 + x) * 4;
            return Color.FromRgb(decoded[offset + 2], decoded[offset + 1], decoded[offset]);
        });
        Console.WriteLine(live == null
            ? "PASS four distinct corner colors in the exported Windows MP4 and GIF at 60 fps capture."
            : "PASS live cross-monitor recording: colors on both displays survived Windows MP4 and GIF export.");
    }

    private static async Task CheckStaticFrameEdits(string folder)
    {
        var oneFrame = new RecordingMark(new(AnnotationTool.Privacy, new[] { new Point(), new Point(4, 4) }, new()), 23d / 15, 24d / 15);
        Require(!oneFrame.Active(1 + 7d / 15) && oneFrame.Active(1 + 8d / 15) && !oneFrame.Active(1 + 9d / 15),
            "Trimming a whole second shifted a one-frame annotation on the media clock.");
        // Only one captured JPEG backs every sample. A one-frame mask at 60 FPS
        // must appear between the 10 FPS ticks and clear again on that same JPEG.
        var frames = new RecordingFrames(64, 48);
        var image = BitmapSource.Create(64, 48, 96, 96, PixelFormats.Bgra32, null, Enumerable.Repeat((byte)255, 64 * 48 * 4).ToArray(), 64 * 4);
        frames.Add(TimeSpan.Zero, image);
        frames.Stop();
        await frames.Completion;
        using var preview = new RecordingPreview(frames, TimeSpan.FromSeconds(.3), 60, null);
        RecordingMark[] marks = [
            new(new(AnnotationTool.Privacy, new[] { new Point(20, 12), new Point(40, 32) }, new() { Color = Colors.Black }), 2d / 60, 3d / 60),
            new(new(AnnotationTool.Arrow, new[] { new Point(4, 18), new Point(46, 18) }, new() { Color = Colors.Red, LineWidth = 4 }), .1, .2),
            new(new(AnnotationTool.Text, new[] { new Point(1, 1), new Point(60, 44) }, new() { Color = Colors.Black, FontSize = 28 }, "A"), .2, .3)
        ];
        var layers = RecordingOverlay.Prepare(marks, image, 0, .3, 64, 48, true);
        string path = Path.Combine(folder, "single-frame-60fps.gif");
        typeof(RecordingPreview).GetMethod("SaveGif", Private)!.Invoke(preview, [path, 0d, .3, 10, 64, CancellationToken.None, layers]);
        using var gif = new MagickImageCollection(path);
        gif.Coalesce();
        int tick = 0;
        foreach (var frame in gif)
        {
            using var pixels = frame.GetPixels();
            var center = pixels.GetPixel(28, 23).ToColor()!;
            Require((center.R < 10) == (tick == 3) || tick == 20, "Lost mask boundary on an unchanged source frame.");
            if (tick == 3) Require(frame.AnimationDelay == 2, "One 60 FPS frame should occupy two centiseconds here.");
            if (tick == 10)
            {
                var arrow = pixels.GetPixel(15, 18).ToColor()!;
                Require(arrow.R > 240 && arrow.G < 20, "Vector arrow did not reach the rendered frame.");
            }
            if (tick == 20)
                Require(frame.ToByteArray(MagickFormat.Rgb).Count(b => b < 80) > 40, "Text did not reach the rendered frame.");
            tick += (int)frame.AnimationDelay;
        }
        Require(gif.Count == 5 && tick == 30, "Wrong number or duration of timed edits on a held frame.");
        Console.WriteLine("PASS held source frame, 60 FPS mask at 3–5 cs, arrow, text and exact 30 cs duration at 10 FPS output.");
    }

    private delegate bool EnumWindow(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumThreadWindows(uint thread, EnumWindow callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] private static extern IntPtr GetLastActivePopup(IntPtr window);
    [DllImport("user32.dll")] private static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr window, StringBuilder name, int length);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr window, StringBuilder name, int length);

    private static async Task SaveThroughDialog(Window window, string path, Action start)
    {
        // Drive the standard Windows file picker on a worker while WPF runs its modal loop.
        path = Path.GetFullPath(path).Replace('/', '\\');
        Clipboard.SetText(path);
        var owner = new WindowInteropHelper(window).Handle;
        var thread = GetWindowThreadProcessId(owner, out _);
        var picker = Task.Run(() =>
        {
            var timer = Stopwatch.StartNew();
            IntPtr handle = IntPtr.Zero;
            while (handle == IntPtr.Zero)
            {
                var names = new List<string>();
                bool Inspect(IntPtr hwnd, IntPtr unused)
                {
                    if (!IsWindowVisible(hwnd)) return true;
                    var type = new StringBuilder(140);
                    var title = new StringBuilder(140);
                    GetClassName(hwnd, type, type.Capacity);
                    GetWindowText(hwnd, title, title.Capacity);
                    names.Add(type + "=" + title);
                    if (type.ToString() != "#32770") return true;
                    handle = hwnd;
                    return false;
                }
                Inspect(GetLastActivePopup(owner), IntPtr.Zero);
                if (handle == IntPtr.Zero) EnumThreadWindows(thread, Inspect, IntPtr.Zero);
                Require(timer.Elapsed.TotalSeconds < 20, "Save dialog missing. Open windows: " + string.Join(", ", names));
                if (handle == IntPtr.Zero) Thread.Sleep(70);
            }
            var dialog = AutomationElement.FromHandle(handle);
            try
            {
                var condition = new AndCondition(new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Edit),
                    new PropertyCondition(AutomationElement.AutomationIdProperty, "1001"));
                AutomationElement? edit;
                while ((edit = dialog.FindFirst(TreeScope.Descendants, condition)) == null)
                {
                    Require(timer.Elapsed.TotalSeconds < 25, "Save dialog did not show its filename control.");
                    Thread.Sleep(70);
                }
                SetForegroundWindow(handle);
                edit.SetFocus();
                var value = (ValuePattern)edit.GetCurrentPattern(ValuePattern.Pattern);
                void Key(byte key, bool down) => keybd_event(key, 0, down ? 0u : 2u, UIntPtr.Zero);
                Key(0x11, true); // Ctrl+A, Ctrl+V into the shell filename field.
                Key(0x41, true); Key(0x41, false);
                Key(0x56, true); Key(0x56, false);
                Key(0x11, false);
                for (int i = 0; value.Current.Value != path; i++)
                {
                    Require(i < 40, "Native picker filename after paste: " + value.Current.Value);
                    Thread.Sleep(50);
                }
                Key(0x0D, true); Key(0x0D, false);
                for (int attempt = 0; IsWindowVisible(handle); attempt++)
                {
                    if (attempt > 50)
                    {
                        var popup = AutomationElement.FromHandle(GetLastActivePopup(handle));
                        var labels = popup.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Text))
                            .Cast<AutomationElement>().Select(e => e.Current.Name);
                        throw new InvalidOperationException("File picker stayed open after Save: " + string.Join(" | ", labels));
                    }
                    Thread.Sleep(100);
                }
                Console.WriteLine("Native picker accepted " + path);
            }
            catch
            {
                if (dialog.TryGetCurrentPattern(WindowPattern.Pattern, out var windowPattern)) ((WindowPattern)windowPattern).Close();
                throw;
            }
        });
        _ = window.Dispatcher.InvokeAsync(start);
        await picker;
        await Until(() =>
        {
            var status = Descendants<TextBlock>(window).FirstOrDefault(t => t.Text.StartsWith("导出失败"));
            Require(status == null, status?.Text ?? "");
            return File.Exists(path) && new FileInfo(path).Length > 0;
        }, "save " + Path.GetFileName(path), 40);
    }
}
