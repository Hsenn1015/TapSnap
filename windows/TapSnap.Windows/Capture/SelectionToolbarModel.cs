using System;
using System.Collections.Generic;
using System.Linq;

namespace TapSnap.Windows;

internal enum CaptureAction { Edit, Copy, Confirm, QuickCapture, QuickOcr, Save, Pin, LongShot, Record, Privacy, Text, Barcode, Table, Translation, QuickTranslate, Formula, Print, HorizontalLongShot }
internal enum AnnotationTool
{
    Arrow, Rectangle, Ellipse, Line, Pen, Text, Mosaic, Highlight, Number, Polygon,
    Spotlight, Eraser, Magnifier, Watermark, PathTag, Privacy, Crop
}

/// 截图底部操作栏（框选悬浮工具栏与编辑器底栏）的 5 套视觉风格（与 macOS 端对齐）。
internal enum ActionsBarStyle
{
    LiquidGlass,
    SplitIslands,
    DualTier,
    Precision,
    CompactMinimal
}

internal sealed record StyledToolbarLayout(
    ToolbarItem[] Tools,
    ToolbarItem[] Outputs,
    ToolbarItem[] More,
    ActionsBarStyle Style,
    bool ShowsConfirmLabel,
    bool IsExpanded,
    bool HasExpandToggle)
{
    public bool IsTwoRowDeck => Style == ActionsBarStyle.DualTier && Tools.Length > 0;
    public bool ShowsMoreMenuButton => !(Style == ActionsBarStyle.CompactMinimal && !IsExpanded) && More.Length > 0;
}

internal static class ActionsBarStyleCatalog
{
    internal static readonly ActionsBarStyle[] All =
    [
        ActionsBarStyle.LiquidGlass,
        ActionsBarStyle.SplitIslands,
        ActionsBarStyle.DualTier,
        ActionsBarStyle.Precision,
        ActionsBarStyle.CompactMinimal
    ];

    internal static string Key(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.LiquidGlass => "liquidGlass",
        ActionsBarStyle.SplitIslands => "splitIslands",
        ActionsBarStyle.DualTier => "dualTier",
        ActionsBarStyle.Precision => "precision",
        ActionsBarStyle.CompactMinimal => "compactMinimal",
        _ => "liquidGlass"
    };

    internal static string DisplayName(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.LiquidGlass => "液态玻璃浮岛",
        ActionsBarStyle.SplitIslands => "分体双岛 Dock",
        ActionsBarStyle.DualTier => "精致双层工作台",
        ActionsBarStyle.Precision => "光学精密仪表",
        ActionsBarStyle.CompactMinimal => "极简折叠胶囊",
        _ => "液态玻璃浮岛"
    };

    internal static string Summary(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.LiquidGlass => "全胶囊毛玻璃 + 镜面顶光描边 + 内嵌标注微槽 + 钴蓝确认胶囊",
        ActionsBarStyle.SplitIslands => "工具岛与确认岛独立分离，留白轻盈，右侧确认带 ⏎ 按键提示",
        ActionsBarStyle.DualTier => "上排高频模式配短中文标签，下排沉底标注工具带，宽度更短适配小选区",
        ActionsBarStyle.Precision => "阳极哑光机身 + 1px 锐利倒角 + 橙色 LED 激活点 + ESC/COPY 键帽",
        ActionsBarStyle.CompactMinimal => "轻薄通透胶囊，默认仅留高频核心按钮，点击「+」原地展开全部工具",
        _ => "全胶囊毛玻璃 + 镜面顶光描边 + 内嵌标注微槽 + 钴蓝确认胶囊"
    };

    internal static double BarHeight(ActionsBarStyle style) => style switch
    {
        ActionsBarStyle.DualTier => 74,
        ActionsBarStyle.CompactMinimal => 42,
        _ => 44
    };

