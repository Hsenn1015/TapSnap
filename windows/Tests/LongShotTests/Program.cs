using System;
using System.Drawing;
using TapSnap.Windows;

const int viewHeight = 145;
const int viewWidth = 174;
const int firstShift = 49;
const int lastShift = 101;
const int width = 260;
const int height = 191;
var body = new Rectangle(32, 18, viewWidth, viewHeight);
var page = new byte[viewWidth * (viewHeight + lastShift) * 4];
new Random(2134).NextBytes(page);
for (int i = 3; i < page.Length; i += 4)
    page[i] = 255;

TestFixedRegions(new Rectangle(0, body.Top, body.Width, body.Height));
TestFixedRegions(body);
TestFixedRegions(new Rectangle(width - body.Width, body.Top, body.Width, body.Height));
TestRejectedFrames();
TestFloatingButton();
TestRepeatingRows();
TestHorizontalCapture(false);
TestHorizontalCapture(true);
TestCrossDisplayGeometry();
Console.WriteLine("Long screenshot pixel checks passed.");

void TestCrossDisplayGeometry()
{
    var left = new Rectangle(-1920, -250, 1920, 1080);
    var right = new Rectangle(0, 0, 2560, 1440);
    var leftWork = new Rectangle(left.X, left.Y, left.Width, left.Height - 40);
    var rightWork = new Rectangle(right.X, right.Y, right.Width, right.Height - 72);
    var displays = new[] { (leftWork, 1d), (rightWork, 1.5d) };
    var selection = new Rectangle(-600, -180, 1500, 620);
    var viewport = LongShotDisplayLayout.Viewport(selection, new Point(630, 360), new Point(-240, 45));
    Require(viewport == new Rectangle(360, 225, 870, 315), "Viewport must use physical desktop pixels across the seam.");
    Require(LongShotDisplayLayout.Viewport(selection, new Point(-9999, -9999), new Point(9999, 9999))
            == new Rectangle(Point.Empty, selection.Size), "Viewport limits must include both displays.");
    var gapSelection = new Rectangle(-160, -200, 600, 270);
    var center = LongShotDisplayLayout.VisibleCenter(gapSelection, new[] { left, right });
    Require(gapSelection.Contains(center) && left.Contains(center), "Automatic target landed in a desktop gap.");

    var panel = LongShotDisplayLayout.PlacePanel(selection, displays, 360, 500, 320);
    Require((leftWork.Contains(panel) || rightWork.Contains(panel)) && !panel.IntersectsWith(selection),
        "Cross-display controls must be entirely reachable outside the selection.");
    var mostlyRight = new Rectangle(-35, 35, 1600, 1000);
    var largePanel = LongShotDisplayLayout.PlacePanel(mostlyRight, displays, 360, 500, 320);
    Require(rightWork.Contains(largePanel) && largePanel.Size == new Size(540, 750),
        "Size the panel using its destination monitor's 150% DPI.");
    var fullLeft = LongShotDisplayLayout.PlacePanel(left, displays, 360, 500, 320);
    Require(rightWork.Contains(fullLeft) && fullLeft.Size == new Size(540, 750),
        "When one display is full, put controls completely on the other monitor.");
}

void TestFixedRegions(Rectangle viewport)
{
    var first = Capture(viewport, 0);
    var stitcher = new ScrollStitcher(first);
    stitcher.SetViewport(viewport);
    Require(stitcher.Append(first) == ScrollAppendStatus.Unchanged, "A static frame changed the output.");
    Require(stitcher.Append(Capture(viewport, firstShift)) == ScrollAppendStatus.Added, "First scroll did not match.");
    Require(stitcher.Append(Capture(viewport, lastShift)) == ScrollAppendStatus.Added, "Second scroll did not match.");

    var actual = stitcher.Render();
    Require(actual.Width == width, "Output width changed.");
    Require(actual.Height == height + lastShift, "Output height changed by the wrong number of rows.");
    for (int y = 0; y < actual.Height; y++)
        for (int x = 0; x < width; x++)
        {
            byte expected = y < viewport.Top ? (byte)48
                : y >= viewport.Bottom + lastShift ? (byte)210
                : x >= viewport.Left && x < viewport.Right ? page[((y - viewport.Top) * viewWidth + x - viewport.Left) * 4]
                : y < viewport.Bottom ? (byte)93 : (byte)255;
            Require(actual.Pixels[(y * width + x) * 4] == expected, $"Unexpected pixel at {x}, {y}.");
        }
    try
    {
        stitcher.SetViewport(new Rectangle(0, 0, width, height));
        throw new Exception("A viewport change was accepted after stitching began.");
    }
    catch (InvalidOperationException)
    {
    }
}

