using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Effects;
using System.Windows.Threading;
using System.Windows.Shapes;

namespace TapSnap.Windows;

public sealed partial class EditorWindow
{
    private sealed record DockTool(string Title, string Symbol, Action Run, AnnotationTool? Tool = null,
                                   bool Options = false, bool Export = false, int Priority = 0, string? Shortcut = null);

    private readonly Dictionary<Button, DockTool> dockButtons = new();
    private Button? undoButton, redoButton;
    private DispatcherTimer? styleOpenTimer;
    private DispatcherTimer? styleCloseTimer;
    private (DockTool Entry, FrameworkElement Anchor)? pendingStyleHover;
    private FrameworkElement? activeStyleAnchor;
    private static readonly Lazy<(string Value, string Label)[]> InstalledFonts = new(() => Fonts.SystemFontFamilies
        .Select(family => (Value: family.Source, Label: family.Source))
        .Distinct().OrderBy(font => font.Label, StringComparer.CurrentCultureIgnoreCase).ToArray());

    internal void ApplyToolbarStyle(ActionsBarStyle style)
    {
        if (toolbarStyle == style) return;
        toolbarStyle = style;
        minimalToolbarExpanded = false;
        if (!longShotLayout && !inPlaceMode)
            toolbarDock.Height = Math.Max(44, ActionsBarStyleCatalog.BarHeight(style));
        else if (inPlaceMode)
            toolbarDock.MinHeight = Math.Max(42, ActionsBarStyleCatalog.BarHeight(style));
        if (!IsLoaded) return;
        LayoutToolbar(force: true);
        if (inPlaceMode) PositionInPlaceToolbar();
    }

    private void LayoutToolbar(bool force = false)
    {
        if (longShotLayout)
        {
            if (longShotOutputs.Count == 0) BuildLongShotToolbar();
            return;
        }
        double availWidth = inPlaceMode
            ? Math.Max(360, inPlaceToolbarMaxWidth)
            : Math.Max(180, toolbarDock.ActualWidth - zoomControls.Width - zoomControls.Margin.Left - 16);
        int widthKey = (int)Math.Round(availWidth) * 16 + (int)toolbarStyle * 2 + (minimalToolbarExpanded ? 1 : 0);
        if (!force && laidOutSlots == widthKey) return;
        laidOutSlots = widthKey;

        foreach (Button existing in dockButtons.Keys) ToolTipService.SetIsEnabled(existing, false);
        dockButtons.Clear();
        toolbar.Children.Clear();
        var tools = SelectionToolbarModel.DrawingTools.Select((item, index) =>
            Tool(item.Title, item.Symbol, item.Tool!.Value, item.Tool != AnnotationTool.Eraser,
                 index < 4 ? 0 : item.Tool == AnnotationTool.Text ? 1 : 2)).ToArray();
        var actions = new List<DockTool>
        {
            Tool("隐私打码", "shield", AnnotationTool.Privacy, priority: 2),
            Tool("裁剪", "⌗", AnnotationTool.Crop, priority: 3),
            new("贴图", "pin", () => Export(pin), Export: true, Priority: 3, Shortcut: ShortcutLabel(OperationShortcut.Pin)),
            new("复制", "▢", () => Export(copy), Export: true, Shortcut: ShortcutLabel(OperationShortcut.Copy)),
            new("保存", "↓", () => Export(save), Export: true, Shortcut: ShortcutLabel(OperationShortcut.Save)),
            new("打印", "⎙", Print, Export: true, Priority: 3)
        };
        var overflow = new List<DockTool>();
        foreach (var (title, run) in outputs)
        {
            var action = new DockTool(title, title == "文字识别" ? "⌑" : title[..1], () => Export(run), Export: true, Priority: 4);
            if (title == "文字识别") actions.Add(action);
            else overflow.Add(action);
        }
        overflow.Add(new DockTool("长截图", "↕", () => SwitchCapture(startLongShot)));
        overflow.Add(new DockTool("录屏", "●", () => SwitchCapture(startRecording)));
        overflow.Add(Tool("水印", "水", AnnotationTool.Watermark));
        overflow.Add(Tool("路径标签", "⌁", AnnotationTool.PathTag));

        var style = toolbarStyle;
        bool showsConfirmLabel = style switch
        {
            ActionsBarStyle.LiquidGlass => availWidth >= 340,
            ActionsBarStyle.SplitIslands or ActionsBarStyle.DualTier or ActionsBarStyle.Precision => availWidth >= 320,
            ActionsBarStyle.CompactMinimal => false,
            _ => false
        };

        List<DockTool> visibleTools;
        List<DockTool> visibleActions;
        List<DockTool> hidden;
        bool hasExpandToggle = false;

        if (style == ActionsBarStyle.CompactMinimal && !minimalToolbarExpanded)
        {
            AnnotationTool[] coreTools = [AnnotationTool.Arrow, AnnotationTool.Rectangle, AnnotationTool.Text, AnnotationTool.Mosaic];
            string[] coreActionTitles = ["贴图", "文字识别", "保存"];
            int maxCore = Math.Max(2, (int)((availWidth - 200) / 32));
            visibleTools = tools.Where(t => t.Tool is { } k && coreTools.Contains(k)).Take(Math.Min(4, maxCore)).ToList();
            int remain = Math.Max(0, maxCore - visibleTools.Count);
            visibleActions = actions.Where(a => coreActionTitles.Contains(a.Title)).Take(remain).ToList();
            var shown = new HashSet<DockTool>(visibleTools.Concat(visibleActions));
            hidden = tools.Concat(actions).Where(item => !shown.Contains(item)).Concat(overflow).ToList();
            hasExpandToggle = hidden.Count > 0;
        }
        else if (style == ActionsBarStyle.DualTier)
        {
            double confirmW = showsConfirmLabel ? 58 : 28;
            double remainingTop = Math.Max(0, availWidth - (16 + 28 + 9 + 28 + 4 + confirmW + 8));
            var pickedActions = new HashSet<DockTool>();
            double usedTop = 0;
            foreach (var entry in actions.OrderBy(a => a.Priority))
            {
                double chipW = ActionsBarStyleCatalog.DualTierChipWidth(ActionsBarStyleCatalog.ShortLabel(entry.Title)) + 2;
                if (usedTop + chipW <= remainingTop)
                {
                    pickedActions.Add(entry);
                    usedTop += chipW;
                }
            }
            visibleActions = actions.Where(pickedActions.Contains).ToList();
            int maxAnn = Math.Max(0, (int)((availWidth - 126) / 30));
            visibleTools = tools.Take(maxAnn).ToList();
            var shown = new HashSet<DockTool>(visibleTools.Concat(visibleActions));
            hidden = tools.Concat(actions).Where(item => !shown.Contains(item)).Concat(overflow).ToList();
        }
        else
        {
            double reserved = style switch
            {
                ActionsBarStyle.LiquidGlass => showsConfirmLabel ? 210 : 180,
                ActionsBarStyle.SplitIslands => showsConfirmLabel ? 248 : 206,
                ActionsBarStyle.Precision => showsConfirmLabel ? 252 : 196,
                ActionsBarStyle.CompactMinimal => 226,
                _ => 180
            };
            double pitch = style == ActionsBarStyle.LiquidGlass ? 29 : (style == ActionsBarStyle.CompactMinimal ? 32 : 31);
            int slots = Math.Max(0, (int)((availWidth - reserved) / pitch));
            var visible = tools.Concat(actions).OrderBy(item => item.Priority).Take(slots).ToHashSet();
            visibleTools = tools.Where(visible.Contains).ToList();
            visibleActions = actions.Where(visible.Contains).ToList();
            hidden = tools.Concat(actions).Where(item => !visible.Contains(item)).Concat(overflow).ToList();
            hasExpandToggle = style == ActionsBarStyle.CompactMinimal;
        }

        Button CreateToolButton(DockTool entry)
        {
            var btn = ToolbarStyleChrome.CreateIconButton(entry.Title, entry.Symbol, style, palette, isDarkTheme, entry.Shortcut);
            btn.ToolTipOpening += (_, e) => e.Handled = stylePopup?.IsOpen == true;
            btn.Click += (_, _) => Activate(entry, btn);
            AttachStyleHover(btn, entry);
            dockButtons.Add(btn, entry);
            return btn;
        }

        Button CreateMoreButton()
        {
            var more = ToolbarStyleChrome.CreateIconButton("更多工具与操作", "⌄", style, palette, isDarkTheme);
            more.ToolTipOpening += (_, e) => e.Handled = stylePopup?.IsOpen == true;
            more.Click += (_, _) =>
            {
                CloseStylePopup();
                ShowOverflow(more, hidden);
            };
            more.MouseEnter += (_, _) =>
            {
                var activeOverflow = hidden.FirstOrDefault(item => item.Options && item.Tool is AnnotationTool k &&
                    (selected >= 0 ? items[selected].Tool == k : tool == k));
                if (activeOverflow is not null) ScheduleStyleOpen(activeOverflow, more);
                else ScheduleStyleClose();
            };
            more.MouseLeave += (_, _) => ScheduleStyleClose();
            return more;
        }

        var undoEntry = new DockTool("撤销", "↶", () => TraverseHistory(undo, redo), Shortcut: ShortcutLabel(OperationShortcut.Undo));
        var redoEntry = new DockTool("重做", "↷", () => TraverseHistory(redo, undo), Shortcut: ShortcutLabel(OperationShortcut.Redo));
        undoButton = CreateToolButton(undoEntry);
        redoButton = CreateToolButton(redoEntry);

        var cancelEntry = new DockTool("关闭编辑器", "×", Close);
        var cancelBtn = ToolbarStyleChrome.CreateCancelButton("关闭编辑器", style, palette, isDarkTheme, showsConfirmLabel);
        cancelBtn.Click += (_, _) => Activate(cancelEntry, cancelBtn);
        cancelBtn.Tag = "StyledChromeButton";
        dockButtons.Add(cancelBtn, cancelEntry);

        var confirmEntry = new DockTool(completionTitle, "✓", Confirm, Export: true);
        var confirmBtn = ToolbarStyleChrome.CreateConfirmButton(completionTitle, style, palette, isDarkTheme, showsConfirmLabel);
        confirmBtn.Click += (_, _) => Activate(confirmEntry, confirmBtn);
        confirmBtn.Tag = "StyledChromeButton";
        dockButtons.Add(confirmBtn, confirmEntry);

        bool showsMore = !(style == ActionsBarStyle.CompactMinimal && !minimalToolbarExpanded) && hidden.Count > 0;

        switch (style)
        {
            case ActionsBarStyle.LiquidGlass:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                if (visibleTools.Count > 0)
                {
                    var annPanel = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                    foreach (var entry in visibleTools) annPanel.Children.Add(CreateToolButton(entry));
                    row.Children.Add(ToolbarStyleChrome.WrapAnnotationWell(annPanel, isDarkTheme));
                    row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                }
                row.Children.Add(undoButton);
                row.Children.Add(redoButton);
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                foreach (var entry in visibleActions) row.Children.Add(CreateToolButton(entry));
                if (showsMore) row.Children.Add(CreateMoreButton());
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false, 38);
                shell.Padding = new Thickness(6, 0, 6, 0);
                shell.VerticalAlignment = VerticalAlignment.Center;
                shell.Child = row;
                toolbar.Children.Add(shell);
                break;
            }

