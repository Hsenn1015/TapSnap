using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using Forms = System.Windows.Forms;

namespace TapSnap.Windows;

internal sealed class SnapTrayMenu : Forms.ToolStripProfessionalRenderer
{
    private const int DwmUseImmersiveDarkMode = 20;
    private const int DwmWindowCornerPreference = 33;
    private const int DwmBorderColor = 34;
    private const int DwmRound = 2;

    private static readonly SnapTrayMenu SharedRenderer = new();
    private static readonly Font MenuFont = CreateMenuFont();

    private SnapTrayMenu() : base(new SnapTrayColorTable()) => RoundedEdges = false;

    public static void Style(Forms.ContextMenuStrip menu) => StyleDropDown(menu);

    public static void SetIcon(Forms.ToolStripMenuItem item, string iconKey) => item.Tag = iconKey;

    private static void StyleDropDown(Forms.ToolStripDropDownMenu dropDown)
    {
        dropDown.Renderer = SharedRenderer;
        dropDown.Font = MenuFont;
        dropDown.ShowImageMargin = true;
        dropDown.ShowCheckMargin = false;
        dropDown.ImageScalingSize = new Size(16, 16);
        dropDown.Padding = new Forms.Padding(4, 5, 4, 5);

        void ApplyChrome()
        {
            dropDown.BackColor = PanelColor;
            dropDown.ForeColor = ForegroundColor;
            if (dropDown.IsHandleCreated) ApplyDwmChrome(dropDown.Handle);
        }

        dropDown.HandleCreated += (_, _) => ApplyChrome();
        dropDown.Opening += (_, _) => ApplyChrome();

        foreach (Forms.ToolStripItem item in dropDown.Items)
        {
            if (item is Forms.ToolStripMenuItem menuItem && menuItem.HasDropDownItems &&
                menuItem.DropDown is Forms.ToolStripDropDownMenu subMenu)
            {
                StyleDropDown(subMenu);
            }
        }
    }

    private static Font CreateMenuFont()
    {
        try
        {
            string family = SystemFonts.MessageBoxFont?.FontFamily.Name ?? "Segoe UI";
            return new Font(family, 9.5f, FontStyle.Regular, GraphicsUnit.Point);
        }
        catch
        {
            return new Font("Segoe UI", 9.5f, FontStyle.Regular, GraphicsUnit.Point);
        }
    }

    private static bool Dark => SnapTheme.IsDark;
    private static Color PanelColor => Dark ? Color.FromArgb(30, 32, 38) : Color.FromArgb(255, 255, 255);
    private static Color BorderColor => Dark ? Color.FromArgb(56, 60, 70) : Color.FromArgb(224, 228, 235);
    private static Color HoverColor => Dark ? Color.FromArgb(46, 50, 60) : Color.FromArgb(238, 242, 248);
    private static Color ForegroundColor => Dark ? Color.FromArgb(245, 246, 250) : Color.FromArgb(22, 26, 34);
    private static Color MutedColor => Dark ? Color.FromArgb(148, 155, 168) : Color.FromArgb(116, 124, 138);
    private static Color DisabledColor => Dark ? Color.FromArgb(104, 110, 122) : Color.FromArgb(166, 172, 182);
    private static Color SeparatorColor => Dark ? Color.FromArgb(48, 52, 62) : Color.FromArgb(232, 236, 242);
    private static Color AccentColor => Dark ? Color.FromArgb(10, 132, 255) : Color.FromArgb(0, 122, 255);
    private static Color DangerColor => Dark ? Color.FromArgb(255, 105, 97) : Color.FromArgb(215, 58, 73);

    protected override void OnRenderToolStripBackground(Forms.ToolStripRenderEventArgs e)
    {
        using var fill = new SolidBrush(PanelColor);
        e.Graphics.FillRectangle(fill, e.AffectedBounds);
    }

    protected override void OnRenderImageMargin(Forms.ToolStripRenderEventArgs e)
    {
        // Keep a clean uniform surface matching macOS / Windows 11 menus.
    }