void TestRejectedFrames()
{
    var stitcher = new ScrollStitcher(Capture(body, 0));
    stitcher.SetViewport(body);
    Require(stitcher.Append(Capture(body, firstShift)) == ScrollAppendStatus.Added, "Scroll did not match.");
    Require(stitcher.Append(Capture(body, 0)) == ScrollAppendStatus.Reversed, "Reverse scroll was accepted.");
    var unrelated = Capture(body, firstShift);
    new Random(193).NextBytes(unrelated.Pixels);
    Require(stitcher.Append(unrelated) == ScrollAppendStatus.Mismatch, "An unrelated frame was accepted.");
    Require(stitcher.Append(Capture(body, lastShift)) == ScrollAppendStatus.Added, "A rejected frame changed the matching reference.");
}

void TestFloatingButton()
{
    var viewport = new Rectangle(0, 0, viewWidth, viewHeight);
    const int windowShift = 36;
    const int overlayTop = 117;
    const int overlayHeight = 10;
    var stitcher = new ScrollStitcher(View(0));
    Require(stitcher.Append(View(windowShift)) == ScrollAppendStatus.Added, "A small fixed button broke matching.");

    var result = stitcher.Render();
    Require(result.Height == viewHeight + windowShift, "Fixed button changed the measured displacement.");
    for (int y = overlayTop; y < overlayTop + overlayHeight; y++)
        for (int x = viewWidth - 19; x < viewWidth - 4; x++)
            Require(result.Pixels[(y * viewWidth + x) * 4] == page[(y * viewWidth + x) * 4],
                "The newer frame should recover content from underneath the first button.");

    ScrollFrame View(int offset)
    {
        var frame = Capture(viewport, offset).Crop(viewport);
        for (int y = overlayTop; y < overlayTop + overlayHeight; y++)
            for (int x = viewWidth - 19; x < viewWidth - 4; x++)
                frame.Pixels.AsSpan((y * viewWidth + x) * 4, 3).Fill(6);
        return frame;
    }
}

void TestRepeatingRows()
{
    const int w = 960, h = 157, period = 16;
    byte[] pattern = new byte[w * period];
    new Random(711).NextBytes(pattern);

    ScrollFrame View(int offset, bool includeRowNumber)
    {
        var frame = new ScrollFrame(w, h, new byte[w * h * 4]);
        for (int y = 0; y < h; y++)
        {
            for (int x = 0; x < w; x++)
            {
                byte value = pattern[(y + offset) % period * w + x];
                var pixel = frame.Pixels.AsSpan((y * w + x) * 4, 4);
                // Narrow row numbers sit between the columns sampled by the matcher.
                pixel[..3].Fill(x == 15 && includeRowNumber ? (byte)(y + offset) : value);
                pixel[3] = 255;
            }
        }
        return frame;
    }

    foreach (int displacement in new[] { 11, period })
    {
        var stitcher = new ScrollStitcher(View(0, true));
        var next = View(displacement, true);
        Require(stitcher.Append(next) == ScrollAppendStatus.Added, "Distinct row numbers were lost in repeated content.");
        var output = stitcher.Render();
        Require(output.Height == h + displacement && output.Pixels.AsSpan(displacement * w * 4).SequenceEqual(next.Pixels),
            "Ambiguous list rows produced a duplicate or a hole.");
        Require(stitcher.Append(View(0, true)) == ScrollAppendStatus.Reversed, "Reverse motion in a repeated list was stitched.");
    }
    var horizontal = new ScrollStitcher(View(0, true).Transpose(), horizontal: true);
    Require(horizontal.Append(View(period, true).Transpose()) == ScrollAppendStatus.Added,
        "A full repeat period should still match the unique column labels.");
    var expectedWide = View(period, true).Transpose();
    var wide = horizontal.Render();
    Require(wide.Width == h + period && wide.Height == w &&
        wide.Crop(new Rectangle(period, 0, h, w)).Pixels.AsSpan().SequenceEqual(expectedWide.Pixels),
        "Repeated columns were duplicated or skipped.");
    var preview = horizontal.Preview();
    Require(preview.Height == 880 && preview.Width < wide.Width, "The horizontal preview must downsample across the capture axis.");
    for (int y = 0; y < preview.Height; y++)
        for (int x = 0; x < preview.Width; x++)
        {
            int originalX = x * wide.Width / preview.Width;
            int originalY = y * wide.Height / preview.Height;
            Require(preview.Pixels.AsSpan(y * preview.Stride + x * 4, 4).SequenceEqual(
                wide.Pixels.AsSpan(originalY * wide.Stride + originalX * 4, 4)), "Scaled preview lost its native orientation.");
        }
    var identicalColumns = new ScrollStitcher(View(0, false).Transpose(), horizontal: true);
    Require(identicalColumns.Append(View(11, false).Transpose()) == ScrollAppendStatus.Mismatch,
        "Ambiguous column offsets must not change the output.");
    var identicalRows = new ScrollStitcher(View(0, false));
    Require(identicalRows.Append(View(11, false)) == ScrollAppendStatus.Mismatch,
        "A scroll with multiple equally valid alignments should leave the result untouched.");
}

