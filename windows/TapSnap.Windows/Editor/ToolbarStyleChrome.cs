using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Shapes;

namespace TapSnap.Windows;

/// Windows WPF 端 5 套底部操作栏视觉风格的统一渲染组件（与 macOS TapSnapActionsBar 对齐）。
internal static class ToolbarStyleChrome
{
    private static readonly SolidColorBrush CobaltTop = SnapTheme.Brush(0x3b8bff);
    private static readonly SolidColorBrush CobaltBottom = SnapTheme.Brush(0x1d63f2);
    private static readonly SolidColorBrush TeOrange = SnapTheme.Brush(0xf97316);
    private static readonly SolidColorBrush IndigoAccent = SnapTheme.Brush(0x6366f1);
    private static readonly SolidColorBrush AppleBlue = SnapTheme.Brush(0x0a84ff);
    private static readonly SolidColorBrush RecordRedDark = SnapTheme.Brush(0xfa7084);
    private static readonly SolidColorBrush RecordRedLight = SnapTheme.Brush(0xeb3852);
    private static readonly SolidColorBrush PrivacyEmeraldDark = SnapTheme.Brush(0x4dd9a3);
    private static readonly SolidColorBrush PrivacyEmeraldLight = SnapTheme.Brush(0x0d996b);

    private static readonly LinearGradientBrush CobaltGradient = FrozenLinear(
        Color.FromRgb(0x3b, 0x8b, 0xff), Color.FromRgb(0x1d, 0x63, 0xf2));
    private static readonly LinearGradientBrush GlassDarkBg = FrozenLinear(
        Color.FromArgb(204, 0x26, 0x30, 0x46), Color.FromArgb(220, 0x13, 0x18, 0x26));
    private static readonly LinearGradientBrush GlassLightBg = FrozenLinear(
        Color.FromArgb(236, 0xff, 0xff, 0xff), Color.FromArgb(222, 0xf0, 0xf6, 0xff));
    private static readonly LinearGradientBrush GlassDarkRim = FrozenLinear(
        Color.FromArgb(72, 0xff, 0xff, 0xff), Color.FromArgb(24, 0xff, 0xff, 0xff));
    private static readonly LinearGradientBrush GlassLightRim = FrozenLinear(
        Color.FromArgb(245, 0xff, 0xff, 0xff), Color.FromArgb(24, 0x0f, 0x17, 0x2a));
    private static readonly LinearGradientBrush PrecisionDarkBg = FrozenLinear(
        Color.FromRgb(0x21, 0x23, 0x28), Color.FromRgb(0x15, 0x17, 0x1b));
    private static readonly LinearGradientBrush PrecisionLightBg = FrozenLinear(
        Color.FromRgb(0xf8, 0xf7, 0xf3), Color.FromRgb(0xec, 0xea, 0xe3));
    private static readonly LinearGradientBrush PrecisionDarkRim = FrozenLinear(
        Color.FromArgb(52, 0xff, 0xff, 0xff), Color.FromArgb(22, 0xff, 0xff, 0xff));
    private static readonly LinearGradientBrush PrecisionLightRim = FrozenLinear(
        Color.FromArgb(242, 0xff, 0xff, 0xff), Color.FromArgb(36, 0x18, 0x18, 0x1b));

    private static LinearGradientBrush FrozenLinear(Color top, Color bottom)
    {
        var brush = new LinearGradientBrush(top, bottom, new Point(0.5, 0), new Point(0.5, 1));
        brush.Freeze();
        return brush;
    }

    internal static SolidColorBrush StyleAccentBrush(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.LiquidGlass => CobaltTop,
        ActionsBarStyle.SplitIslands => SnapTheme.Brush(0x38bdf8),
        ActionsBarStyle.DualTier => IndigoAccent,
        ActionsBarStyle.Precision => TeOrange,
        ActionsBarStyle.CompactMinimal => SnapTheme.Brush(0x14b8a6),
        _ => CobaltTop
    };

    internal static Brush IconForeground(string symbol, ActionsBarStyle style, bool isDark, bool isSelected)
    {
        if (isSelected)
        {
            return style switch
            {
                ActionsBarStyle.LiquidGlass => isDark ? SnapTheme.Brush(0x141926) : SnapTheme.Brush(0x0d73eb),
                ActionsBarStyle.SplitIslands => isDark ? SnapTheme.Brush(0x7dd3fc) : SnapTheme.Brush(0x0575db),
                ActionsBarStyle.DualTier => Brushes.White,
                ActionsBarStyle.Precision => isDark ? Brushes.White : SnapTheme.Brush(0x141419),
                ActionsBarStyle.CompactMinimal => isDark ? Brushes.White : SnapTheme.Brush(0x121724),
                _ => Brushes.White
            };
        }
        if (symbol == "●") return isDark ? RecordRedDark : RecordRedLight;
        if (symbol == "shield" && style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.DualTier or ActionsBarStyle.CompactMinimal)
            return isDark ? PrivacyEmeraldDark : PrivacyEmeraldLight;
        return style switch
        {
            ActionsBarStyle.Precision => isDark ? SnapTheme.Brush(0xdcdce0) : SnapTheme.Brush(0x2e2e33),
            _ => isDark ? SnapTheme.Brush(0xf4f6fa, 236) : SnapTheme.Brush(0x1e2638)
        };
    }