    internal static ActionsBarStyle Parse(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return ActionsBarStyle.LiquidGlass;
        string trimmed = raw.Trim();
        foreach (var style in All)
        {
            if (string.Equals(trimmed, Key(style), StringComparison.OrdinalIgnoreCase) ||
                string.Equals(trimmed, style.ToString(), StringComparison.OrdinalIgnoreCase) ||
                string.Equals(trimmed, DisplayName(style), StringComparison.Ordinal))
                return style;
        }
        return ActionsBarStyle.LiquidGlass;
    }

    internal static string ShortConfirmTitle(string raw, ActionsBarStyle style)
    {
        string stripped = raw
            .Replace("⏎", "", StringComparison.Ordinal)
            .Replace("↵", "", StringComparison.Ordinal)
            .Split(' ', StringSplitOptions.RemoveEmptyEntries)
            .FirstOrDefault() ?? "";
        if (style == ActionsBarStyle.Precision)
        {
            if (stripped.Contains("复制", StringComparison.Ordinal)) return "COPY";
            if (stripped.Contains("保存", StringComparison.Ordinal)) return "SAVE";
            if (stripped.Contains("编辑", StringComparison.Ordinal)) return "EDIT";
            if (stripped.Contains("完成", StringComparison.Ordinal)) return "DONE";
            return "OK";
        }
        if (stripped.Contains("保存并复制", StringComparison.Ordinal)) return "保存";
        if (stripped.Contains("检查后", StringComparison.Ordinal))
        {
            if (stripped.Contains("保存", StringComparison.Ordinal)) return "保存";
            if (stripped.Contains("复制", StringComparison.Ordinal)) return "复制";
        }
        if (stripped.Length == 0) return "完成";
        return stripped.Length <= 3 ? stripped : stripped[..2];
    }

    internal static string ShortLabel(ToolbarItem item) => item.Tool switch
    {
        AnnotationTool.Privacy => "隐私",
        AnnotationTool.Crop => "裁剪",
        AnnotationTool.Text => "文字",
        AnnotationTool.Mosaic => "马赛克",
        AnnotationTool.Highlight => "高亮",
        AnnotationTool.Number => "序号",
        AnnotationTool.Spotlight => "聚光",
        AnnotationTool.Eraser => "橡皮",
        AnnotationTool.Magnifier => "放大",
        AnnotationTool.Watermark => "水印",
        AnnotationTool.PathTag => "路径",
        _ => item.Action switch
        {
            CaptureAction.LongShot => "长截",
            CaptureAction.HorizontalLongShot => "横截",
            CaptureAction.Record => "录屏",
            CaptureAction.Edit => "编辑",
            CaptureAction.Copy => "复制",
            CaptureAction.Pin => "贴图",
            CaptureAction.Save => "保存",
            CaptureAction.Print => "打印",
            CaptureAction.Text => "OCR",
            CaptureAction.Translation => "翻译",
            CaptureAction.Barcode => "扫码",
            CaptureAction.Table => "表格",
            CaptureAction.Formula => "公式",
            _ => ShortLabel(item.Title)
        }
    };

    internal static string ShortLabel(string title)
    {
        string clean = title.Replace("↵", "", StringComparison.Ordinal).Trim();
        return clean switch
        {
            "长截图" => "长截",
            "横向长截" => "横截",
            "隐私打码" => "隐私",
            "文字识别" => "OCR",
            "二维码／条码" => "扫码",
            "表格识别" => "表格",
            "公式识别" => "公式",
            "文字标注" => "文字",
            "路径标签" => "路径",
            _ when clean.StartsWith("编辑", StringComparison.Ordinal) => "编辑",
            _ when clean.Length <= 3 => clean,
            _ => clean[..2]
        };
    }

    internal static double DualTierChipWidth(string shortLabel)
    {
        if (shortLabel.Length <= 2) return 52;
        if (shortLabel.Length == 3) return 58;
        return 66;
    }
}

internal sealed record ToolbarItem(string Title, string Symbol, AnnotationTool? Tool = null, CaptureAction Action = CaptureAction.Edit)
{
    public string Id => Tool is { } tool ? $"tool:{tool}" : $"action:{Action}";
}

