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
}