    protected override void OnRenderToolStripBorder(Forms.ToolStripRenderEventArgs e)
    {
        var rect = new Rectangle(0, 0, e.ToolStrip.Width - 1, e.ToolStrip.Height - 1);
        using var pen = new Pen(BorderColor, 1f);
        e.Graphics.DrawRectangle(pen, rect);
    }

    protected override void OnRenderMenuItemBackground(Forms.ToolStripItemRenderEventArgs e)
    {
        if (e.Item is not { } current) return;
        var g = e.Graphics;
        float scale = Math.Max(1f, g.DpiX / 96f);
        var state = g.Save();
        g.SmoothingMode = SmoothingMode.AntiAlias;

        if (current.Selected && current.Enabled)
        {
            float padX = 4f * scale;
            float padY = 1f * scale;
            var pill = new RectangleF(padX, padY, Math.Max(1f, current.Width - padX * 2f), Math.Max(1f, current.Height - padY * 2f));
            using var path = RoundedRect(pill, 6f * scale);
            using var fill = new SolidBrush(HoverColor);
            g.FillPath(fill, path);
        }

        if (current is Forms.ToolStripMenuItem item)
        {
            float iconSize = 14f * scale;
            float x = 10f * scale;
            float y = (current.Height - iconSize) / 2f;
            var box = new RectangleF(x, y, iconSize, iconSize);

            if (item.Checked)
            {
                DrawGlyph(g, "check", box, item.Enabled ? AccentColor : DisabledColor, scale);
            }
            else if (item.Tag is string iconKey && iconKey.Length > 0)
            {
                Color tint = !item.Enabled
                    ? DisabledColor
                    : iconKey == "power" && item.Selected
                        ? DangerColor
                        : item.Selected ? ForegroundColor : MutedColor;
                DrawGlyph(g, iconKey, box, tint, scale);
            }
        }

        g.Restore(state);
    }

    protected override void OnRenderItemCheck(Forms.ToolStripItemImageRenderEventArgs e)
    {
        // Drawn directly with crisp vector anti-aliasing in OnRenderMenuItemBackground.
    }

    protected override void OnRenderItemText(Forms.ToolStripItemTextRenderEventArgs e)
    {
        if (e.Item is { } current)
        {
            bool isShortcut = current is Forms.ToolStripMenuItem mi &&
                              !string.IsNullOrEmpty(mi.ShortcutKeyDisplayString) &&
                              string.Equals(e.Text, mi.ShortcutKeyDisplayString, StringComparison.Ordinal);

            if (!current.Enabled)
                e.TextColor = DisabledColor;
            else if (isShortcut)
                e.TextColor = MutedColor;
            else if (current.Tag is string key && key == "power" && current.Selected)
                e.TextColor = DangerColor;
            else
                e.TextColor = ForegroundColor;
        }

        base.OnRenderItemText(e);
    }