internal static class SelectionToolbarModel
{
    internal static readonly IReadOnlyDictionary<AnnotationTool, char> ToolKeys = new Dictionary<AnnotationTool, char>
    {
        [AnnotationTool.Arrow] = 'A',
        [AnnotationTool.Rectangle] = 'R',
        [AnnotationTool.Ellipse] = 'O',
        [AnnotationTool.Line] = 'L',
        [AnnotationTool.Pen] = 'B',
        [AnnotationTool.Text] = 'T',
        [AnnotationTool.Mosaic] = 'M',
        [AnnotationTool.Highlight] = 'H',
        [AnnotationTool.Number] = 'N',
        [AnnotationTool.Polygon] = 'P',
        [AnnotationTool.Spotlight] = 'S',
        [AnnotationTool.Eraser] = 'E',
        [AnnotationTool.Magnifier] = 'G',
        [AnnotationTool.Watermark] = 'W',
        [AnnotationTool.PathTag] = 'U',
        [AnnotationTool.Privacy] = 'D',
        [AnnotationTool.Crop] = 'C',
    };

    internal static readonly ToolbarItem[] DrawingTools = [
        new("箭头", "↗", AnnotationTool.Arrow), new("矩形", "□", AnnotationTool.Rectangle),
        new("椭圆", "○", AnnotationTool.Ellipse), new("直线", "╱", AnnotationTool.Line),
        new("画笔", "✎", AnnotationTool.Pen), new("文字标注", "T", AnnotationTool.Text),
        new("马赛克", "▦", AnnotationTool.Mosaic), new("荧光笔", "▱", AnnotationTool.Highlight),
        new("序号", "#", AnnotationTool.Number), new("多边形", "⬠", AnnotationTool.Polygon),
        new("聚光灯", "◐", AnnotationTool.Spotlight), new("橡皮擦", "◇", AnnotationTool.Eraser),
        new("放大镜", "⌕", AnnotationTool.Magnifier)
    ];
    private static readonly ToolbarItem[] Modes = [
        new("长截图", "↕", Action: CaptureAction.LongShot), new("横向长截", "↔", Action: CaptureAction.HorizontalLongShot),
        new("录屏", "●", Action: CaptureAction.Record)
    ];
    private static readonly ToolbarItem Edit = new("编辑 ↵", "edit");
    private static readonly ToolbarItem Copy = new("复制", "▢", Action: CaptureAction.Copy);
    private static readonly ToolbarItem Privacy = new("隐私打码", "shield", AnnotationTool.Privacy);
    private static readonly ToolbarItem Crop = new("裁剪", "⌗", AnnotationTool.Crop);
    private static readonly ToolbarItem Pin = new("贴图", "pin", Action: CaptureAction.Pin);
    private static readonly ToolbarItem Save = new("保存", "↓", Action: CaptureAction.Save);
    private static readonly ToolbarItem Print = new("打印", "⎙", Action: CaptureAction.Print);
    private static readonly ToolbarItem Text = new("文字识别", "⌑", Action: CaptureAction.Text);
    private static readonly ToolbarItem[] Other = [
        new("翻译", "译", Action: CaptureAction.Translation), new("二维码／条码", "码", Action: CaptureAction.Barcode),
        new("表格识别", "表", Action: CaptureAction.Table), new("公式识别", "ƒ", Action: CaptureAction.Formula),
        new("水印", "水", AnnotationTool.Watermark), new("路径标签", "⌁", AnnotationTool.PathTag)
    ];
    internal static readonly ToolbarItem[] EditableTools = [.. DrawingTools, Privacy, Crop, .. Other.Where(item => item.Tool.HasValue)];
    internal static readonly ToolbarItem[] AvailableActions = [.. DrawingTools, .. Modes, Edit, Privacy, Crop, Pin, Save, Print, Text, .. Other];

    // Two dividers, outer padding, More, Cancel and Confirm use fixed space.
    internal static int Slots(double width) => Math.Max(0, (int)((width - 30) / 29) - 3);