            case ActionsBarStyle.SplitIslands:
            {
                var leftRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                foreach (var entry in visibleTools) leftRow.Children.Add(CreateToolButton(entry));
                if (visibleTools.Count > 0) leftRow.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                leftRow.Children.Add(undoButton);
                leftRow.Children.Add(redoButton);
                leftRow.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                foreach (var entry in visibleActions) leftRow.Children.Add(CreateToolButton(entry));
                if (showsMore) leftRow.Children.Add(CreateMoreButton());

                var leftIsland = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false, 38);
                leftIsland.Padding = new Thickness(6, 0, 4, 0);
                leftIsland.Margin = new Thickness(0, 0, 8, 0);
                leftIsland.VerticalAlignment = VerticalAlignment.Center;
                leftIsland.Child = leftRow;
                toolbar.Children.Add(leftIsland);

                var rightRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                rightRow.Children.Add(cancelBtn);
                rightRow.Children.Add(confirmBtn);
                var rightIsland = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false, 38);
                rightIsland.Padding = new Thickness(5, 0, 5, 0);
                rightIsland.VerticalAlignment = VerticalAlignment.Center;
                rightIsland.Child = rightRow;
                toolbar.Children.Add(rightIsland);
                break;
            }

            case ActionsBarStyle.DualTier:
            {
                var deck = new StackPanel { Orientation = Orientation.Vertical };
                var topDock = new DockPanel { Height = 36, Margin = new Thickness(8, 0, 8, 0) };
                var topRight = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                if (visibleActions.Count > 0 || showsMore)
                    topRight.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme, 18));
                topRight.Children.Add(cancelBtn);
                topRight.Children.Add(confirmBtn);
                DockPanel.SetDock(topRight, Dock.Right);
                topDock.Children.Add(topRight);

                var topLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                foreach (var entry in visibleActions)
                {
                    var chip = ToolbarStyleChrome.CreateDualTierChipButton(entry.Title, ActionsBarStyleCatalog.ShortLabel(entry.Title),
                        entry.Symbol, palette, isDarkTheme, entry.Shortcut);
                    chip.ToolTipOpening += (_, e) => e.Handled = stylePopup?.IsOpen == true;
                    chip.Click += (_, _) => Activate(entry, chip);
                    AttachStyleHover(chip, entry);
                    chip.Tag = "DualTierChip";
                    dockButtons.Add(chip, entry);
                    topLeft.Children.Add(chip);
                }
                if (showsMore) topLeft.Children.Add(CreateMoreButton());
                topDock.Children.Add(topLeft);
                deck.Children.Add(topDock);

                var annRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                annRow.Children.Add(new TextBlock
                {
                    Text = "标注",
                    FontSize = 10.5,
                    FontWeight = FontWeights.Medium,
                    Foreground = isDarkTheme ? SnapTheme.Brush(0xffffff, 122) : SnapTheme.Brush(0x0f172a, 115),
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(2, 0, 8, 0)
                });
                foreach (var entry in visibleTools) annRow.Children.Add(CreateToolButton(entry));
                if (visibleTools.Count > 0) annRow.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme, 16));
                annRow.Children.Add(undoButton);
                annRow.Children.Add(redoButton);

                var tray = new Border
                {
                    Height = 34,
                    Padding = new Thickness(8, 0, 8, 0),
                    CornerRadius = new CornerRadius(0, 0, 11, 11),
                    Background = isDarkTheme ? SnapTheme.Brush(0x000000, 68) : SnapTheme.Brush(0x0f172a, 10),
                    BorderBrush = isDarkTheme ? SnapTheme.Brush(0xffffff, 18) : SnapTheme.Brush(0x0f172a, 18),
                    BorderThickness = new Thickness(0, 1, 0, 0),
                    Child = annRow
                };
                deck.Children.Add(tray);

                var shell = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false);
                shell.CornerRadius = new CornerRadius(12);
                shell.VerticalAlignment = VerticalAlignment.Center;
                shell.Child = deck;
                toolbar.Children.Add(shell);
                break;
            }

            case ActionsBarStyle.Precision:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                row.Children.Add(ToolbarStyleChrome.CreatePrecisionGripDots(isDarkTheme));
                foreach (var entry in visibleTools) row.Children.Add(CreateToolButton(entry));
                if (visibleTools.Count > 0) row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                row.Children.Add(undoButton);
                row.Children.Add(redoButton);
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                foreach (var entry in visibleActions) row.Children.Add(CreateToolButton(entry));
                if (showsMore) row.Children.Add(CreateMoreButton());
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false, 38);
                shell.Padding = new Thickness(7, 0, 7, 0);
                shell.VerticalAlignment = VerticalAlignment.Center;
                shell.Child = row;
                toolbar.Children.Add(shell);
                break;
            }

            case ActionsBarStyle.CompactMinimal:
            default:
            {
                var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                foreach (var entry in visibleTools) row.Children.Add(CreateToolButton(entry));
                if (visibleTools.Count > 0) row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme, 16));
                row.Children.Add(undoButton);
                row.Children.Add(redoButton);
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme, 16));
                foreach (var entry in visibleActions) row.Children.Add(CreateToolButton(entry));
                if (showsMore) row.Children.Add(CreateMoreButton());
                if (hasExpandToggle)
                {
                    var toggleBtn = ToolbarStyleChrome.CreateMinimalExpandButton(minimalToolbarExpanded, palette, isDarkTheme);
                    toggleBtn.Click += (_, _) =>
                    {
                        minimalToolbarExpanded = !minimalToolbarExpanded;
                        LayoutToolbar(force: true);
                    };
                    row.Children.Add(toggleBtn);
                }
                row.Children.Add(ToolbarStyleChrome.CreateDivider(style, isDarkTheme, 16));
                row.Children.Add(cancelBtn);
                row.Children.Add(confirmBtn);

                var shell = ToolbarStyleChrome.CreateSurfaceBorder(style, isDarkTheme, floating: false, 38);
                shell.Padding = new Thickness(6, 0, 6, 0);
                shell.VerticalAlignment = VerticalAlignment.Center;
                shell.Child = row;
                toolbar.Children.Add(shell);
                break;
            }
        }

        UpdateButtons();
    }

    private DockTool Tool(string title, string symbol, AnnotationTool kind, bool options = true, int priority = 0) =>
        new(title, symbol, () => PickTool(kind), kind, options, Priority: priority,
            Shortcut: ShortcutLabel(OperationShortcut.ForTool(kind)));

    private void SwitchCapture(Action begin)
    {
        FinishText(save: true);
        begin();
    }

    private void AttachStyleHover(FrameworkElement anchor, DockTool entry)
    {
        if (entry.Options && entry.Tool is not null)
        {
            anchor.MouseEnter += (_, _) => ScheduleStyleOpen(entry, anchor);
            anchor.MouseLeave += (_, _) => ScheduleStyleClose();
        }
        else
        {
            anchor.MouseEnter += (_, _) => ScheduleStyleClose();
        }
    }

    private void CloseStylePopup()
    {
        styleOpenTimer?.Stop();
        styleCloseTimer?.Stop();
        pendingStyleHover = null;
        activeStyleAnchor = null;
        if (stylePopup is not null) stylePopup.IsOpen = false;
    }

    private void ScheduleStyleOpen(DockTool entry, FrameworkElement anchor)
    {
        styleCloseTimer?.Stop();
        if (!entry.Options || entry.Tool is not AnnotationTool kind) return;
        if (stylePopup?.IsOpen == true && stylePopup.Tag is AnnotationTool shown && shown == kind &&
            ReferenceEquals(activeStyleAnchor, anchor))
            return;

        pendingStyleHover = (entry, anchor);
        if (styleOpenTimer is null)
        {
            styleOpenTimer = new DispatcherTimer();
            styleOpenTimer.Tick += (_, _) =>
            {
                styleOpenTimer.Stop();
                if (pendingStyleHover is not { } pending || !IsLoaded) return;
                pendingStyleHover = null;
                if (!pending.Anchor.IsMouseOver || pending.Entry.Tool is not AnnotationTool targetKind) return;
                if (pending.Entry.Export && scanning) return;
                if (stylePopup is not null) stylePopup.IsOpen = false;
                ShowOptions(pending.Anchor, targetKind, pending.Entry.Title);
            };
        }
        styleOpenTimer.Stop();
        styleOpenTimer.Interval = TimeSpan.FromMilliseconds(600);
        styleOpenTimer.Start();
    }

    private void ScheduleStyleClose()
    {
        styleOpenTimer?.Stop();
        pendingStyleHover = null;
        if (stylePopup?.IsOpen != true) return;
        if (styleCloseTimer is null)
        {
            styleCloseTimer = new DispatcherTimer();
            styleCloseTimer.Tick += (_, _) =>
            {
                styleCloseTimer.Stop();
                if (stylePopup?.IsOpen != true) return;
                if (activeStyleAnchor?.IsMouseOver == true) return;
                if (stylePopup.Child is FrameworkElement content && content.IsMouseOver) return;
                if (Mouse.LeftButton == MouseButtonState.Pressed ||
                    HasActivePopupControl(stylePopup.Child))
                {
                    styleCloseTimer.Interval = TimeSpan.FromMilliseconds(220);
                    styleCloseTimer.Start();
                    return;
                }
                CloseStylePopup();
            };
        }
        styleCloseTimer.Stop();
        styleCloseTimer.Interval = TimeSpan.FromMilliseconds(220);
        styleCloseTimer.Start();
    }

    private static bool HasActivePopupControl(DependencyObject? root)
    {
        if (root is null) return false;
        if (Keyboard.FocusedElement is TextBox focused && IsDescendantOf(focused, root)) return true;
        return AnyOpenComboBox(root);
    }

    private static bool AnyOpenComboBox(DependencyObject root)
    {
        if (root is ComboBox combo && combo.IsDropDownOpen) return true;
        int count = VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < count; i++)
            if (AnyOpenComboBox(VisualTreeHelper.GetChild(root, i))) return true;
        return false;
    }

    private static bool IsDescendantOf(DependencyObject? current, DependencyObject ancestor)
    {
        while (current is not null)
        {
            if (ReferenceEquals(current, ancestor)) return true;
            current = current is Visual or System.Windows.Media.Media3D.Visual3D
                ? VisualTreeHelper.GetParent(current)
                : LogicalTreeHelper.GetParent(current);
        }
        return false;
    }

    private Button NewIcon(string label, string symbol, string? shortcut = null)
    {
        var control = ToolbarGlyph.CreateButton(label, symbol, palette, shortcut);
        control.ToolTipOpening += (_, e) => e.Handled = stylePopup?.IsOpen == true;
        return control;
    }

    private void UpdateButtons()
    {
        foreach (Button output in longShotOutputs) output.IsEnabled = !scanning;
        foreach (var (button, entry) in dockButtons)
        {
            button.IsEnabled = !entry.Export || !scanning;
            if (button.Tag is "StyledChromeButton") continue;
            bool highlighted = entry.Tool is AnnotationTool kind &&
                (selected >= 0 ? items[selected].Tool == kind : tool == kind);
            if (button.Tag is "DualTierChip")
            {
                button.Background = highlighted ? SnapTheme.Brush(0x6366f1) : Brushes.Transparent;
                button.Foreground = highlighted ? Brushes.White : (isDarkTheme ? SnapTheme.Brush(0xf4f6fa, 232) : SnapTheme.Brush(0x1e2638));
            }
            else
            {
                ToolbarStyleChrome.ApplyIconSelection(button, entry.Symbol, toolbarStyle, isDarkTheme, highlighted);
            }
        }
        if (undoButton is not null) undoButton.IsEnabled = undo.Count > 0;
        if (redoButton is not null) redoButton.IsEnabled = redo.Count > 0;
    }

    private void Activate(DockTool entry, FrameworkElement anchor)
    {
        CloseStylePopup();
        if (entry.Export && scanning) return;
        entry.Run();
    }

    private void ShowOverflow(Button anchor, List<DockTool> contents)
    {
        var menu = new ContextMenu { PlacementTarget = anchor, Placement = PlacementMode.Top,
            Foreground = palette.Foreground, Background = palette.Panel, BorderBrush = palette.Border };
        foreach (DockTool entry in contents)
        {
            var item = new MenuItem { Header = entry.Title, Icon = ToolbarGlyph.Make(entry.Symbol),
                InputGestureText = entry.Shortcut ?? "",
                IsEnabled = !entry.Export || !scanning };
            item.Click += (_, _) => _ = Dispatcher.BeginInvoke(() => Activate(entry, anchor), DispatcherPriority.Background);
            menu.Items.Add(item);
        }
        menu.IsOpen = true;
    }

    internal void PickTool(AnnotationTool kind)
    {
        FinishText(save: true);
        CancelDrag();
        if (tool == AnnotationTool.Polygon && kind != tool) FinishPolygon();
        if (tool == kind)
        {
            tool = null;
            Select(-1);
            CloseStylePopup();
            RefreshSurface();
            return;
        }
        if (selected >= 0 && items[selected].Tool != kind) Select(-1);
        tool = kind;
        RefreshSurface();
    }

    private AnnotationStyle StyleFor(AnnotationTool kind, int entry) =>
        entry >= 0 && entry < items.Count && items[entry].Tool == kind ? items[entry].Style : CurrentStyle(kind);

    private void SetStyle(AnnotationTool kind, int entry, Func<AnnotationStyle, AnnotationStyle> change, bool record = true)
    {
        AnnotationStyle previous = StyleFor(kind, entry);
        AnnotationStyle next = change(previous);
        if (previous == next) return;
        if (kind != AnnotationTool.Privacy || entry < 0)
        {
            styles[kind] = next;
            if (kind != AnnotationTool.Privacy) MarkToolStylesDirty(persistNow: record);
        }
        if (kind == AnnotationTool.Privacy && entry < 0 && record) RememberPrivacyAppearance(next);
        if (entry >= 0 && entry < items.Count && items[entry].Tool == kind)
        {
            if (record) Remember();
            items[entry] = items[entry] with { Style = next };
        }
        if (inlineTag is not null && inlineTag.Tool == kind)
        {
            inlineTag = inlineTag with { Style = next };
            UpdateInlineAutoBounds();
            PositionTextBox();
        }
        RefreshSurface();
    }

    private void ShowOptions(FrameworkElement anchor, AnnotationTool kind, string title)
    {
        int target = selected >= 0 && items[selected].Tool == kind ? selected : -1;
        AnnotationStyle style = StyleFor(kind, target);
        var stack = new StackPanel { Margin = new Thickness(13), Width = kind is AnnotationTool.Privacy or AnnotationTool.Mosaic ? 302 : 294 };
        var header = new DockPanel { Margin = new Thickness(0, 0, 0, 7) };
        if (kind == AnnotationTool.Privacy && openRules is not null)
        {
            var rules = OptionAction("规则与模型", openRules, closePopup: true);
            DockPanel.SetDock(rules, Dock.Right);
            header.Children.Add(rules);
        }
        header.Children.Add(new TextBlock { Text = kind == AnnotationTool.Privacy ? title : $"{title}样式",
            FontSize = 13, FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center, Foreground = palette.Foreground });
        stack.Children.Add(header);
        if (kind == AnnotationTool.Privacy)
            stack.Children.Add(new TextBlock { Text = "拖动打码。点已有打码块可移动、缩放或删除。",
                Foreground = palette.Muted, FontSize = 11, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 7) });
        var box = new Border
        {
            Background = palette.Panel, BorderBrush = palette.Border, BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(11), Child = stack,
            Margin = new Thickness(8), Effect = new DropShadowEffect { BlurRadius = 14, ShadowDepth = 2, Opacity = 0.22 }
        };
        box.MouseEnter += (_, _) => styleCloseTimer?.Stop();
        box.MouseLeave += (_, _) => ScheduleStyleClose();
        activeStyleAnchor = anchor;
        var popup = new Popup
        {
            PlacementTarget = anchor,
            Placement = PlacementMode.Top,
            VerticalOffset = -8,
            StaysOpen = true,
            AllowsTransparency = true,
            PopupAnimation = SystemParameters.ClientAreaAnimation ? PopupAnimation.Fade : PopupAnimation.None,
            Child = box,
            Tag = kind
        };
        popup.Closed += (_, _) =>
        {
            if (ReferenceEquals(stylePopup, popup)) activeStyleAnchor = null;
        };
        stylePopup = popup;
        if (kind == AnnotationTool.Crop)
        {
            stack.Children.Add(Segments(new[] { (0d, "自由"), (1d, "1:1"), (4d / 3, "4:3"), (16d / 9, "16:9"), (9d / 16, "9:16") },
                cropRatio, value =>
                {
                    cropRatio = value;
                    if (value > 0)
                    {
                        Remember();
                        crop = FitCrop(crop ?? canvas.ImageRect, 0, 0);
                        RefreshSurface();
                    }
                    stylePopup.IsOpen = false;
                }));
            stack.Children.Add(OptionAction("去除底部留白", TrimBottomMargin, closePopup: true));
            stylePopup.IsOpen = true;
            return;
        }

        void Range(string title, double low, double high, double value, Func<AnnotationStyle, double, AnnotationStyle> change,
            double step = 1, Func<double, string>? format = null)
        {
            string FormatValue(double v) => format is not null ? format(v) : v.ToString("0.##");
            var text = new TextBlock
            {
                Text = title,
                MinWidth = 69,
                Margin = new Thickness(0, 0, 8, 0),
                VerticalAlignment = VerticalAlignment.Center,
                Foreground = palette.Foreground
            };
            var number = new TextBlock
            {
                Text = FormatValue(value),
                MinWidth = 36,
                Margin = new Thickness(8, 0, 0, 0),
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
                TextAlignment = TextAlignment.Right,
                FontFamily = new FontFamily("Consolas"),
                FontSize = 11.5,
                Foreground = palette.Muted
            };
            var slider = new Slider
            {
                Minimum = low,
                Maximum = high,
                Value = value,
                TickFrequency = step,
                IsSnapToTickEnabled = true,
                IsMoveToPointEnabled = true,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 2, 0, 2)
            };
            AutomationProperties.SetName(slider, title);
            bool dragging = false;
            DocumentState? before = null;
            slider.AddHandler(Thumb.DragStartedEvent, new DragStartedEventHandler((_, _) =>
            {
                dragging = true;
                if (target >= 0) before = Snapshot();
            }));
            slider.AddHandler(Thumb.DragCompletedEvent, new DragCompletedEventHandler((_, _) =>
            {
                if (before is not null && !before.Items.SequenceEqual(items)) Remember(before);
                before = null;
                dragging = false;
                FlushToolStyles();
                UpdateButtons();
            }));
            slider.ValueChanged += (_, args) =>
            {
                SetStyle(kind, target, last => change(last, args.NewValue), !dragging);
                number.Text = FormatValue(args.NewValue);
            };
            var row = new DockPanel { Margin = new Thickness(0, 3, 0, 3) };
            DockPanel.SetDock(number, Dock.Right);
            DockPanel.SetDock(text, Dock.Left);
            row.Children.Add(number);
            row.Children.Add(text);
            row.Children.Add(slider);
            stack.Children.Add(row);
        }

        void OpacityCard(string title, double value, Func<AnnotationStyle, double, AnnotationStyle> change)
        {
            static string PercentText(double v) => $"{(int)Math.Round(v * 100)}%";
            var percent = new TextBlock
            {
                Text = PercentText(value),
                FontFamily = new FontFamily("Consolas"),
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                Foreground = palette.Foreground,
                VerticalAlignment = VerticalAlignment.Center
            };
            var badge = new Border
            {
                Background = palette.Hover,
                CornerRadius = new CornerRadius(5),
                Padding = new Thickness(6, 1.5, 6, 1.5),
                VerticalAlignment = VerticalAlignment.Center,
                Child = percent
            };
            var topLine = new DockPanel { Margin = new Thickness(0, 0, 0, 4) };
            DockPanel.SetDock(badge, Dock.Right);
            topLine.Children.Add(badge);
            topLine.Children.Add(new TextBlock
            {
                Text = title,
                FontSize = 11.5,
                Foreground = palette.Muted,
                VerticalAlignment = VerticalAlignment.Center
            });

            var slider = new Slider
            {
                Minimum = 0.1,
                Maximum = 1.0,
                Value = value,
                TickFrequency = 0.05,
                IsSnapToTickEnabled = true,
                IsMoveToPointEnabled = true,
                VerticalAlignment = VerticalAlignment.Center
            };
            AutomationProperties.SetName(slider, title);
            bool dragging = false;
            DocumentState? before = null;
            slider.AddHandler(Thumb.DragStartedEvent, new DragStartedEventHandler((_, _) =>
            {
                dragging = true;
                if (target >= 0) before = Snapshot();
            }));
            slider.AddHandler(Thumb.DragCompletedEvent, new DragCompletedEventHandler((_, _) =>
            {
                if (before is not null && !before.Items.SequenceEqual(items)) Remember(before);
                before = null;
                dragging = false;
                FlushToolStyles();
                UpdateButtons();
            }));
            slider.ValueChanged += (_, args) =>
            {
                SetStyle(kind, target, last => change(last, args.NewValue), !dragging);
                percent.Text = PercentText(args.NewValue);
            };

            var content = new StackPanel();
            content.Children.Add(topLine);
            content.Children.Add(slider);
            stack.Children.Add(new Border
            {
                Background = palette.SettingsCard,
                BorderBrush = palette.Border,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 7, 10, 6),
                Margin = new Thickness(0, 8, 0, 0),
                Child = content
            });
        }

        var colorOptions = new StackPanel();
        bool editsSecondColor = false;

        void Choice<T>(string name, T value, (T Value, string Label)[] entries,
            Func<AnnotationStyle, T, AnnotationStyle> change, bool segmented = false)
        {
            if (segmented)
            {
                stack.Children.Add(Labeled(name, Segments(entries, value, picked =>
                {
                    SetStyle(kind, target, last => change(last, picked));
                    if (name is "形状" or "背景") BuildColors();
                })));
                return;
            }
            int current = Array.FindIndex(entries, item => EqualityComparer<T>.Default.Equals(item.Value, value));
            var combo = new ComboBox { ItemsSource = entries.Select(item => item.Label), SelectedIndex = current,
                MaxHeight = 26, MaxDropDownHeight = 250 };
            combo.SelectionChanged += (_, _) =>
            {
                if (combo.SelectedIndex >= 0) SetStyle(kind, target, last => change(last, entries[combo.SelectedIndex].Value));
            };
            stack.Children.Add(Labeled(name, combo));
        }

        void Flag(string label, bool value, Func<AnnotationStyle, bool, AnnotationStyle> change)
        {
            var check = new CheckBox { Content = label, IsChecked = value, Margin = new Thickness(0, 4, 12, 4), Foreground = palette.Foreground };
            check.Click += (_, _) => SetStyle(kind, target, last => change(last, check.IsChecked == true));
            stack.Children.Add(check);
        }

        if (kind is AnnotationTool.Arrow or AnnotationTool.Rectangle or AnnotationTool.Ellipse or AnnotationTool.Line or
            AnnotationTool.Pen or AnnotationTool.Highlight or AnnotationTool.Polygon or AnnotationTool.Magnifier or AnnotationTool.PathTag)
        {
            Range("线宽", 1, 20, style.LineWidth, (last, value) => last with { LineWidth = value });
            if (kind != AnnotationTool.Highlight)
                Choice("线型", style.Pattern, new[] { (StrokePattern.Solid, "实线"), (StrokePattern.Dash, "虚线"),
                    (StrokePattern.Dot, "点线") }, (last, value) => last with { Pattern = value }, segmented: true);
        }
        if (kind is AnnotationTool.Rectangle or AnnotationTool.Ellipse or AnnotationTool.Polygon)
            Choice("形状", style.Fill, new[] { (ShapeFill.Outline, "描边"), (ShapeFill.Fill, "填充"),
                (ShapeFill.Both, "描边＋填充") }, (last, value) => last with { Fill = value }, segmented: true);
        if (kind == AnnotationTool.Rectangle)
            Range("圆角", 0, 40, style.CornerRadius, (last, value) => last with { CornerRadius = value });
        if (kind == AnnotationTool.Arrow)
            Choice("箭头", style.Arrow, new[] { (ArrowHead.Solid, "实心"), (ArrowHead.Hollow, "空心"),
                (ArrowHead.Open, "线条") }, (last, value) => last with { Arrow = value }, segmented: true);
        if (kind is AnnotationTool.Text or AnnotationTool.Watermark or AnnotationTool.Number)
        {
            Range("字号", 8, 96, style.FontSize, (last, value) => last with { FontSize = value });
            Choice("字体", style.FontFamily, InstalledFonts.Value, (last, value) => last with { FontFamily = value });
            if (kind == AnnotationTool.Text)
            {
                var formats = new UniformGrid { Rows = 1, Columns = 4 };
                void Format(string name, string mark, bool current, Func<AnnotationStyle, bool, AnnotationStyle> change)
                {
                    var button = OptionAction(mark);
                    button.FontSize = 12;
                    button.ToolTip = name;
                    AutomationProperties.SetName(button, name);
                    void StyleButton()
                    {
                        button.Background = current ? palette.Primary : palette.Hover;
                        button.Foreground = current ? palette.PrimaryForeground : palette.Foreground;
                    }
                    button.Click += (_, _) => { current = !current; SetStyle(kind, target, last => change(last, current)); StyleButton(); };
                    StyleButton();
                    formats.Children.Add(button);
                }
                Format("加粗", "B", style.Bold, (last, value) => last with { Bold = value });
                Format("斜体", "𝑰", style.Italic, (last, value) => last with { Italic = value });
                Format("下划线", "U̲", style.Underline, (last, value) => last with { Underline = value });
                Format("删除线", "S̶", style.Strikethrough, (last, value) => last with { Strikethrough = value });
                stack.Children.Add(Labeled("样式", formats));
                Choice("对齐", style.Alignment, new[] { (TextAlignment.Left, "左"), (TextAlignment.Center, "居中"),
                    (TextAlignment.Right, "右") }, (last, value) => last with { Alignment = value }, segmented: true);
                Choice("背景", style.TextBackground is null ? 0 : style.RoundedBackground ? 2 : 1,
                    new[] { (0, "无"), (1, "矩形"), (2, "圆角") }, (last, value) => last with
                    {
                        TextBackground = value == 0 ? null : last.TextBackground ?? Color.FromArgb(184, 255, 255, 255),
                        RoundedBackground = value == 2
                    }, segmented: true);
            }
            else
            {
                Flag("加粗", style.Bold, (last, value) => last with { Bold = value });
                Flag("斜体", style.Italic, (last, value) => last with { Italic = value });
            }
        }
        if (kind == AnnotationTool.Number)
        {
            Choice("序号格式", style.Number, new[] { (NumberStyle.Arabic, "1, 2, 3"), (NumberStyle.Circled, "①, ②, ③"),
                (NumberStyle.Lowercase, "a, b, c"), (NumberStyle.Uppercase, "A, B, C") }, (last, value) => last with { Number = value });
            Flag("空心徽标", style.NumberOutlined, (last, value) => last with { NumberOutlined = value });
            var nextBox = new TextBox
            {
                Text = NextNumber().ToString(CultureInfo.InvariantCulture),
                Width = 48, Height = 24, HorizontalContentAlignment = HorizontalAlignment.Center,
                VerticalContentAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 4, 0)
            };
            void ApplyNext(int value)
            {
                SetNextNumber(value);
                nextBox.Text = NextNumber().ToString(CultureInfo.InvariantCulture);
            }
            nextBox.LostFocus += (_, _) =>
            {
                if (int.TryParse(nextBox.Text.Trim(), out int parsed)) ApplyNext(parsed);
                else nextBox.Text = NextNumber().ToString(CultureInfo.InvariantCulture);
            };
            nextBox.PreviewKeyDown += (_, ke) =>
            {
                if (ke.Key == Key.Enter && int.TryParse(nextBox.Text.Trim(), out int parsed))
                {
                    ke.Handled = true;
                    ApplyNext(parsed);
                }
            };
            var nextRow = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            var minus = OptionAction("−", () => ApplyNext(NextNumber() - 1));
            var plus = OptionAction("+", () => ApplyNext(NextNumber() + 1));
            var resetNext = OptionAction("重置", () => { ResetNextNumber(); nextBox.Text = NextNumber().ToString(CultureInfo.InvariantCulture); });
            resetNext.Margin = new Thickness(6, 0, 0, 0);
            nextRow.Children.Add(minus);
            nextRow.Children.Add(nextBox);
            nextRow.Children.Add(plus);
            nextRow.Children.Add(resetNext);
            stack.Children.Add(Labeled("下一编号", nextRow));
        }
        if (kind == AnnotationTool.Watermark)
        {
            Choice("水印内容", style.Watermark, new[] { (WatermarkContent.Text, "文字"), (WatermarkContent.DateTime, "日期和时间"),
                (WatermarkContent.Date, "仅日期"), (WatermarkContent.Image, "图片") }, (last, value) => last with { Watermark = value });
            stack.Children.Add(OptionAction("选择 PNG 图片…", () =>
            {
                if (Images.OpenImage(pngOnly: true) is { } logo)
                    SetStyle(kind, target, last => last with { Watermark = WatermarkContent.Image, Logo = logo });
            }, closePopup: true));
            Range("角度", -90, 90, style.Angle, (last, value) => last with { Angle = value }, step: 5);
            Flag("平铺", style.Tiled, (last, value) => last with { Tiled = value });
        }
        if (kind == AnnotationTool.Magnifier)
            Choice("倍率", style.Zoom, new[] { (1.5, "1.5×"), (2d, "2×"), (3d, "3×"), (4d, "4×"), (6d, "6×") },
                (last, value) => last with { Zoom = value });
        if (kind is AnnotationTool.Privacy or AnnotationTool.Mosaic)
        {
            AddMaskStyles(stack, kind, target, style);
            stylePopup.Closed += (_, _) =>
            {
                if (kind == AnnotationTool.Privacy && target < 0 && CurrentStyle(kind) != privacyAppearance)
                    RememberPrivacyAppearance(CurrentStyle(kind));
            };
        }
        if (kind == AnnotationTool.Mosaic && detectMosaic is not null)
        {
            Flag("自动识别人脸", style.DetectFaces, (last, value) => last with { DetectFaces = value });
            Flag("自动识别文字", style.DetectText, (last, value) => last with { DetectText = value });
        }
        if (kind == AnnotationTool.Privacy)
        {
            stack.Children.Add(new Border { Background = palette.Border, Height = 1, Margin = new Thickness(0, 7, 0, 6) });
            var controls = new WrapPanel();
            var scan = OptionAction("扫描图片", () => scanPrivacy(source), closePopup: true);
            scan.IsEnabled = !scanning;
            scan.Background = new SolidColorBrush(Color.FromRgb(0, 110, 238));
            scan.Foreground = Brushes.White;
            controls.Children.Add(scan);
            if (scanCroppedText is not null || scanText is not null || scanCroppedImage is not null || scanImage is not null)
            {
                bool configured = isAiConfigured?.Invoke() != false;
                var ai = OptionAction(configured ? "AI 补查 ⌄" : "AI 补查");
                ai.IsEnabled = !scanning;
                var choices = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 3, 0, 0),
                    Visibility = Visibility.Collapsed };
                if (scanCroppedImage is not null)
                    choices.Children.Add(OptionAction("图片定位", () => Export(image => scanCroppedImage(image, PixelCrop), forReview: true), closePopup: true));
                else if (scanImage is not null)
                    choices.Children.Add(OptionAction("图片定位", () => Export(scanImage, includeCrop: false, forReview: true), closePopup: true));
                if (scanCroppedText is not null)
                    choices.Children.Add(OptionAction("仅文字", () => Export(image => scanCroppedText(image, PixelCrop), forReview: true), closePopup: true));
                else if (scanText is not null)
                    choices.Children.Add(OptionAction("仅文字", () => Export(scanText, includeCrop: false, forReview: true), closePopup: true));
                ai.Click += (_, _) =>
                {
                    if (!configured)
                    {
                        if (stylePopup is not null) stylePopup.IsOpen = false;
                        openRules?.Invoke();
                        return;
                    }
                    choices.Visibility = choices.Visibility == Visibility.Visible ? Visibility.Collapsed : Visibility.Visible;
                };
                controls.Children.Add(ai);
                stack.Children.Add(controls);
                stack.Children.Add(choices);
            }
            else stack.Children.Add(controls);
        }
        if (kind is not (AnnotationTool.Privacy or AnnotationTool.Mosaic or AnnotationTool.Spotlight or AnnotationTool.Magnifier))
        {
            BuildColors();
            stack.Children.Add(colorOptions);
        }
        if (kind is not (AnnotationTool.Privacy or AnnotationTool.Mosaic or AnnotationTool.Magnifier))
            OpacityCard(kind == AnnotationTool.Highlight ? "高亮强度" : "整体不透明度", style.Opacity,
                (last, value) => last with { Opacity = value });

        stylePopup.IsOpen = true;

        void BuildColors()
        {
            colorOptions.Children.Clear();
            var current = StyleFor(kind, target);
            bool text = kind == AnnotationTool.Text, shape = kind is AnnotationTool.Rectangle or AnnotationTool.Ellipse or AnnotationTool.Polygon;
            bool both = (text && current.TextBackground.HasValue) || (shape && current.Fill == ShapeFill.Both);
            bool secondary = (shape && current.Fill == ShapeFill.Fill) || (both && editsSecondColor);
            if (both)
            {
                colorOptions.Children.Add(Segments(new[] { (false, text ? "文字" : "描边"),
                    (true, text ? "背景" : "填充") }, editsSecondColor, value =>
                {
                    editsSecondColor = value;
                    BuildColors();
                }));
            }
            Color color = !secondary ? current.Color : text ? current.TextBackground ?? current.Color :
                current.FillColor ?? (current.Fill == ShapeFill.Both ? Color.FromArgb((byte)(current.Color.A / 4), current.Color.R,
                    current.Color.G, current.Color.B) : current.Color);
            AddColors(colorOptions, color, (picked, record) => SetStyle(kind, target, last => !secondary
                ? last with { Color = picked }
                : text ? last with { TextBackground = picked } : last with { FillColor = picked }, record),
                target, preserveFavoriteOpacity: secondary);
        }
    }

    private FrameworkElement Segments<T>((T Value, string Label)[] entries, T selected, Action<T> pick)
    {
        var rail = new UniformGrid { Rows = 1, Columns = entries.Length, Margin = new Thickness(0, 2, 0, 3) };
        var values = new List<(Button Button, T Value)>();
        foreach (var (value, label) in entries)
        {
            var button = OptionAction(label);
            button.Margin = new Thickness(1);
            button.Click += (_, _) => { selected = value; pick(value); RefreshSelection(); };
            rail.Children.Add(button);
            values.Add((button, value));
        }
        RefreshSelection();
        return rail;

        void RefreshSelection()
        {
            foreach (var (button, value) in values)
            {
                bool active = EqualityComparer<T>.Default.Equals(selected, value);
                button.Background = active ? palette.Primary : palette.Hover;
                button.Foreground = active ? palette.PrimaryForeground : palette.Foreground;
            }
        }
    }

    private Button OptionAction(string title, Action? run = null, bool closePopup = false)
    {
        var button = new Button { Content = title, Margin = new Thickness(0, 2, 6, 2), Padding = new Thickness(8, 3, 8, 3),
            Foreground = palette.Foreground, Background = palette.Hover, BorderBrush = palette.Border, Cursor = Cursors.Hand };
        button.Click += (_, _) =>
        {
            if (closePopup && stylePopup is not null) stylePopup.IsOpen = false;
            run?.Invoke();
        };
        return button;
    }


    private FrameworkElement Labeled(string label, FrameworkElement control)
    {
        var result = new DockPanel { Margin = new Thickness(0, 4, 0, 4) };
        var text = new TextBlock { Text = label, Width = 69, VerticalAlignment = VerticalAlignment.Center, Foreground = palette.Foreground };
        result.Children.Add(text);
        result.Children.Add(control);
        AutomationProperties.SetName(control, label);
        return result;
    }

    private void AddColors(Panel container, Color current, Action<Color, bool> set, int target,
        bool preserveFavoriteOpacity, bool supportsOpacity = true, bool showFavorites = true)
    {
        var swatches = new List<(Button Button, Color Color)>();
        if (showFavorites)
        {
            var row = new WrapPanel { Margin = new Thickness(0, 3, 0, 5) };
            foreach (Color color in new[] { Color.FromRgb(255, 59, 48), Color.FromRgb(255, 149, 0),
                         Color.FromRgb(255, 204, 0), Color.FromRgb(52, 199, 89), Color.FromRgb(0, 122, 255),
                         Color.FromRgb(175, 82, 222), Colors.Black, Colors.White })
            {
                var button = NewIcon($"颜色 {Hex(color)}", "");
                button.Width = 27;
                button.Height = 28;
                button.Content = new Ellipse { Fill = AnnotationDrawing.Brush(color), Width = 19, Height = 19,
                    Stroke = palette.Border, StrokeThickness = 1 };
                swatches.Add((button, color));
                row.Children.Add(button);
            }
            container.Children.Add(row);
        }

        var panel = new StackPanel { Margin = new Thickness(10, 8, 10, 7) };
        container.Children.Add(new Border { Background = palette.SettingsCard, BorderBrush = palette.Border,
            BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(8), Child = panel });
        var valueLine = new StackPanel { Orientation = Orientation.Horizontal };
        var preview = new Border { Width = 30, Height = 26, CornerRadius = new CornerRadius(5),
            BorderThickness = new Thickness(1), BorderBrush = palette.Border, Margin = new Thickness(0, 0, 8, 0) };
        valueLine.Children.Add(preview);
        var hex = new TextBox { Width = 94, FontFamily = new FontFamily("Consolas"), Padding = new Thickness(6, 3, 6, 3),
            Foreground = palette.Foreground, Background = palette.Hover, BorderBrush = palette.Border };
        AutomationProperties.SetName(hex, "十六进制颜色");
        valueLine.Children.Add(hex);
        panel.Children.Add(valueLine);

        var spectrum = new LinearGradientBrush { StartPoint = new Point(0, 0.5), EndPoint = new Point(1, 0.5) };
        for (int angle = 0; angle <= 360; angle += 30)
            spectrum.GradientStops.Add(new GradientStop(HueColor(angle, byte.MaxValue), angle / 360d));
        var hue = new Border { Background = spectrum, Height = 10, Margin = new Thickness(0, 9, 0, 8),
            CornerRadius = new CornerRadius(5), Focusable = true, Cursor = Cursors.Hand, ToolTip = "色相" };
        AutomationProperties.SetName(hue, "色相");
        panel.Children.Add(hue);

        bool changing = false;
        DocumentState? gestureStart = null;
        var alpha = new Slider { Minimum = 0, Maximum = 1, TickFrequency = 0.01, Value = current.A / 255d,
            Margin = new Thickness(8, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, IsMoveToPointEnabled = true, ToolTip = "颜色不透明度" };
        AutomationProperties.SetName(alpha, "颜色不透明度");
        var alphaPercent = new TextBlock
        {
            Text = $"{(int)Math.Round(current.A / 255d * 100)}%",
            FontFamily = new FontFamily("Consolas"),
            FontSize = 11,
            Foreground = palette.Muted,
            MinWidth = 34,
            Margin = new Thickness(6, 0, 0, 0),
            TextAlignment = TextAlignment.Right,
            VerticalAlignment = VerticalAlignment.Center
        };
        if (supportsOpacity)
        {
            var alphaRow = new DockPanel { Margin = new Thickness(0, 2, 0, 0) };
            var alphaLabel = new TextBlock { Text = "颜色不透明度", Foreground = palette.Muted,
                VerticalAlignment = VerticalAlignment.Center, FontSize = 11 };
            DockPanel.SetDock(alphaLabel, Dock.Left);
            DockPanel.SetDock(alphaPercent, Dock.Right);
            alphaRow.Children.Add(alphaLabel);
            alphaRow.Children.Add(alphaPercent);
            alphaRow.Children.Add(alpha);
            panel.Children.Add(alphaRow);
        }
        void BeginGesture()
        {
            if (!changing && target >= 0) gestureStart = Snapshot();
            changing = true;
        }
        void EndGesture()
        {
            if (gestureStart is not null && !gestureStart.Items.SequenceEqual(items)) Remember(gestureStart);
            gestureStart = null;
            changing = false;
            FlushToolStyles();
            UpdateButtons();
        }
        void ReadColor()
        {
            string color = hex.Text.Trim().TrimStart('#');
            if (color.Length == 3)
                color = string.Concat(color.SelectMany(c => new[] { c, c }));
            if ((color.Length == 6 || supportsOpacity && color.Length == 8) &&
                uint.TryParse(color, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out uint rgba))
            {
                byte a = color.Length == 8 ? (byte)rgba : supportsOpacity ? current.A : byte.MaxValue;
                if (color.Length == 8) rgba >>= 8;
                Apply(Color.FromArgb(a, (byte)(rgba >> 16), (byte)(rgba >> 8), (byte)rgba), record: true);
            }
            else hex.Text = Hex(current);
        }
        hex.KeyDown += (_, args) =>
        {
            if (args.Key != Key.Enter) return;
            ReadColor();
            args.Handled = true;
        };
        hex.LostKeyboardFocus += (_, _) => ReadColor();
        hue.MouseLeftButtonDown += (_, e) =>
        {
            hue.Focus();
            hue.CaptureMouse();
            BeginGesture();
            SetHue(e.GetPosition(hue).X);
        };
        hue.MouseMove += (_, e) =>
        {
            if (hue.IsMouseCaptured && e.LeftButton == MouseButtonState.Pressed) SetHue(e.GetPosition(hue).X);
        };
        hue.MouseLeftButtonUp += (_, _) => hue.ReleaseMouseCapture();
        hue.LostMouseCapture += (_, _) => { if (changing) EndGesture(); };
        hue.KeyDown += (_, e) =>
        {
            if (e.Key is not (Key.Left or Key.Right or Key.Up or Key.Down)) return;
            var color = System.Drawing.Color.FromArgb(current.R, current.G, current.B);
            double angle = color.GetHue() + (e.Key is Key.Right or Key.Up ? 3 : -3);
            Apply(HueColor(Math.Clamp(angle, 0, 360), current.A), record: true);
            e.Handled = true;
        };
        foreach (var (button, color) in swatches)
            button.Click += (_, _) => Apply(preserveFavoriteOpacity ?
                Color.FromArgb(current.A, color.R, color.G, color.B) : color, record: true);
        alpha.AddHandler(Thumb.DragStartedEvent, new DragStartedEventHandler((_, _) => BeginGesture()));
        alpha.AddHandler(Thumb.DragCompletedEvent, new DragCompletedEventHandler((_, _) => EndGesture()));
        alpha.ValueChanged += (_, args) =>
        {
            byte channel = (byte)Math.Round(args.NewValue * 255);
            if (channel != current.A)
                Apply(Color.FromArgb(channel, current.R, current.G, current.B), record: !changing);
        };
        UpdateVisual();

        void SetHue(double x) => Apply(HueColor(Math.Clamp(x / Math.Max(1, hue.ActualWidth), 0, 1) * 360, current.A), record: false);
        static string Hex(Color color) => color.A == byte.MaxValue ? $"#{color.R:X2}{color.G:X2}{color.B:X2}" :
            $"#{color.R:X2}{color.G:X2}{color.B:X2}{color.A:X2}";
        void Apply(Color color, bool record)
        {
            if (color != current)
            {
                current = color;
                set(color, record);
            }
            UpdateVisual();
        }
        void UpdateVisual()
        {
            hex.Text = Hex(current);
            preview.Background = AnnotationDrawing.Brush(current);
            alpha.Value = current.A / 255d;
            alphaPercent.Text = $"{(int)Math.Round(current.A / 255d * 100)}%";
            foreach (var (button, color) in swatches)
                button.Background = color.R == current.R && color.G == current.G && color.B == current.B
                    ? palette.Hover : Brushes.Transparent;
        }
    }

    private static Color HueColor(double angle, byte opacity)
    {
        double segment = angle % 360 / 60;
        const double brightness = 0.95, saturation = 0.85;
        double chroma = brightness * saturation;
        double x = chroma * (1 - Math.Abs(segment % 2 - 1));
        var (r, g, b) = (int)segment switch
        {
            0 => (chroma, x, 0d), 1 => (x, chroma, 0d), 2 => (0d, chroma, x),
            3 => (0d, x, chroma), 4 => (x, 0d, chroma), _ => (chroma, 0d, x)
        };
        double offset = brightness - chroma;
        byte Channel(double value) => (byte)Math.Round((value + offset) * 255);
        return Color.FromArgb(opacity, Channel(r), Channel(g), Channel(b));
    }

    private void AddMaskStyles(Panel container, AnnotationTool kind, int target, AnnotationStyle style)
    {
        var tiles = new UniformGrid { Columns = 3, Margin = new Thickness(0, 1, 0, 4) };
        List<(MaskStyle? Mask, bool Blur, string Label)> options =
        [
            (MaskStyle.Frosted, false, "液态磨砂"), (MaskStyle.Mosaic, false, "极光像素砖"),
            (MaskStyle.Halftone, false, "半调波点"), (MaskStyle.Stripes, false, "编织斜纹"),
            (MaskStyle.Wave, false, "丝绒波纹"), (MaskStyle.Graphite, false, "胶囊黑曜"),
            (MaskStyle.Erase, false, "同色擦除"), (MaskStyle.Mist, false, "雾白"), (MaskStyle.Solid, false, "自选色")
        ];
        if (kind == AnnotationTool.Mosaic)
        {
            options.Insert(0, (null, true, "模糊"));
            options.Insert(0, (null, false, "马赛克"));
        }
        var buttons = new List<(Button Button, Image Preview, MaskStyle? Mask, bool Blur)>();
        var config = new StackPanel();
        foreach (var (mask, blur, label) in options)
        {
            var layout = new StackPanel { Margin = new Thickness(3) };
            var image = new Image { Width = 90, Height = 56, Stretch = Stretch.Fill };
            image.Clip = new RectangleGeometry(new Rect(0, 0, 90, 56), 5, 5);
            layout.Children.Add(image);
            layout.Children.Add(new TextBlock { Text = label, Foreground = palette.Foreground,
                HorizontalAlignment = HorizontalAlignment.Center, FontSize = 11, Margin = new Thickness(0, 3, 0, 0) });
            var button = new Button { Content = layout, Margin = new Thickness(1), ToolTip = label, Cursor = Cursors.Hand,
                BorderThickness = new Thickness(0), Padding = new Thickness(0), Template = ToolbarGlyph.IconTemplate(palette) };
            AutomationProperties.SetName(button, label);
            button.Click += (_, _) =>
            {
                SetStyle(kind, target, last =>
                {
                    if (kind != AnnotationTool.Mosaic) return last with { Mask = mask, MosaicBlur = blur };
                    if (mask is null)
                        return last with { Mask = null, MosaicBlur = blur,
                            BlockSize = last.Mask is null ? last.BlockSize : defaults.BlockSize };
                    if (last.Mask is not null) return last with { Mask = mask, MosaicBlur = false };
                    return last with { Mask = mask, MosaicBlur = false, BlockSize = privacyAppearance.BlockSize,
                        Color = privacyAppearance.Color };
                });
                RefreshSelection();
            };
            tiles.Children.Add(button);
            buttons.Add((button, image, mask, blur));
        }
        container.Children.Add(tiles);
        container.Children.Add(config);

        void DrawSamples()
        {
            AnnotationStyle value = StyleFor(kind, target);
            foreach (var (button, image, mask, blur) in buttons)
            {
                button.Background = value.Mask == mask && value.MosaicBlur == blur
                    ? AnnotationDrawing.Brush(Color.FromRgb(0, 122, 255), 0.18) : Brushes.Transparent;
                image.Source = RedactionStylePreview.Render(value with { Mask = mask, MosaicBlur = blur });
            }
        }

        void RefreshSelection()
        {
            DrawSamples();
            config.Children.Clear();
            AnnotationStyle value = StyleFor(kind, target);
            if (value.Mask == MaskStyle.Solid)
            {
                AddColors(config, Color.FromRgb(value.Color.R, value.Color.G, value.Color.B), (color, record) =>
                {
                    SetStyle(kind, target, last => last with { Color = color }, record);
                    DrawSamples();
                }, target, preserveFavoriteOpacity: false, supportsOpacity: false, showFavorites: false);
            }
            else if (value.Mask is null or MaskStyle.Mosaic or MaskStyle.Halftone or MaskStyle.Stripes or MaskStyle.Wave)
            {
                bool classic = value.Mask is null;
                string title = value.Mask switch
                {
                    MaskStyle.Mosaic => "砖块大小",
                    MaskStyle.Halftone => "波点间距",
                    MaskStyle.Stripes => "斜纹间距",
                    MaskStyle.Wave => "波纹密度",
                    _ => "强度"
                };
                var slider = new Slider { Minimum = classic ? 2 : 3, Maximum = classic ? 64 : 24,
                    TickFrequency = classic ? 2 : 1, IsSnapToTickEnabled = true, Value = value.BlockSize };
                bool dragging = false;
                DocumentState? before = null;
                slider.AddHandler(Thumb.DragStartedEvent, new DragStartedEventHandler((_, _) =>
                { dragging = true; if (target >= 0) before = Snapshot(); }));
                slider.AddHandler(Thumb.DragCompletedEvent, new DragCompletedEventHandler((_, _) =>
                {
                    if (before is not null && !before.Items.SequenceEqual(items)) Remember(before);
                    if (kind == AnnotationTool.Privacy && target < 0 && CurrentStyle(kind) != privacyAppearance)
                        RememberPrivacyAppearance(CurrentStyle(kind));
                    dragging = false;
                    before = null;
                    UpdateButtons();
                }));
                var number = new TextBlock { Text = slider.Value.ToString("0"), Foreground = palette.Muted,
                    MinWidth = 23, VerticalAlignment = VerticalAlignment.Center, TextAlignment = TextAlignment.Right };
                var control = new DockPanel();
                DockPanel.SetDock(number, Dock.Right);
                control.Children.Add(number);
                control.Children.Add(slider);
                slider.ValueChanged += (_, e) =>
                {
                    number.Text = e.NewValue.ToString("0");
                    SetStyle(kind, target, last => last with { BlockSize = (int)e.NewValue }, !dragging);
                    DrawSamples();
                };
                config.Children.Add(Labeled(title, control));
            }
            if (value.Mask is not null)
            {
                var stampToggle = new CheckBox
                {
                    Content = "导出保留脱敏印章",
                    IsChecked = value.ShowMaskLabel,
                    Foreground = palette.Foreground,
                    FontSize = 11.5,
                    Margin = new Thickness(2, 6, 2, 2),
                    ToolTip = "开启后在导出图片中也保留极简类型印章（如 🔒 密钥）；默认仅在编辑时悬浮提示"
                };
                void OnStampToggled(object? _, RoutedEventArgs __)
                {
                    bool show = stampToggle.IsChecked == true;
                    SetStyle(kind, target, last => last with { ShowMaskLabel = show });
                    if (target < 0)
                    {
                        for (int i = 0; i < items.Count; i++)
                            if (items[i].IsPrivacyMask)
                                items[i] = items[i] with { Style = items[i].Style with { ShowMaskLabel = show } };
                        RefreshSurface();
                    }
                    DrawSamples();
                }
                stampToggle.Checked += OnStampToggled;
                stampToggle.Unchecked += OnStampToggled;
                config.Children.Add(stampToggle);
            }
        }

        RefreshSelection();
    }
}
