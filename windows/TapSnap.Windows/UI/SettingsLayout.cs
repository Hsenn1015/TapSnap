using System;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Effects;

namespace TapSnap.Windows;

internal static class SettingsLayout
{
    public static Border IconBadge(string symbol, uint topRgb, uint bottomRgb, double size = 21)
    {
        var top = Color.FromRgb((byte)(topRgb >> 16), (byte)(topRgb >> 8), (byte)topRgb);
        var bottom = Color.FromRgb((byte)(bottomRgb >> 16), (byte)(bottomRgb >> 8), (byte)bottomRgb);
        var gradient = new LinearGradientBrush(top, bottom, new Point(0, 0), new Point(1, 1));
        gradient.Freeze();
        return new Border
        {
            Width = size,
            Height = size,
            CornerRadius = new CornerRadius(Math.Round(size * 0.28, 1)),
            Background = gradient,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center,
            IsHitTestVisible = false,
            Effect = new DropShadowEffect
            {
                Color = bottom,
                BlurRadius = 4,
                ShadowDepth = 1,
                Direction = 270,
                Opacity = 0.28
            },
            Child = ToolbarGlyph.Make(symbol, Math.Max(10, Math.Round(size * 0.56)), Brushes.White)
        };
    }

    public static Border PageHeader(string symbol, uint topRgb, uint bottomRgb, string title, string subtitle)
    {
        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(24, 16, 24, 14)
        };
        row.Children.Add(IconBadge(symbol, topRgb, bottomRgb, 30));
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(11, 0, 0, 0) };
        text.Children.Add(new TextBlock { Text = title, FontSize = 16.5, FontWeight = FontWeights.SemiBold });
        var sub = new TextBlock { Text = subtitle, FontSize = 11.5, Margin = new Thickness(0, 2, 0, 0) };
        sub.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        text.Children.Add(sub);
        row.Children.Add(text);

        var header = new Border
        {
            MinHeight = 68,
            BorderThickness = new Thickness(0, 0, 0, 1),
            Child = row
        };
        header.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
        return header;
    }

    public static StackPanel Group(Panel page, string title)
    {
        var caption = new TextBlock { Text = title, FontSize = 12, FontWeight = FontWeights.Medium, Margin = new Thickness(6, 0, 0, 7) };
        caption.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        page.Children.Add(caption);
        var rows = new StackPanel();
        var card = new Border
        {
            Child = rows,
            Margin = new Thickness(0, 0, 0, 18),
            CornerRadius = new CornerRadius(11),
            BorderThickness = new Thickness(1),
            Effect = new DropShadowEffect
            {
                Color = Colors.Black,
                BlurRadius = 10,
                ShadowDepth = 2,
                Direction = 270,
                Opacity = 0.06
            }
        };
        card.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
        card.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
        page.Children.Add(card);
        return rows;
    }

    public static void Toggle(Panel group, string title, bool value, Action<bool> change, string? subtitle = null)
    {
        var toggle = new CheckBox { Content = Label(title, subtitle), IsChecked = value };
        toggle.SetResourceReference(FrameworkElement.StyleProperty, "SnapSwitch");
        AutomationProperties.SetName(toggle, title);
        toggle.Click += (_, _) => change(toggle.IsChecked == true);
        AddRow(group, toggle);
    }

    public static void Row(Panel group, string title, FrameworkElement control, string? subtitle = null)
    {
        var line = new DockPanel { MinHeight = 44, Margin = new Thickness(16, 4, 16, 4) };
        DockPanel.SetDock(control, Dock.Right);
        control.VerticalAlignment = VerticalAlignment.Center;
        line.Children.Add(control);
        line.Children.Add(Label(title, subtitle));
        AddRow(group, line);
    }

    public static void Slider(Panel group, string title, double min, double max, double value, double step,
        Action<double> change, Action commit, string unit = "")
    {
        var slider = new Slider
        {
            Minimum = min, Maximum = max, Value = Math.Clamp(value, min, max), TickFrequency = step,
            IsSnapToTickEnabled = true, IsMoveToPointEnabled = true, Width = 148
        };
        AutomationProperties.SetName(slider, title);
        var readout = new TextBlock
        {
            Text = $"{slider.Value:0}{unit}", MinWidth = 46, Margin = new Thickness(10, 0, 0, 0),
            FontSize = 12, TextAlignment = TextAlignment.Right, VerticalAlignment = VerticalAlignment.Center
        };
        readout.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        slider.ValueChanged += (_, _) => { readout.Text = $"{slider.Value:0}{unit}"; change(slider.Value); };
        slider.LostKeyboardFocus += (_, _) => commit();
        slider.PreviewMouseLeftButtonUp += (_, _) => commit();
        var controls = new StackPanel { Orientation = Orientation.Horizontal };
        controls.Children.Add(slider);
        controls.Children.Add(readout);
        Row(group, title, controls);
    }

    private static void AddRow(Panel group, UIElement row)
    {
        if (group.Children.Count > 0)
        {
            var divider = new Border { Height = 1, Margin = new Thickness(16, 0, 0, 0) };
            divider.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsDivider");
            group.Children.Add(divider);
        }
        group.Children.Add(row);
    }

    private static StackPanel Label(string title, string? subtitle)
    {
        var label = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 12, 0) };
        label.Children.Add(new TextBlock { Text = title, FontSize = 13, FontWeight = FontWeights.Normal, TextWrapping = TextWrapping.Wrap });
        if (!string.IsNullOrEmpty(subtitle))
        {
            var detail = new TextBlock { Text = subtitle, FontSize = 11.5, Margin = new Thickness(0, 2, 0, 0), TextWrapping = TextWrapping.Wrap };
            detail.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
            label.Children.Add(detail);
        }
        return label;
    }
}