    internal static Border CreateSurfaceBorder(ActionsBarStyle style, bool isDark, bool floating, double? fixedHeight = null)
    {
        var border = new Border { SnapsToDevicePixels = true };
        if (fixedHeight.HasValue) border.Height = fixedHeight.Value;

        switch (style)
        {
            case ActionsBarStyle.LiquidGlass:
                border.CornerRadius = new CornerRadius(22);
                border.Background = isDark ? GlassDarkBg : GlassLightBg;
                border.BorderBrush = isDark ? GlassDarkRim : GlassLightRim;
                border.BorderThickness = new Thickness(1);
                if (floating)
                    border.Effect = new DropShadowEffect
                    {
                        Color = isDark ? Colors.Black : Color.FromRgb(0x14, 0x24, 0x42),
                        BlurRadius = 20, ShadowDepth = 4, Direction = 270, Opacity = isDark ? 0.44 : 0.18
                    };
                break;

            case ActionsBarStyle.SplitIslands:
                border.CornerRadius = new CornerRadius(13);
                border.Background = isDark ? SnapTheme.Brush(0x181a20, floating ? (byte)222 : (byte)242) : SnapTheme.Brush(0xffffff, floating ? (byte)236 : (byte)250);
                border.BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 34) : SnapTheme.Brush(0x0f172a, 24);
                border.BorderThickness = new Thickness(1);
                if (floating)
                    border.Effect = new DropShadowEffect
                    {
                        Color = isDark ? Colors.Black : Color.FromRgb(0x14, 0x24, 0x42),
                        BlurRadius = 18, ShadowDepth = 4, Direction = 270, Opacity = isDark ? 0.42 : 0.16
                    };
                break;

            case ActionsBarStyle.DualTier:
                border.CornerRadius = new CornerRadius(14);
                border.Background = isDark ? SnapTheme.Brush(0x16181d, floating ? (byte)236 : (byte)248) : SnapTheme.Brush(0xfafbfd, floating ? (byte)242 : (byte)252);
                border.BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 34) : SnapTheme.Brush(0x0f172a, 26);
                border.BorderThickness = new Thickness(1);
                if (floating)
                    border.Effect = new DropShadowEffect
                    {
                        Color = isDark ? Colors.Black : Color.FromRgb(0x14, 0x24, 0x42),
                        BlurRadius = 22, ShadowDepth = 5, Direction = 270, Opacity = isDark ? 0.48 : 0.17
                    };
                break;

            case ActionsBarStyle.Precision:
                border.CornerRadius = new CornerRadius(10);
                border.Background = isDark ? PrecisionDarkBg : PrecisionLightBg;
                border.BorderBrush = isDark ? PrecisionDarkRim : PrecisionLightRim;
                border.BorderThickness = new Thickness(1);
                if (floating)
                    border.Effect = new DropShadowEffect
                    {
                        Color = Colors.Black, BlurRadius = 18, ShadowDepth = 4, Direction = 270, Opacity = isDark ? 0.50 : 0.15
                    };
                break;