    /// 普通框选工具栏主确认按钮标题：随自动保存、自动复制与隐私检查动态同步。
    internal static string ConfirmationTitle(bool autoCopy, bool autoSave, bool autoPrivacy)
    {
        if (autoCopy && autoSave) return autoPrivacy ? "检查后保存并复制" : "保存并复制";
        if (!autoCopy && autoSave) return autoPrivacy ? "检查后保存" : "保存";
        return autoPrivacy ? "检查后复制" : "复制";
    }

    internal static ToolbarItem[] PinnedActions(IEnumerable<string> identifiers) =>
        identifiers.Select(id => Array.Find(AvailableActions, item => item.Id == id)).OfType<ToolbarItem>().Distinct().ToArray();

    internal static (ToolbarItem[] Tools, ToolbarItem[] Outputs, ToolbarItem[] More) Layout(
        int slots, bool copyOnConfirm, string[]? pinned = null)
    {
        if (copyOnConfirm && pinned is not null)
        {
            var chosen = PinnedActions(pinned);
            return ([], chosen.Take(slots).ToArray(), [.. chosen.Skip(slots), .. AvailableActions.Except(chosen)]);
        }

        var outputs = new List<ToolbarItem>(Modes);
        if (copyOnConfirm) outputs.Add(Edit);
        outputs.Add(Privacy);
        outputs.Add(Crop);
        outputs.Add(Pin);
        if (!copyOnConfirm) outputs.Add(Copy);
        outputs.Add(Save);
        outputs.Add(Print);
        outputs.Add(Text);
        var priority = outputs.Where(i => Modes.Contains(i) || i == Edit)
            .Concat(DrawingTools.Take(4)).Concat(outputs.Where(i => i.Action is CaptureAction.Copy or CaptureAction.Pin or CaptureAction.Save))
            .Concat(DrawingTools.Skip(4)).Concat(outputs).Distinct().Take(slots).ToHashSet();
        return (DrawingTools.Where(priority.Contains).ToArray(), outputs.Where(priority.Contains).ToArray(),
                DrawingTools.Concat(outputs).Where(i => !priority.Contains(i)).Concat(Other).ToArray());
    }

    private static readonly AnnotationTool[] MinimalCoreTools =
        [AnnotationTool.Arrow, AnnotationTool.Rectangle, AnnotationTool.Text, AnnotationTool.Mosaic];
    private static readonly CaptureAction[] MinimalCoreOutputs =
        [CaptureAction.Pin, CaptureAction.Text, CaptureAction.Save];