// Use original screen coordinates throughout, including off-center scrollable cells and frozen columns.
void TestHorizontalCapture(bool pickViewport)
{
    const int w = 215, h = 116, last = 101, left = 17, right = 12;
    int top = pickViewport ? 8 : 0, bottom = pickViewport ? 15 : 0;
    var view = Rectangle.FromLTRB(left, top, w - right, h - bottom);
    byte[] sheet = new byte[(view.Width + last) * view.Height * 4];
    new Random(5431).NextBytes(sheet);
    var sheetFrame = new ScrollFrame(view.Width + last, view.Height, sheet);

    ScrollFrame CaptureAt(int offset)
    {
        var frame = new ScrollFrame(w, h, new byte[w * h * 4]);
        for (int y = 0; y < h; y++)
            for (int x = 0; x < w; x++)
            {
                var dest = frame.Pixels.AsSpan(y * frame.Stride + x * 4, 4);
                if (view.Contains(x, y))
                    sheet.AsSpan((y - top) * sheetFrame.Stride + (x - left + offset) * 4, 4).CopyTo(dest);
                else
                    dest.Fill(x < left ? (byte)113 : x >= view.Right ? (byte)39 : (byte)82);
            }
        return frame;
    }

    var original = CaptureAt(0);
    var stitcher = new ScrollStitcher(original, horizontal: true);
    if (pickViewport) stitcher.SetViewport(view);
    Require(stitcher.FirstFrame == original && stitcher.Render() == original, "First horizontal capture must stay upright.");
    Require(stitcher.Append(CaptureAt(43)) == ScrollAppendStatus.Added, "First rightward scroll did not match.");
    Require(stitcher.Append(CaptureAt(43)) == ScrollAppendStatus.Unchanged, "A repeated frame added columns.");
    Require(stitcher.Append(CaptureAt(0)) == ScrollAppendStatus.Reversed, "Leftward scroll was accepted.");
    Require(stitcher.Append(CaptureAt(last)) == ScrollAppendStatus.Added, "Could not resume rightward scrolling.");
    var wide = stitcher.Render();
    Require(wide.Width == w + last && wide.Height == h, "Wrong dimensions for horizontal output.");
    Require(stitcher.Preview().Pixels.AsSpan().SequenceEqual(wide.Pixels), "Preview must show the upright image.");
    for (int y = 0; y < h; y++)
        for (int x = 0; x < wide.Width; x++)
        {
            var pixel = wide.Pixels.AsSpan(y * wide.Stride + x * 4, 4);
            if (y >= top && y < view.Bottom && x >= left && x < view.Right + last)
                Require(pixel.SequenceEqual(sheet.AsSpan((y - top) * sheetFrame.Stride + (x - left) * 4, 4)),
                    $"Incorrect or repeated cell at {x}, {y}.");
            else
            {
                byte fixedValue = x < left ? (byte)113 : x >= view.Right + last ? (byte)39
                    : x < view.Right ? (byte)82 : (byte)255;
                Require(pixel.IndexOfAnyExcept(fixedValue) < 0, $"Duplicated or shifted fixed column at {x}, {y}.");
            }
        }
}

ScrollFrame Capture(Rectangle viewport, int offset)
{
    var frame = new ScrollFrame(width, height, new byte[width * height * 4]);
    for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            var pixel = frame.Pixels.AsSpan((y * width + x) * 4, 4);
            if (viewport.Contains(x, y))
                page.AsSpan(((offset + y - viewport.Top) * viewWidth + x - viewport.Left) * 4, 4).CopyTo(pixel);
            else
            {
                byte value = y < viewport.Top ? (byte)48 : y >= viewport.Bottom ? (byte)(109 + offset) : (byte)(93 + offset);
                pixel[..3].Fill(value);
                pixel[3] = 255;
            }
        }
    return frame;
}

static void Require(bool condition, string message)
{
    if (!condition)
        throw new Exception(message);
}