    protected override void OnRenderArrow(Forms.ToolStripArrowRenderEventArgs e)
    {
        var g = e.Graphics;
        float scale = Math.Max(1f, g.DpiX / 96f);
        var state = g.Save();
        g.SmoothingMode = SmoothingMode.AntiAlias;
        Color color = e.Item?.Enabled == false ? DisabledColor : (e.Item?.Selected == true ? ForegroundColor : MutedColor);
        float cx = e.ArrowRectangle.Left + e.ArrowRectangle.Width / 2f;
        float cy = e.ArrowRectangle.Top + e.ArrowRectangle.Height / 2f;
        float halfW = 2.2f * scale;
        float halfH = 4.0f * scale;
        using var pen = new Pen(color, 1.4f * scale)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
            LineJoin = LineJoin.Round
        };
        g.DrawLines(pen, [new PointF(cx - halfW, cy - halfH), new PointF(cx + halfW, cy), new PointF(cx - halfW, cy + halfH)]);
        g.Restore(state);
    }

    protected override void OnRenderSeparator(Forms.ToolStripSeparatorRenderEventArgs e)
    {
        if (e.Item is not { } current) return;
        float scale = Math.Max(1f, e.Graphics.DpiX / 96f);
        float inset = 10f * scale;
        float y = current.Height / 2f;
        using var pen = new Pen(SeparatorColor, 1f);
        e.Graphics.DrawLine(pen, inset, y, Math.Max(inset, current.Width - inset), y);
    }

    private static GraphicsPath RoundedRect(RectangleF bounds, float radius)
    {
        float d = Math.Min(radius * 2f, Math.Min(bounds.Width, bounds.Height));
        var path = new GraphicsPath();
        path.AddArc(bounds.Left, bounds.Top, d, d, 180, 90);
        path.AddArc(bounds.Right - d, bounds.Top, d, d, 270, 90);
        path.AddArc(bounds.Right - d, bounds.Bottom - d, d, d, 0, 90);
        path.AddArc(bounds.Left, bounds.Bottom - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    private static void DrawGlyph(Graphics g, string key, RectangleF box, Color color, float scale)
    {
        PointF P(float u, float v) => new(box.Left + u / 16f * box.Width, box.Top + v / 16f * box.Height);
        RectangleF R(float u, float v, float w, float h) => new(
            box.Left + u / 16f * box.Width, box.Top + v / 16f * box.Height,
            w / 16f * box.Width, h / 16f * box.Height);

        using var pen = new Pen(color, 1.35f * scale)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
            LineJoin = LineJoin.Round
        };
        using var fill = new SolidBrush(color);

        void Corner(float x, float y, float dx, float dy) =>
            g.DrawLines(pen, [P(x, y + dy), P(x, y), P(x + dx, y)]);

        void Rect(float u, float v, float w, float h)
        {
            var r = R(u, v, w, h);
            g.DrawRectangle(pen, r.X, r.Y, r.Width, r.Height);
        }

        switch (key)
        {
            case "check":
                g.DrawLines(pen, [P(2.5f, 8.5f), P(6.2f, 12.2f), P(13.5f, 4.2f)]);
                break;

            case "capture":
                Corner(2, 2, 3.2f, 3.2f);
                Corner(14, 2, -3.2f, 3.2f);
                Corner(2, 14, 3.2f, -3.2f);
                Corner(14, 14, -3.2f, -3.2f);
                g.DrawEllipse(pen, R(5.4f, 5.4f, 5.2f, 5.2f));
                break;

            case "pin":
                g.DrawLine(pen, P(5, 2.5f), P(11, 2.5f));
                g.DrawLines(pen, [P(6, 2.5f), P(6, 7), P(4, 10), P(12, 10), P(10, 7), P(10, 2.5f)]);
                g.DrawLine(pen, P(8, 10), P(8, 14.5f));
                break;

            case "longShot":
                g.DrawLine(pen, P(8, 2), P(8, 14));
                g.DrawLines(pen, [P(4.5f, 5.5f), P(8, 2), P(11.5f, 5.5f)]);
                g.DrawLines(pen, [P(4.5f, 10.5f), P(8, 14), P(11.5f, 10.5f)]);
                break;

            case "record":
                g.DrawEllipse(pen, R(2, 2, 12, 12));
                g.FillEllipse(fill, R(5.5f, 5.5f, 5, 5));
                break;

            case "moreCircle":
                g.DrawEllipse(pen, R(2, 2, 12, 12));
                g.FillEllipse(fill, R(4.5f, 7.2f, 1.6f, 1.6f));
                g.FillEllipse(fill, R(7.2f, 7.2f, 1.6f, 1.6f));
                g.FillEllipse(fill, R(9.9f, 7.2f, 1.6f, 1.6f));
                break;

            case "more":
                g.FillEllipse(fill, R(2.6f, 7.0f, 2.0f, 2.0f));
                g.FillEllipse(fill, R(7.0f, 7.0f, 2.0f, 2.0f));
                g.FillEllipse(fill, R(11.4f, 7.0f, 2.0f, 2.0f));
                break;

            case "bolt":
                g.DrawLines(pen, [P(9.2f, 1.8f), P(4.2f, 8.6f), P(8.2f, 8.6f), P(6.8f, 14.2f), P(11.8f, 7.4f), P(7.8f, 7.4f), P(9.2f, 1.8f)]);
                break;

            case "repeat":
                g.DrawArc(pen, R(2.5f, 2.5f, 11, 11), -125, 295);
                g.DrawLines(pen, [P(2.5f, 3.2f), P(2.5f, 6.8f), P(6.1f, 6.8f)]);
                break;

            case "window":
                Rect(2, 3, 12, 10);
                g.DrawLine(pen, P(2, 6), P(14, 6));
                break;

            case "fullscreen":
                Rect(2, 3, 12, 10);
                Corner(4.5f, 5.2f, 2.2f, 2.2f);
                Corner(11.5f, 10.8f, -2.2f, -2.2f);
                break;

            case "privacy":
            case "eyeSlash":
                g.DrawArc(pen, R(2, 4.5f, 12, 7), 180, 180);
                g.DrawArc(pen, R(2, 4.5f, 12, 7), 0, 180);
                g.DrawLine(pen, P(3, 13), P(13, 3));
                break;

            case "timer":
                g.DrawEllipse(pen, R(2.5f, 3.5f, 11, 11));
                g.DrawLine(pen, P(6.5f, 1.5f), P(9.5f, 1.5f));
                g.DrawLine(pen, P(8, 9), P(8, 6));
                g.DrawLine(pen, P(8, 9), P(10.5f, 10.2f));
                break;

            case "sliders":
                g.DrawLine(pen, P(2, 4.5f), P(14, 4.5f));
                g.DrawLine(pen, P(2, 8), P(14, 8));
                g.DrawLine(pen, P(2, 11.5f), P(14, 11.5f));
                g.FillEllipse(fill, R(4.5f, 3.2f, 2.6f, 2.6f));
                g.FillEllipse(fill, R(9.5f, 6.7f, 2.6f, 2.6f));
                g.FillEllipse(fill, R(6.0f, 10.2f, 2.6f, 2.6f));
                break;

            case "pencil":
                g.DrawLines(pen, [P(3, 13), P(4.2f, 9.6f), P(11.2f, 2.6f), P(13.4f, 4.8f), P(6.4f, 11.8f), P(3, 13)]);
                break;

            case "clipboardDoc":
                Rect(3.2f, 3.2f, 9.6f, 11);
                Rect(5.8f, 1.8f, 4.4f, 2.6f);
                g.DrawLine(pen, P(5.6f, 7.8f), P(10.4f, 7.8f));
                g.DrawLine(pen, P(5.6f, 10.6f), P(9.2f, 10.6f));
                break;

            case "photo":
                Rect(2, 3, 12, 10);
                g.DrawLines(pen, [P(2.5f, 11.5f), P(6.2f, 7.8f), P(9.2f, 10.5f), P(11.4f, 8.6f), P(13.5f, 11.5f)]);
                g.FillEllipse(fill, R(10, 5, 1.8f, 1.8f));
                break;

            case "film":
                Rect(2, 3, 12, 10);
                g.DrawLine(pen, P(5, 3), P(5, 13));
                g.DrawLine(pen, P(11, 3), P(11, 13));
                g.DrawLine(pen, P(2, 8), P(14, 8));
                break;

            case "ocr":
                Corner(2, 2, 3, 3);
                Corner(14, 2, -3, 3);
                Corner(2, 14, 3, -3);
                Corner(14, 14, -3, -3);
                g.DrawLine(pen, P(5, 6), P(11, 6));
                g.DrawLine(pen, P(5, 8.5f), P(11, 8.5f));
                g.DrawLine(pen, P(5, 11), P(9, 11));
                break;

            case "quickOcr":
                Rect(3.2f, 2, 9.6f, 12);
                g.DrawLine(pen, P(5.5f, 5.5f), P(10.5f, 5.5f));
                g.DrawLine(pen, P(5.5f, 8.2f), P(10.5f, 8.2f));
                g.DrawLine(pen, P(5.5f, 10.9f), P(8.5f, 10.9f));
                break;

            case "ocrFull":
                Rect(2, 2.5f, 12, 11);
                g.DrawLine(pen, P(4.8f, 6), P(11.2f, 6));
                g.DrawLine(pen, P(4.8f, 8.5f), P(11.2f, 8.5f));
                g.DrawLine(pen, P(4.8f, 11), P(8.8f, 11));
                break;

            case "quickTranslate":
                g.DrawEllipse(pen, R(2.2f, 2.2f, 8.4f, 8.4f));
                g.DrawLine(pen, P(9.6f, 9.6f), P(13.8f, 13.8f));
                g.DrawLine(pen, P(6.4f, 4.4f), P(6.4f, 8.4f));
                g.DrawLine(pen, P(4.4f, 6.4f), P(8.4f, 6.4f));
                break;

            case "translate":
                Rect(2, 2.8f, 12, 8.4f);
                g.DrawLines(pen, [P(5, 11.2f), P(5, 14), P(8.2f, 11.2f)]);
                g.DrawLine(pen, P(5, 5.6f), P(11, 5.6f));
                g.DrawLine(pen, P(8, 4.4f), P(8, 9.2f));
                break;

            case "sparkles":
                g.DrawLines(pen, [P(8, 2), P(9.4f, 6.6f), P(14, 8), P(9.4f, 9.4f), P(8, 14), P(6.6f, 9.4f), P(2, 8), P(6.6f, 6.6f), P(8, 2)]);
                break;

            case "table":
                Rect(2, 3, 12, 10);
                g.DrawLine(pen, P(2, 6.5f), P(14, 6.5f));
                g.DrawLine(pen, P(2, 9.8f), P(14, 9.8f));
                g.DrawLine(pen, P(6.2f, 3), P(6.2f, 13));
                g.DrawLine(pen, P(10.2f, 3), P(10.2f, 13));
                break;

            case "formula":
                g.DrawLines(pen, [P(2, 9), P(4, 13), P(6.8f, 3.5f), P(14, 3.5f)]);
                g.DrawLine(pen, P(8.5f, 7.5f), P(12.5f, 12));
                g.DrawLine(pen, P(12.5f, 7.5f), P(8.5f, 12));
                break;

            case "barcode":
                g.DrawLine(pen, P(2.5f, 3.5f), P(2.5f, 12.5f));
                g.DrawLine(pen, P(5.2f, 3.5f), P(5.2f, 12.5f));
                g.DrawLine(pen, P(8.2f, 3.5f), P(8.2f, 12.5f));
                g.DrawLine(pen, P(10.8f, 3.5f), P(10.8f, 12.5f));
                g.DrawLine(pen, P(13.5f, 3.5f), P(13.5f, 12.5f));
                break;

            case "paperclip":
                g.DrawLines(pen, [P(10.5f, 5), P(6, 9.5f)]);
                g.DrawArc(pen, R(4.5f, 2.5f, 6.5f, 11), 210, 300);
                break;

            case "layers":
                Rect(2.2f, 2.2f, 8.2f, 8.2f);
                g.DrawLines(pen, [P(10.4f, 5.6f), P(13.8f, 5.6f), P(13.8f, 13.8f), P(5.6f, 13.8f), P(5.6f, 10.4f)]);
                break;

            case "restore":
                g.DrawLines(pen, [P(6, 3.5f), P(2.5f, 6.8f), P(6, 10.1f)]);
                g.DrawLine(pen, P(2.8f, 6.8f), P(10, 6.8f));
                g.DrawArc(pen, R(7.5f, 6.8f, 6, 6), -90, 180);
                g.DrawLine(pen, P(10.5f, 12.8f), P(6, 12.8f));
                break;

            case "folder":
                g.DrawLines(pen, [P(2, 4), P(6.5f, 4), P(8, 5.6f), P(14, 5.6f), P(14, 12.8f), P(2, 12.8f), P(2, 4)]);
                break;

            case "history":
                g.DrawArc(pen, R(2.2f, 2.2f, 11.6f, 11.6f), -130, 305);
                g.DrawLines(pen, [P(2.4f, 3.2f), P(2.4f, 6.5f), P(5.7f, 6.5f)]);
                g.DrawLine(pen, P(8, 5.2f), P(8, 8.4f));
                g.DrawLine(pen, P(8, 8.4f), P(10.6f, 9.8f));
                break;

            case "settings":
                g.DrawEllipse(pen, R(5.4f, 5.4f, 5.2f, 5.2f));
                for (int i = 0; i < 8; i++)
                {
                    double a = i * Math.PI / 4.0;
                    float x1 = 8f + (float)(Math.Cos(a) * 4.4);
                    float y1 = 8f + (float)(Math.Sin(a) * 4.4);
                    float x2 = 8f + (float)(Math.Cos(a) * 6.4);
                    float y2 = 8f + (float)(Math.Sin(a) * 6.4);
                    g.DrawLine(pen, P(x1, y1), P(x2, y2));
                }
                break;

            case "dock":
                Rect(2, 3, 12, 10);
                g.DrawLine(pen, P(4.5f, 10.5f), P(11.5f, 10.5f));
                break;

            case "ball":
                g.DrawEllipse(pen, R(2.2f, 2.2f, 11.6f, 11.6f));
                Corner(5.2f, 5.2f, 2.0f, 2.0f);
                Corner(10.8f, 10.8f, -2.0f, -2.0f);
                break;

            case "demo":
                Rect(2, 4.2f, 8.5f, 7.6f);
                g.DrawLines(pen, [P(10.5f, 6.8f), P(14, 4.8f), P(14, 11.2f), P(10.5f, 9.2f)]);
                break;

            case "autostart":
                g.DrawEllipse(pen, R(2, 2, 12, 12));
                g.DrawArc(pen, R(4.6f, 4.8f, 6.8f, 6.8f), -45, 270);
                g.DrawLine(pen, P(8, 3.8f), P(8, 7.8f));
                break;

            case "shieldCheck":
                g.DrawLines(pen, [P(8, 1.8f), P(13.5f, 3.8f), P(13.5f, 8.2f), P(8, 14.2f), P(2.5f, 8.2f), P(2.5f, 3.8f), P(8, 1.8f)]);
                g.DrawLines(pen, [P(5.6f, 8.0f), P(7.4f, 9.8f), P(10.6f, 6.2f)]);
                break;

            case "book":
                Rect(2.5f, 2.5f, 11, 11);
                g.DrawLine(pen, P(8, 2.5f), P(8, 13.5f));
                break;

            case "info":
                g.DrawEllipse(pen, R(2, 2, 12, 12));
                g.DrawLine(pen, P(8, 7.2f), P(8, 11.2f));
                g.FillEllipse(fill, R(7.2f, 4.4f, 1.6f, 1.6f));
                break;

            case "update":
                g.DrawEllipse(pen, R(2, 2, 12, 12));
                g.DrawLine(pen, P(8, 5), P(8, 11));
                g.DrawLines(pen, [P(5.2f, 8.4f), P(8, 11.2f), P(10.8f, 8.4f)]);
                break;

            case "power":
                g.DrawArc(pen, R(2.8f, 3.2f, 10.4f, 10.4f), -50, 280);
                g.DrawLine(pen, P(8, 2), P(8, 7.8f));
                break;
        }
    }

    private static void ApplyDwmChrome(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return;
        int dark = Dark ? 1 : 0;
        int round = DwmRound;
        int border = ColorRef(BorderColor);
        _ = DwmSetWindowAttribute(hwnd, DwmUseImmersiveDarkMode, ref dark, sizeof(int));
        _ = DwmSetWindowAttribute(hwnd, DwmWindowCornerPreference, ref round, sizeof(int));
        _ = DwmSetWindowAttribute(hwnd, DwmBorderColor, ref border, sizeof(int));
    }

    private static int ColorRef(Color color) => color.R | (color.G << 8) | (color.B << 16);

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr window, int attribute, ref int value, int size);

    private sealed class SnapTrayColorTable : Forms.ProfessionalColorTable
    {
        public SnapTrayColorTable() => UseSystemColors = false;
        public override Color ToolStripDropDownBackground => PanelColor;
        public override Color MenuBorder => BorderColor;
        public override Color MenuItemSelected => HoverColor;
        public override Color MenuItemBorder => HoverColor;
        public override Color ImageMarginGradientBegin => PanelColor;
        public override Color ImageMarginGradientMiddle => PanelColor;
        public override Color ImageMarginGradientEnd => PanelColor;
        public override Color SeparatorDark => SeparatorColor;
        public override Color SeparatorLight => PanelColor;
    }
}