    /// 按视觉风格与可用宽度计算悬浮工具栏的分组布局（供 5 套风格共用）。
    internal static StyledToolbarLayout LayoutForStyle(
        double availableWidth,
        bool copyOnConfirm,
        ActionsBarStyle style,
        bool isExpanded = false,
        string[]? pinned = null)
    {
        bool showsConfirmLabel = style switch
        {
            ActionsBarStyle.LiquidGlass => availableWidth >= 320,
            ActionsBarStyle.SplitIslands or ActionsBarStyle.DualTier or ActionsBarStyle.Precision => availableWidth >= 300,
            ActionsBarStyle.CompactMinimal => false,
            _ => false
        };

        if (style == ActionsBarStyle.CompactMinimal && !isExpanded)
        {
            var full = Layout(AvailableActions.Length, copyOnConfirm, pinned);
            ToolbarItem[] coreTools;
            ToolbarItem[] coreOutputs;
            if (copyOnConfirm && pinned is not null)
            {
                coreTools = [];
                int maxCore = Math.Max(0, Math.Min(5, (int)((availableWidth - 130) / 32)));
                coreOutputs = full.Outputs.Take(maxCore).ToArray();
            }
            else
            {
                var preferredTools = full.Tools.Where(t => t.Tool is { } k && MinimalCoreTools.Contains(k)).ToArray();
                if (preferredTools.Length == 0) preferredTools = full.Tools.Take(4).ToArray();
                var preferredOutputs = full.Outputs.Where(o => o.Tool is null && MinimalCoreOutputs.Contains(o.Action)).ToArray();
                if (preferredOutputs.Length == 0) preferredOutputs = full.Outputs.Take(3).ToArray();

                int maxSlots = Math.Max(1, (int)((availableWidth - 140) / 32));
                var chosen = preferredTools.Take(Math.Min(4, maxSlots)).ToList();
                int remain = Math.Max(0, maxSlots - chosen.Count);
                var chosenOut = preferredOutputs.Take(remain).ToArray();
                coreTools = chosen.ToArray();
                coreOutputs = chosenOut;
            }
            var shown = new HashSet<ToolbarItem>(coreTools.Concat(coreOutputs));
            var hidden = full.Tools.Concat(full.Outputs).Where(item => !shown.Contains(item)).Concat(full.More).ToArray();
            return new StyledToolbarLayout(coreTools, coreOutputs, hidden, style, false, false, hidden.Length > 0);
        }

        if (style == ActionsBarStyle.DualTier)
        {
            var full = Layout(AvailableActions.Length, copyOnConfirm, pinned);
            double confirmW = showsConfirmLabel ? 58 : 28;
            double fixedTopRight = 8 + 28 + 9 + 28 + 4 + confirmW + 12;
            double remainingTop = Math.Max(0, availableWidth - fixedTopRight);

            // 优先保留高频输出：长截/横截/录屏/编辑/贴图/OCR/翻译/隐私/保存
            var orderedOutputs = full.Outputs
                .OrderBy(item => item.Action switch
                {
                    CaptureAction.LongShot => 0,
                    CaptureAction.HorizontalLongShot => 1,
                    CaptureAction.Record => 2,
                    CaptureAction.Edit => 3,
                    CaptureAction.Pin => 4,
                    CaptureAction.Text => 5,
                    CaptureAction.Save => 6,
                    CaptureAction.Copy => 4,
                    _ when item.Tool == AnnotationTool.Privacy => 7,
                    _ => 10
                })
                .ToArray();
            var pickedOutputs = new HashSet<ToolbarItem>();
            double usedTop = 0;
            foreach (var item in orderedOutputs)
            {
                double chipW = ActionsBarStyleCatalog.DualTierChipWidth(ActionsBarStyleCatalog.ShortLabel(item)) + 2;
                if (usedTop + chipW <= remainingTop)
                {
                    pickedOutputs.Add(item);
                    usedTop += chipW;
                }
            }
            var visibleOutputs = full.Outputs.Where(pickedOutputs.Contains).ToArray();

            int maxAnn = Math.Max(0, (int)((availableWidth - 54) / 30));
            var visibleTools = full.Tools.Take(maxAnn).ToArray();
            var visibleSet = new HashSet<ToolbarItem>(visibleTools.Concat(visibleOutputs));
            var hidden = full.Tools.Concat(full.Outputs).Where(i => !visibleSet.Contains(i)).Concat(full.More).ToArray();
            return new StyledToolbarLayout(visibleTools, visibleOutputs, hidden, style, showsConfirmLabel, isExpanded, false);
        }

        double chromeReserved = style switch
        {
            ActionsBarStyle.LiquidGlass => showsConfirmLabel ? 60 : 30,
            ActionsBarStyle.SplitIslands => showsConfirmLabel ? 92 : 52,
            ActionsBarStyle.Precision => showsConfirmLabel ? 98 : 44,
            ActionsBarStyle.CompactMinimal => 62,
            _ => 30
        };
        double slotPitch = style switch
        {
            ActionsBarStyle.LiquidGlass => 29,
            ActionsBarStyle.SplitIslands or ActionsBarStyle.Precision => 31,
            ActionsBarStyle.CompactMinimal => 32,
            _ => 29
        };
        int fixedButtons = style == ActionsBarStyle.CompactMinimal ? 4 : 3;
        int slots = Math.Max(0, (int)((availableWidth - chromeReserved) / slotPitch) - fixedButtons);
        var standard = Layout(slots, copyOnConfirm, pinned);
        bool hasToggle = style == ActionsBarStyle.CompactMinimal;
        return new StyledToolbarLayout(standard.Tools, standard.Outputs, standard.More, style, showsConfirmLabel, isExpanded, hasToggle);
    }
}