            case ActionsBarStyle.CompactMinimal:
                border.CornerRadius = new CornerRadius(21);
                border.Background = isDark ? SnapTheme.Brush(0x121316, floating ? (byte)206 : (byte)236) : SnapTheme.Brush(0xffffff, floating ? (byte)222 : (byte)248);
                border.BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 36) : SnapTheme.Brush(0x0f172a, 24);
                border.BorderThickness = new Thickness(1);
                if (floating)
                    border.Effect = new DropShadowEffect
                    {
                        Color = isDark ? Colors.Black : Color.FromRgb(0x14, 0x24, 0x42),
                        BlurRadius = 18, ShadowDepth = 4, Direction = 270, Opacity = isDark ? 0.38 : 0.14
                    };
                break;
        }
        return border;
    }

    internal static Border CreateDivider(ActionsBarStyle style, bool isDark, double height = 18) => new()
    {
        Width = 1,
        Height = height,
        Margin = new Thickness(style == ActionsBarStyle.LiquidGlass ? 3 : 4, 0, style == ActionsBarStyle.LiquidGlass ? 4 : 4, 0),
        VerticalAlignment = VerticalAlignment.Center,
        Background = isDark
            ? SnapTheme.Brush(0xffffff, style == ActionsBarStyle.LiquidGlass ? (byte)42 : (byte)36)
            : SnapTheme.Brush(0x0f172a, style == ActionsBarStyle.Precision ? (byte)36 : (byte)28)
    };

    internal static UIElement CreatePrecisionGripDots(bool isDark)
    {
        var stack = new StackPanel
        {
            Orientation = Orientation.Vertical,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(2, 0, 5, 0),
            IsHitTestVisible = false
        };
        var fill = isDark ? SnapTheme.Brush(0xffffff, 82) : SnapTheme.Brush(0x18181b, 76);
        for (int i = 0; i < 3; i++)
        {
            stack.Children.Add(new Ellipse
            {
                Width = 2.6, Height = 2.6, Fill = fill,
                Margin = new Thickness(0, i == 0 ? 0 : 2.5, 0, 0)
            });
        }
        return stack;
    }

    internal static Border WrapAnnotationWell(UIElement content, bool isDark) => new()
    {
        CornerRadius = new CornerRadius(17),
        Padding = new Thickness(2, 2, 2, 2),
        VerticalAlignment = VerticalAlignment.Center,
        Background = isDark ? SnapTheme.Brush(0xffffff, 17) : SnapTheme.Brush(0x0f172a, 12),
        BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 20) : SnapTheme.Brush(0x0f172a, 14),
        BorderThickness = new Thickness(0.75),
        Child = content
    };

    private static ControlTemplate BuildPillTemplate(double cornerRadius, Brush hoverBrush, bool hasBorder = false)
    {
        var pill = new FrameworkElementFactory(typeof(Border)) { Name = "Pill" };
        pill.SetValue(Border.CornerRadiusProperty, new CornerRadius(cornerRadius));
        pill.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Control.BackgroundProperty));
        if (hasBorder)
        {
            pill.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Control.BorderBrushProperty));
            pill.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Control.BorderThicknessProperty));
        }

        var hover = new FrameworkElementFactory(typeof(Border)) { Name = "Hover" };
        hover.SetValue(Border.CornerRadiusProperty, new CornerRadius(cornerRadius));
        hover.SetValue(Border.BackgroundProperty, hoverBrush);
        hover.SetValue(UIElement.OpacityProperty, 0d);

        var presenter = new FrameworkElementFactory(typeof(ContentPresenter));
        presenter.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
        presenter.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);

        var grid = new FrameworkElementFactory(typeof(Grid));
        grid.AppendChild(pill);
        grid.AppendChild(hover);
        grid.AppendChild(presenter);

        var hoverTrigger = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
        hoverTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 1d, "Hover"));
        var pressTrigger = new Trigger { Property = ButtonBase.IsPressedProperty, Value = true };
        pressTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.78, "Pill"));
        var disabledTrigger = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
        disabledTrigger.Setters.Add(new Setter(UIElement.OpacityProperty, 0.34));

        var template = new ControlTemplate(typeof(Button)) { VisualTree = grid };
        template.Triggers.Add(hoverTrigger);
        template.Triggers.Add(pressTrigger);
        template.Triggers.Add(disabledTrigger);
        return template;
    }

    private static void AttachPressAnimation(Button button)
    {
        button.RenderTransformOrigin = new Point(0.5, 0.5);
        var scale = new ScaleTransform(1, 1);
        button.RenderTransform = scale;
        if (!SystemParameters.ClientAreaAnimation) return;
        void Animate(double target)
        {
            var duration = TimeSpan.FromMilliseconds(110);
            scale.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(target, duration));
            scale.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(target, duration));
        }
        button.PreviewMouseLeftButtonDown += (_, _) => Animate(0.92);
        button.PreviewMouseLeftButtonUp += (_, _) => Animate(1);
        button.LostMouseCapture += (_, _) => Animate(1);
    }

    private static ToolTip MakeToolTip(string text, SnapPalette palette) => new()
    {
        Content = text,
        Padding = new Thickness(9, 5, 9, 5),
        Background = palette.Panel,
        Foreground = palette.Foreground,
        BorderBrush = palette.Border,
        FontSize = 11,
        Placement = PlacementMode.Top,
        VerticalOffset = -4
    };

    /// 创建遵循当前风格的图标按钮。
    internal static Button CreateIconButton(
        string label,
        string symbol,
        ActionsBarStyle style,
        SnapPalette palette,
        bool isDark,
        string? shortcut = null,
        bool isSelected = false)
    {
        double width = style switch
        {
            ActionsBarStyle.SplitIslands or ActionsBarStyle.Precision => 29,
            ActionsBarStyle.CompactMinimal => 30,
            _ => 28
        };
        double height = style switch
        {
            ActionsBarStyle.SplitIslands => 29,
            ActionsBarStyle.Precision => 32,
            ActionsBarStyle.CompactMinimal => 30,
            _ => 28
        };
        double radius = style switch
        {
            ActionsBarStyle.LiquidGlass => 14,
            ActionsBarStyle.SplitIslands => 8.5,
            ActionsBarStyle.DualTier or ActionsBarStyle.Precision => 7,
            ActionsBarStyle.CompactMinimal => 15,
            _ => 7
        };
        Brush hoverBrush = symbol == "●"
            ? SnapTheme.Brush(0xef4444, isDark ? (byte)50 : (byte)30)
            : (symbol == "shield" && style == ActionsBarStyle.LiquidGlass
                ? SnapTheme.Brush(0x10b981, isDark ? (byte)46 : (byte)30)
                : (isDark ? SnapTheme.Brush(0xffffff, 30) : SnapTheme.Brush(0x0f172a, 18)));

        object content;
        if (style == ActionsBarStyle.Precision)
        {
            var led = new Ellipse
            {
                Width = 3.6, Height = 3.6, Fill = TeOrange,
                Margin = new Thickness(0, 2, 0, 0),
                HorizontalAlignment = HorizontalAlignment.Center,
                Opacity = isSelected ? 1 : 0,
                Tag = "PrecisionLed"
            };
            var stack = new StackPanel
            {
                Orientation = Orientation.Vertical,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Center
            };
            stack.Children.Add(ToolbarGlyph.Make(symbol, 14.5));
            stack.Children.Add(led);
            content = stack;
        }
        else
        {
            content = ToolbarGlyph.Make(symbol, style == ActionsBarStyle.CompactMinimal ? 15.5 : 15);
        }

        double rightMargin = style == ActionsBarStyle.LiquidGlass ? 1 : 2;
        var button = new Button
        {
            Width = width,
            Height = height,
            Margin = new Thickness(0, 0, rightMargin, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Content = content,
            Cursor = Cursors.Hand,
            Focusable = false,
            ToolTip = MakeToolTip(shortcut is null ? label : $"{label} {shortcut}", palette),
            Template = BuildPillTemplate(radius, hoverBrush, hasBorder: style is ActionsBarStyle.SplitIslands or ActionsBarStyle.Precision)
        };
        ToolTipService.SetInitialShowDelay(button, 300);
        ToolTipService.SetShowOnDisabled(button, true);
        AttachPressAnimation(button);
        AutomationProperties.SetName(button, label);
        ApplyIconSelection(button, symbol, style, isDark, isSelected);
        return button;
    }

    internal static void ApplyIconSelection(Button button, string symbol, ActionsBarStyle style, bool isDark, bool isSelected)
    {
        button.Foreground = IconForeground(symbol, style, isDark, isSelected);
        button.BorderThickness = new Thickness(0);
        button.BorderBrush = Brushes.Transparent;

        if (!isSelected)
        {
            button.Background = Brushes.Transparent;
        }
        else
        {
            switch (style)
            {
                case ActionsBarStyle.LiquidGlass:
                    button.Background = Brushes.White;
                    break;
                case ActionsBarStyle.SplitIslands:
                    button.Background = SnapTheme.Brush(0x38bdf8, isDark ? (byte)56 : (byte)34);
                    button.BorderBrush = SnapTheme.Brush(0x38bdf8, isDark ? (byte)110 : (byte)84);
                    button.BorderThickness = new Thickness(1);
                    break;
                case ActionsBarStyle.DualTier:
                    button.Background = IndigoAccent;
                    break;
                case ActionsBarStyle.Precision:
                    button.Background = isDark ? SnapTheme.Brush(0x000000, 115) : Brushes.White;
                    button.BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 34) : SnapTheme.Brush(0x18181b, 32);
                    button.BorderThickness = new Thickness(0.75);
                    break;
                case ActionsBarStyle.CompactMinimal:
                    button.Background = isDark ? SnapTheme.Brush(0xffffff, 46) : SnapTheme.Brush(0x0f172a, 26);
                    break;
            }
        }

        if (style == ActionsBarStyle.Precision && button.Content is StackPanel sp)
        {
            foreach (UIElement child in sp.Children)
                if (child is Ellipse led && led.Tag is "PrecisionLed")
                    led.Opacity = isSelected ? 1 : 0;
        }
    }

    /// 双层工作台上排的「图标 + 短中文标签」动作芯片。
    internal static Button CreateDualTierChipButton(
        string title,
        string shortLabel,
        string symbol,
        SnapPalette palette,
        bool isDark,
        string? shortcut = null,
        bool isSelected = false)
    {
        var row = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center,
            HorizontalAlignment = HorizontalAlignment.Center
        };
        var icon = ToolbarGlyph.Make(symbol, 12.5, IconForeground(symbol, ActionsBarStyle.DualTier, isDark, isSelected));
        icon.Margin = new Thickness(0, 0, 3.5, 0);
        row.Children.Add(icon);
        row.Children.Add(new TextBlock
        {
            Text = shortLabel,
            FontSize = 11,
            FontWeight = FontWeights.Medium,
            VerticalAlignment = VerticalAlignment.Center
        });

        var button = new Button
        {
            Width = ActionsBarStyleCatalog.DualTierChipWidth(shortLabel),
            Height = 28,
            Margin = new Thickness(0, 0, 2, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Content = row,
            Cursor = Cursors.Hand,
            Focusable = false,
            ToolTip = MakeToolTip(shortcut is null ? title : $"{title} {shortcut}", palette),
            Background = isSelected ? IndigoAccent : Brushes.Transparent,
            Foreground = isSelected ? Brushes.White : (isDark ? SnapTheme.Brush(0xf4f6fa, 232) : SnapTheme.Brush(0x1e2638)),
            Template = BuildPillTemplate(7.5, isDark ? SnapTheme.Brush(0xffffff, 26) : SnapTheme.Brush(0x0f172a, 16))
        };
        ToolTipService.SetInitialShowDelay(button, 300);
        ToolTipService.SetShowOnDisabled(button, true);
        AttachPressAnimation(button);
        AutomationProperties.SetName(button, title);
        return button;
    }

    /// 风格化取消按钮（光学精密仪表支持 ESC 键帽）。
    internal static Button CreateCancelButton(
        string label,
        ActionsBarStyle style,
        SnapPalette palette,
        bool isDark,
        bool showsKeycapText)
    {
        if (style == ActionsBarStyle.Precision && showsKeycapText)
        {
            var button = new Button
            {
                Width = 36,
                Height = 28,
                Margin = new Thickness(0, 0, 4, 0),
                VerticalAlignment = VerticalAlignment.Center,
                Content = new TextBlock
                {
                    Text = "ESC",
                    FontSize = 10,
                    FontWeight = FontWeights.SemiBold,
                    FontFamily = new FontFamily("Consolas, Cascadia Mono, Courier New"),
                    VerticalAlignment = VerticalAlignment.Center
                },
                Cursor = Cursors.Hand,
                Focusable = false,
                ToolTip = MakeToolTip(label, palette),
                Foreground = isDark ? SnapTheme.Brush(0xd4d4d8) : SnapTheme.Brush(0x3f3f46),
                Background = isDark ? SnapTheme.Brush(0xffffff, 14) : SnapTheme.Brush(0x000000, 12),
                BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 38) : SnapTheme.Brush(0x000000, 36),
                BorderThickness = new Thickness(0.75),
                Template = BuildPillTemplate(6, isDark ? SnapTheme.Brush(0xffffff, 26) : SnapTheme.Brush(0x000000, 20), hasBorder: true)
            };
            ToolTipService.SetInitialShowDelay(button, 300);
            AttachPressAnimation(button);
            AutomationProperties.SetName(button, label);
            return button;
        }

        double size = style is ActionsBarStyle.SplitIslands or ActionsBarStyle.CompactMinimal ? 30 : 28;
        double radius = style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.CompactMinimal ? size / 2 : 8;
        var iconBtn = new Button
        {
            Width = size,
            Height = size,
            Margin = new Thickness(0, 0, style == ActionsBarStyle.SplitIslands ? 4 : 2, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Content = ToolbarGlyph.Make("×", 13.5),
            Cursor = Cursors.Hand,
            Focusable = false,
            ToolTip = MakeToolTip(label, palette),
            Foreground = isDark ? SnapTheme.Brush(0xffffff, 192) : SnapTheme.Brush(0x18181b, 162),
            Background = Brushes.Transparent,
            Template = BuildPillTemplate(radius, isDark ? SnapTheme.Brush(0xffffff, 30) : SnapTheme.Brush(0x0f172a, 18))
        };
        ToolTipService.SetInitialShowDelay(iconBtn, 300);
        AttachPressAnimation(iconBtn);
        AutomationProperties.SetName(iconBtn, label);
        return iconBtn;
    }

    /// 风格化确认/主按钮。
    internal static Button CreateConfirmButton(
        string rawTitle,
        ActionsBarStyle style,
        SnapPalette palette,
        bool isDark,
        bool showsLabel)
    {
        string shortText = ActionsBarStyleCatalog.ShortConfirmTitle(rawTitle, style);
        double width = style switch
        {
            ActionsBarStyle.LiquidGlass => showsLabel ? 58 : 28,
            ActionsBarStyle.SplitIslands => showsLabel ? 68 : 30,
            ActionsBarStyle.DualTier => showsLabel ? 58 : 28,
            ActionsBarStyle.Precision => showsLabel ? 68 : 28,
            ActionsBarStyle.CompactMinimal => 30,
            _ => 28
        };
        double height = style switch
        {
            ActionsBarStyle.LiquidGlass => showsLabel ? 30 : 28,
            ActionsBarStyle.SplitIslands or ActionsBarStyle.CompactMinimal => 30,
            _ => 28
        };
        double radius = style switch
        {
            ActionsBarStyle.LiquidGlass or ActionsBarStyle.CompactMinimal => height / 2,
            ActionsBarStyle.SplitIslands => 8.5,
            ActionsBarStyle.DualTier => 7.5,
            ActionsBarStyle.Precision => 6,
            _ => 7
        };

        Brush fg = style == ActionsBarStyle.SplitIslands
            ? (isDark ? SnapTheme.Brush(0x12141c) : Brushes.White)
            : Brushes.White;

        Brush bg = style switch
        {
            ActionsBarStyle.LiquidGlass => CobaltGradient,
            ActionsBarStyle.SplitIslands => isDark ? Brushes.White : SnapTheme.Brush(0x1c1e26),
            ActionsBarStyle.DualTier => IndigoAccent,
            ActionsBarStyle.Precision => TeOrange,
            ActionsBarStyle.CompactMinimal => AppleBlue,
            _ => CobaltGradient
        };

        Brush hover = style == ActionsBarStyle.Precision
            ? SnapTheme.Brush(0xffffff, 36)
            : (style == ActionsBarStyle.SplitIslands && isDark
                ? SnapTheme.Brush(0x000000, 20)
                : SnapTheme.Brush(0xffffff, 32));

        object content;
        if (!showsLabel)
        {
            content = ToolbarGlyph.Make("✓", 14, fg);
        }
        else
        {
            var row = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Center
            };
            var check = ToolbarGlyph.Make("✓", 12, fg);
            check.Margin = new Thickness(0, 0, 3.5, 0);
            row.Children.Add(check);
            row.Children.Add(new TextBlock
            {
                Text = shortText,
                FontSize = style == ActionsBarStyle.Precision ? 10.5 : 11.5,
                FontWeight = style == ActionsBarStyle.Precision ? FontWeights.Bold : FontWeights.SemiBold,
                FontFamily = style == ActionsBarStyle.Precision
                    ? new FontFamily("Consolas, Cascadia Mono, Courier New")
                    : SystemFonts.MessageFontFamily,
                VerticalAlignment = VerticalAlignment.Center
            });
            if (style == ActionsBarStyle.SplitIslands)
            {
                row.Children.Add(new Border
                {
                    Margin = new Thickness(4, 0, 0, 0),
                    Padding = new Thickness(3.5, 0.5, 3.5, 0.5),
                    CornerRadius = new CornerRadius(4),
                    Background = isDark ? SnapTheme.Brush(0x000000, 26) : SnapTheme.Brush(0xffffff, 48),
                    VerticalAlignment = VerticalAlignment.Center,
                    Child = new TextBlock
                    {
                        Text = "⏎",
                        FontSize = 9.5,
                        FontWeight = FontWeights.SemiBold,
                        Foreground = fg,
                        Opacity = 0.80
                    }
                });
            }
            else if (style == ActionsBarStyle.Precision)
            {
                row.Children.Add(new TextBlock
                {
                    Text = "⏎",
                    FontSize = 10,
                    Margin = new Thickness(3, 0, 0, 0),
                    FontWeight = FontWeights.SemiBold,
                    VerticalAlignment = VerticalAlignment.Center,
                    Opacity = 0.90
                });
            }
            content = row;
        }

        var button = new Button
        {
            Width = width,
            Height = height,
            Margin = new Thickness(style == ActionsBarStyle.LiquidGlass ? 2 : 0, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Content = content,
            Cursor = Cursors.Hand,
            Focusable = false,
            ToolTip = MakeToolTip(rawTitle, palette),
            Foreground = fg,
            Background = bg,
            BorderBrush = style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.Precision
                ? SnapTheme.Brush(0xffffff, 76)
                : Brushes.Transparent,
            BorderThickness = new Thickness(style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.Precision ? 0.75 : 0),
            Template = BuildPillTemplate(radius, hover, hasBorder: style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.Precision)
        };
        if (style is ActionsBarStyle.LiquidGlass or ActionsBarStyle.DualTier or ActionsBarStyle.Precision or ActionsBarStyle.CompactMinimal)
        {
            Color glow = style switch
            {
                ActionsBarStyle.DualTier => Color.FromRgb(0x63, 0x66, 0xf1),
                ActionsBarStyle.Precision => Color.FromRgb(0xf9, 0x73, 0x16),
                ActionsBarStyle.CompactMinimal => Color.FromRgb(0x0a, 0x84, 0xff),
                _ => Color.FromRgb(0x1d, 0x63, 0xf2)
            };
            button.Effect = new DropShadowEffect { Color = glow, BlurRadius = 10, ShadowDepth = 2, Direction = 270, Opacity = 0.36 };
        }
        ToolTipService.SetInitialShowDelay(button, 300);
        ToolTipService.SetShowOnDisabled(button, true);
        AttachPressAnimation(button);
        AutomationProperties.SetName(button, rawTitle);
        return button;
    }

    /// 极简折叠胶囊专属「+ / −」展开收起按钮。
    internal static Button CreateMinimalExpandButton(bool isExpanded, SnapPalette palette, bool isDark)
    {
        var path = new Path
        {
            Data = Geometry.Parse(isExpanded ? "M4,8 H12" : "M8,4 V12 M4,8 H12"),
            StrokeThickness = 1.65,
            StrokeStartLineCap = PenLineCap.Round,
            StrokeEndLineCap = PenLineCap.Round,
            IsHitTestVisible = false
        };
        path.SetBinding(Shape.StrokeProperty, new System.Windows.Data.Binding("Foreground")
        {
            RelativeSource = new System.Windows.Data.RelativeSource(
                System.Windows.Data.RelativeSourceMode.FindAncestor, typeof(Control), 1)
        });
        var canvas = new Canvas { Width = 16, Height = 16, IsHitTestVisible = false };
        canvas.Children.Add(path);

        var button = new Button
        {
            Width = 30,
            Height = 30,
            Margin = new Thickness(0, 0, 2, 0),
            VerticalAlignment = VerticalAlignment.Center,
            Content = new Viewbox { Width = 14, Height = 14, Child = canvas },
            Cursor = Cursors.Hand,
            Focusable = false,
            ToolTip = MakeToolTip(isExpanded ? "收起进阶工具" : "展开全部工具", palette),
            Foreground = isDark ? SnapTheme.Brush(0xffffff, 232) : SnapTheme.Brush(0x1e2638),
            Background = isExpanded
                ? (isDark ? SnapTheme.Brush(0xffffff, 42) : SnapTheme.Brush(0x0f172a, 24))
                : Brushes.Transparent,
            Template = BuildPillTemplate(15, isDark ? SnapTheme.Brush(0xffffff, 30) : SnapTheme.Brush(0x0f172a, 16))
        };
        ToolTipService.SetInitialShowDelay(button, 300);
        AttachPressAnimation(button);
        AutomationProperties.SetName(button, isExpanded ? "收起进阶工具" : "展开全部工具");
        return button;
    }

    /// 为悬浮框选工具栏、设置页实时预览与自定义弹窗统一构建 5 套视觉风格。
    internal static FrameworkElement BuildFloatingSelectionDock(
        StyledToolbarLayout layout,
        SnapPalette palette,
        bool isDark,
        string confirmTitle,
        Func<ToolbarItem, string?> shortcutFor,
        Action<ToolbarItem> onSelectItem,
        Action onCancel,
        Action onConfirm,
        Action? onToggleExpand = null,
        AnnotationTool? selectedTool = null,
        bool floating = true)
    {
        var style = layout.Style;

        Button MakeToolBtn(ToolbarItem item)
        {
            bool active = selectedTool.HasValue && item.Tool == selectedTool.Value;
            var btn = CreateIconButton(item.Title, item.Symbol, style, palette, isDark, shortcutFor(item), active);
            btn.Click += (_, _) => onSelectItem(item);
            return btn;
        }

        Button MakeMoreBtn()
        {
            var more = CreateIconButton("更多工具与操作", "⌄", style, palette, isDark);
            more.Click += (_, _) =>
            {
                var menu = new ContextMenu
                {
                    PlacementTarget = more,
                    Placement = PlacementMode.Top,
                    Background = palette.Panel,
                    Foreground = palette.Foreground,
                    BorderBrush = palette.Border
                };
                foreach (var item in layout.More)
                {
                    var entry = new MenuItem
                    {
                        Header = item.Title,
                        Icon = ToolbarGlyph.Make(item.Symbol),
                        InputGestureText = shortcutFor(item) ?? ""
                    };
                    entry.Click += (_, _) => onSelectItem(item);
                    menu.Items.Add(entry);
                }
                menu.IsOpen = true;
            };
            return more;
        }

        var cancelBtn = CreateCancelButton("取消框选 Esc", style, palette, isDark, layout.ShowsConfirmLabel);
        cancelBtn.Click += (_, _) => onCancel();
        var confirmBtn = CreateConfirmButton(confirmTitle, style, palette, isDark, layout.ShowsConfirmLabel);
        confirmBtn.Click += (_, _) => onConfirm();

        switch (style)
        {
            case ActionsBarStyle.LiquidGlass:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                if (layout.Tools.Length > 0)
                {
                    var annPanel = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                    foreach (var item in layout.Tools) annPanel.Children.Add(MakeToolBtn(item));
                    row.Children.Add(WrapAnnotationWell(annPanel, isDark));
                    row.Children.Add(CreateDivider(style, isDark));
                }
                foreach (var item in layout.Outputs) row.Children.Add(MakeToolBtn(item));
                if (layout.ShowsMoreMenuButton) row.Children.Add(MakeMoreBtn());
                row.Children.Add(CreateDivider(style, isDark));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = CreateSurfaceBorder(style, isDark, floating, 44);
                shell.Padding = new Thickness(7, 0, 7, 0);
                shell.Child = row;
                return shell;
            }

            case ActionsBarStyle.SplitIslands:
            {
                var wrapper = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                bool hasLeft = layout.Tools.Length > 0 || layout.Outputs.Length > 0 || layout.ShowsMoreMenuButton;
                if (hasLeft)
                {
                    var leftRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                    foreach (var item in layout.Tools) leftRow.Children.Add(MakeToolBtn(item));
                    if (layout.Tools.Length > 0 && (layout.Outputs.Length > 0 || layout.ShowsMoreMenuButton))
                        leftRow.Children.Add(CreateDivider(style, isDark));
                    foreach (var item in layout.Outputs) leftRow.Children.Add(MakeToolBtn(item));
                    if (layout.ShowsMoreMenuButton) leftRow.Children.Add(MakeMoreBtn());

                    var leftIsland = CreateSurfaceBorder(style, isDark, floating, 44);
                    leftIsland.Padding = new Thickness(6, 0, 4, 0);
                    leftIsland.Margin = new Thickness(0, 0, 8, 0);
                    leftIsland.Child = leftRow;
                    wrapper.Children.Add(leftIsland);
                }

                var rightRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                rightRow.Children.Add(cancelBtn);
                rightRow.Children.Add(confirmBtn);
                var rightIsland = CreateSurfaceBorder(style, isDark, floating, 44);
                rightIsland.Padding = new Thickness(5, 0, 5, 0);
                rightIsland.Child = rightRow;
                wrapper.Children.Add(rightIsland);
                return wrapper;
            }

            case ActionsBarStyle.DualTier:
            {
                var deck = new StackPanel { Orientation = Orientation.Vertical };
                var topDock = new DockPanel { Height = layout.IsTwoRowDeck ? 38 : 44, Margin = new Thickness(8, 0, 8, 0) };
                var topRight = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                if (layout.Outputs.Length > 0 || layout.ShowsMoreMenuButton)
                    topRight.Children.Add(CreateDivider(style, isDark, 18));
                topRight.Children.Add(cancelBtn);
                topRight.Children.Add(confirmBtn);
                DockPanel.SetDock(topRight, Dock.Right);
                topDock.Children.Add(topRight);

                var topLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                foreach (var item in layout.Outputs)
                {
                    bool active = selectedTool.HasValue && item.Tool == selectedTool.Value;
                    var chip = CreateDualTierChipButton(item.Title, ActionsBarStyleCatalog.ShortLabel(item), item.Symbol,
                        palette, isDark, shortcutFor(item), active);
                    chip.Click += (_, _) => onSelectItem(item);
                    topLeft.Children.Add(chip);
                }
                if (layout.ShowsMoreMenuButton) topLeft.Children.Add(MakeMoreBtn());
                topDock.Children.Add(topLeft);
                deck.Children.Add(topDock);

                if (layout.IsTwoRowDeck)
                {
                    var annRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                    annRow.Children.Add(new TextBlock
                    {
                        Text = "标注",
                        FontSize = 10.5,
                        FontWeight = FontWeights.Medium,
                        Foreground = isDark ? SnapTheme.Brush(0xffffff, 122) : SnapTheme.Brush(0x0f172a, 115),
                        VerticalAlignment = VerticalAlignment.Center,
                        Margin = new Thickness(2, 0, 8, 0)
                    });
                    foreach (var item in layout.Tools) annRow.Children.Add(MakeToolBtn(item));

                    var tray = new Border
                    {
                        Height = 36,
                        Padding = new Thickness(8, 0, 8, 0),
                        CornerRadius = new CornerRadius(0, 0, 13, 13),
                        Background = isDark ? SnapTheme.Brush(0x000000, 68) : SnapTheme.Brush(0x0f172a, 10),
                        BorderBrush = isDark ? SnapTheme.Brush(0xffffff, 18) : SnapTheme.Brush(0x0f172a, 18),
                        BorderThickness = new Thickness(0, 1, 0, 0),
                        Child = annRow
                    };
                    deck.Children.Add(tray);
                }

                var shell = CreateSurfaceBorder(style, isDark, floating);
                shell.Child = deck;
                return shell;
            }

            case ActionsBarStyle.Precision:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                row.Children.Add(CreatePrecisionGripDots(isDark));
                foreach (var item in layout.Tools) row.Children.Add(MakeToolBtn(item));
                if (layout.Tools.Length > 0 && (layout.Outputs.Length > 0 || layout.ShowsMoreMenuButton))
                    row.Children.Add(CreateDivider(style, isDark));
                foreach (var item in layout.Outputs) row.Children.Add(MakeToolBtn(item));
                if (layout.ShowsMoreMenuButton) row.Children.Add(MakeMoreBtn());
                row.Children.Add(CreateDivider(style, isDark));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = CreateSurfaceBorder(style, isDark, floating, 44);
                shell.Padding = new Thickness(7, 0, 7, 0);
                shell.Child = row;
                return shell;
            }

            case ActionsBarStyle.CompactMinimal:
            default:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                foreach (var item in layout.Tools) row.Children.Add(MakeToolBtn(item));
                if (layout.Tools.Length > 0 && (layout.Outputs.Length > 0 || layout.ShowsMoreMenuButton || layout.HasExpandToggle))
                    row.Children.Add(CreateDivider(style, isDark, 16));
                foreach (var item in layout.Outputs) row.Children.Add(MakeToolBtn(item));
                if (layout.ShowsMoreMenuButton) row.Children.Add(MakeMoreBtn());
                if (layout.HasExpandToggle && onToggleExpand is not null)
                {
                    var toggleBtn = CreateMinimalExpandButton(layout.IsExpanded, palette, isDark);
                    toggleBtn.Click += (_, _) => onToggleExpand();
                    row.Children.Add(toggleBtn);
                }
                row.Children.Add(CreateDivider(style, isDark, 16));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = CreateSurfaceBorder(style, isDark, floating, 42);
                shell.Padding = new Thickness(6, 0, 6, 0);
                shell.Child = row;
                return shell;
            }
        }
    }

    /// 独立确认条（如录屏/长截图选区确认条）的外观同步适配所选风格。
    internal static void StyleActionChoiceBar(Border container, ActionsBarStyle style, bool isDark)
    {
        container.CornerRadius = style switch
        {
            ActionsBarStyle.LiquidGlass or ActionsBarStyle.CompactMinimal => new CornerRadius(18),
            ActionsBarStyle.SplitIslands => new CornerRadius(12),
            ActionsBarStyle.DualTier => new CornerRadius(13),
            ActionsBarStyle.Precision => new CornerRadius(9),
            _ => new CornerRadius(12)
        };
        container.Background = style switch
        {
            ActionsBarStyle.LiquidGlass => SnapTheme.Brush(0x1b2338, 224),
            ActionsBarStyle.SplitIslands => SnapTheme.Brush(0x181a20, 232),
            ActionsBarStyle.DualTier => SnapTheme.Brush(0x16181d, 238),
            ActionsBarStyle.Precision => SnapTheme.Brush(0x1c1e24, 244),
            ActionsBarStyle.CompactMinimal => SnapTheme.Brush(0x121316, 214),
            _ => SnapTheme.Brush(0x1b2338, 224)
        };
        container.BorderBrush = SnapTheme.Brush(0xffffff, style == ActionsBarStyle.LiquidGlass ? (byte)56 : (byte)38);
        container.BorderThickness = new Thickness(1);
    }

    internal static uint ActionChoicePrimaryRgb(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.DualTier => 0x6366f1,
        ActionsBarStyle.Precision => 0xf97316,
        ActionsBarStyle.CompactMinimal => 0x0a84ff,
        _ => 0x2563eb
    };

    internal static uint ActionChoicePrimaryHoverRgb(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.DualTier => 0x818cf8,
        ActionsBarStyle.Precision => 0xfb923c,
        ActionsBarStyle.CompactMinimal => 0x3298ff,
        _ => 0x3b82f6
    };

    internal static double ActionChoiceButtonRadius(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.LiquidGlass or ActionsBarStyle.CompactMinimal => 14,
        ActionsBarStyle.SplitIslands or ActionsBarStyle.DualTier => 8,
        ActionsBarStyle.Precision => 6,
        _ => 8
    };
}
