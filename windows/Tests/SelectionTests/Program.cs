using System.Drawing;
using System.Text.Json;
using TapSnap.Windows;

EditorPlacementTests.Run();
var leftMonitor = new Rectangle(-2560, -180, 2560, 1440);
var selected = new Rectangle(-1900, 10, 500, 250);
var rightMonitor = new Rectangle(0, 0, 3840, 2160);
Check(SelectionGeometry.Create(new(-1400, 260), new(-1900, 10), leftMonitor) == selected,
    "左侧扩展屏从右下往左上拖动");
Check(SelectionGeometry.OffsetToImage(selected, leftMonitor) == new Rectangle(660, 190, 500, 250),
    "左侧扩展屏负坐标转换成抓屏像素");
Check(SelectionGeometry.Create(new(-45, 360), new(700, 260), leftMonitor) == new Rectangle(-45, 260, 45, 100),
    "框选限制为单块显示器时裁到它的右边缘");
var desktop = Rectangle.Union(leftMonitor, rightMonitor);
var across = Rectangle.FromLTRB(-45, 260, 700, 360);
Check(SelectionGeometry.Create(new(-45, 360), new(700, 260), desktop) == across &&
      SelectionGeometry.Create(new(700, 260), new(-45, 360), desktop) == across, "左右屏双向拖动得到同一物理像素选区");
Check(SelectionGeometry.IsOnDesktop(across, [leftMonitor, rightMonitor]) &&
      SelectionGeometry.IsOnDesktop(selected, [leftMonitor]) &&
      !SelectionGeometry.IsOnDesktop(across, [leftMonitor]) &&
      !SelectionGeometry.IsOnDesktop(new Rectangle(0, -100, 20, 60), [leftMonitor, rightMonitor]),
    "编辑器沿用完整跨屏裁剪，拔掉显示器或裁剪只落在桌面空隙时重新框选");
var above = new Rectangle(300, -1440, 2560, 1440);
var vertical = Rectangle.Union(above, rightMonitor);
Check(SelectionGeometry.Create(new(400, -80), new(520, 100), vertical) == Rectangle.FromLTRB(400, -80, 520, 100),
    "从上屏拖到下屏保留接缝两侧的像素");
Check(SelectionGeometry.Move(across, desktop, -650, 15).Width == across.Width &&
      SelectionGeometry.Resize(across, desktop, 7, -70, 0).Left == -115, "跨屏选区可继续移动和调整边缘");
Check(SelectionGeometry.Create(new(12, 13), new(12, 13), rightMonitor) is null,
    "单击不创建占位选区");
Check(SelectionGeometry.Move(selected, leftMonitor, -1000, -1000) == new Rectangle(-2560, -180, 500, 250),
    "拖动选区遇到显示器边缘保留宽高");
Check(SelectionGeometry.Resize(selected, leftMonitor, 0, -900, -300) == Rectangle.FromLTRB(-2560, -180, -1400, 260),
    "左上控制点只移动左边和上边");
Check(SelectionGeometry.Resize(selected, leftMonitor, 3, 6000, -900) == Rectangle.FromLTRB(-1900, 10, 0, 260),
    "右侧控制点只移动右边");
Check(SelectionGeometry.Resize(selected, leftMonitor, 5, 0, -1000).Height == 2,
    "缩过对边时保留最小有效尺寸");

var laptopWorkArea = new Rectangle(0, 0, 1920, 1040);
var laptopRecording = new Rectangle(280, 150, 1280, 720);
Check(SelectionGeometry.PlaceRecordingControls(laptopWorkArea, laptopRecording, new(244, 58), 5) ==
      new Rectangle(838, 5, 244, 58), "普通屏幕上录屏按钮保留在顶部中央");
var largeWorkArea = new Rectangle(-3840, -2070, 3840, 2070);
var wideRecording = new Rectangle(-3840, -2160, 3840, 1750);
var largeControls = SelectionGeometry.PlaceRecordingControls(largeWorkArea, wideRecording, new(488, 116), 10);
Check(largeWorkArea.Contains(largeControls) && largeControls.Size == new Size(488, 116) &&
      !largeControls.IntersectsWith(wideRecording), "200% 缩放的 4K 副屏上，完整的录屏按钮避开宽选区和任务栏");
var fullHeightRecording = new Rectangle(-3400, -2160, 2800, 2160);
var sideControls = SelectionGeometry.PlaceRecordingControls(largeWorkArea, fullHeightRecording, new(366, 87), 8);
Check(largeWorkArea.Contains(sideControls) && !sideControls.IntersectsWith(fullHeightRecording),
    "150% 缩放时，录满高度的选区旁仍有空间显示录屏按钮");
var fullScreenControls = SelectionGeometry.PlaceRecordingControls(largeWorkArea, largeWorkArea, new(488, 116), 10);
Check(fullScreenControls == new Rectangle(-2164, -2060, 488, 116),
    "录满显示器时，录屏按钮完整地留在录制显示器内");

var controls = new RecordingControlVisibility();
var overBar = new Point(fullScreenControls.Left + 30, fullScreenControls.Top + 20);
var outsideBar = new Point(-1800, -1200);
bool VisibleAt(double time, Point cursor, bool mouseDown = false) =>
    controls.Update(time, fullScreenControls, cursor, mouseDown);
controls.Reveal(0, overBar);
Check(VisibleAt(0, overBar) && !VisibleAt(1.6, overBar) && !VisibleAt(2, overBar),
    "鼠标留在开始按钮上，录屏控制条也会自动隐藏");
Check(!VisibleAt(2.1, outsideBar) && !VisibleAt(2.2, overBar, true) && !VisibleAt(2.5, overBar, true) &&
      !VisibleAt(3, overBar) && !VisibleAt(3.1, outsideBar),
    "拖动和短暂划过不会唤出录屏控制条");
Check(!VisibleAt(4, overBar) && VisibleAt(4.3, overBar) && VisibleAt(4.6, outsideBar) && !VisibleAt(6, outsideBar),
    "悬停唤出，离开后再次隐藏录屏控制条");
controls.Reveal(7, overBar);
Check(VisibleAt(7, outsideBar) && !VisibleAt(9, outsideBar),
    "继续录制后重新计算控制条的显示时间");
Check(!RecordingControlVisibility.CanUseCachedFrame(false, fullScreenControls, largeWorkArea) &&
      !RecordingControlVisibility.CanUseCachedFrame(false, Rectangle.Empty, largeWorkArea),
    "窗口无法排除时，控制条刚隐藏或位置未知也不使用可能含有操作栏的旧帧");
Check(RecordingControlVisibility.CanUseCachedFrame(true, fullScreenControls, largeWorkArea) &&
      RecordingControlVisibility.CanUseCachedFrame(false, sideControls, fullHeightRecording),
    "控制条已被系统排除或位于录制区外时可继续使用原生采集");

foreach (bool copies in new[] { true, false })
foreach (int width in new[] { 240, 396, 760, 1600 })
{
    int slots = SelectionToolbarModel.Slots(width);
    var dock = SelectionToolbarModel.Layout(slots, copies);
    var all = dock.Tools.Concat(dock.Outputs).Concat(dock.More).ToList();
    Check(all.Distinct().Count() == all.Count && dock.Tools.Length + dock.Outputs.Length <= slots &&
        SelectionToolbarModel.DrawingTools.All(all.Contains), "框选工具栏缩窄时完整保留标注工具且不重复");
    Check(dock.Outputs.Take(3).Select(item => item.Action).SequenceEqual(new[] {
        CaptureAction.LongShot, CaptureAction.HorizontalLongShot, CaptureAction.Record }),
        "所有选区的默认工具栏均直接显示纵向长截、横向长截和录屏");
    Check(all.Any(i => i.Action == CaptureAction.Edit && i.Tool == null) == copies &&
          all.Any(i => i.Action == CaptureAction.Copy) != copies, "普通截图以勾选复制，预设或隐私截图保留编辑确认");
}

foreach (AnnotationTool tool in Enum.GetValues<AnnotationTool>())
{
    var shortcut = OperationShortcut.ForTool(tool);
    Check(shortcut is { Default.Modifiers: 0 } && OperationShortcut.Match(shortcut.Default, null)?.Tool == tool,
        $"标注工具 {tool} 的提示和单键绑定一致");
}
Check(OperationShortcut.Match(new(0, 'C'), null)?.Tool == AnnotationTool.Crop &&
      OperationShortcut.Match(new(0, 'T'), null)?.Tool == AnnotationTool.Text &&
      OperationShortcut.Match(new(0, '1'), null) is null, "框选识别裁剪和文字单键，忽略未绑定的键");
Check(OperationShortcut.Match(new(4, 'P'), null)?.Output == CaptureAction.Pin &&
      OperationShortcut.Match(new(0, 'P'), null)?.Tool == AnnotationTool.Polygon, "Shift+P 贴图，单按 P 保留多边形工具");
var oldSettings = JsonSerializer.Deserialize<Settings>("{}")!;
Check(oldSettings.SelectionToolbarActions is null, "旧配置继续采用默认框选工具栏");
oldSettings.SelectionToolbarActions = ["action:Text", "tool:Text", "action:Pin", "action:Record", "action:Text", "unknown", "action:Copy"];
var configured = JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(oldSettings))!;
var custom = SelectionToolbarModel.Layout(3, true, configured.SelectionToolbarActions);
Check(custom.Outputs.Select(item => item.Id).SequenceEqual(new[] { "action:Text", "tool:Text", "action:Pin" }) &&
      custom.More[0].Action == CaptureAction.Record &&
      custom.Outputs.Concat(custom.More).ToHashSet().SetEquals(SelectionToolbarModel.AvailableActions) &&
      custom.Outputs.Length + custom.More.Length == SelectionToolbarModel.AvailableActions.Length,
    "自定义顺序持久化，区分文字识别和文字标注，其余项目收进更多且无重复");
var wide = SelectionToolbarModel.Layout(10, true, configured.SelectionToolbarActions);
Check(wide.Outputs.Any(item => item.Action == CaptureAction.Record) &&
      wide.More.Any(item => item.Action == CaptureAction.LongShot) &&
      wide.More.Any(item => item.Action == CaptureAction.HorizontalLongShot),
    "自定义工具栏优先展示固定的录屏按钮，并在更多里保留两个长截方向");
var minimal = SelectionToolbarModel.Layout(10, true, []);
var presetDock = SelectionToolbarModel.Layout(10, false, configured.SelectionToolbarActions);
Check(minimal.Outputs.Length == 0 && minimal.Tools.Length == 0 &&
      minimal.More.Length == SelectionToolbarModel.AvailableActions.Length &&
      presetDock.Outputs.SequenceEqual(SelectionToolbarModel.Layout(10, false).Outputs),
    "允许只显示固定操作，预设截图保留自己的确认流程");
Check(OperationShortcut.Pin.Binding(oldSettings.OperationHotkeys) == new Hotkey(4, 'P'),
    "旧配置自动使用默认操作键位");
oldSettings.OperationHotkeys = new(OperationShortcut.Defaults) { [OperationShortcut.Pin.Id] = new(0, 'J') };
oldSettings.OperationHotkeys.Remove(OperationShortcut.Copy.Id);
var reloaded = JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(oldSettings))!;
Check(OperationShortcut.Match(new(0, 'J'), reloaded.OperationHotkeys)?.Output == CaptureAction.Pin &&
      OperationShortcut.Match(new(4, 'P'), reloaded.OperationHotkeys) is null &&
      OperationShortcut.Copy.Binding(reloaded.OperationHotkeys) is null &&
      OperationShortcut.Save.Binding(reloaded.OperationHotkeys) == OperationShortcut.Save.Default,
    "自定义键位和清除状态重启后保留");
Check(OperationShortcut.Match(new(6, 'Z'), null) == OperationShortcut.Redo &&
      OperationShortcut.Match(new(2, 0xbb), null) == OperationShortcut.ZoomIn &&
      OperationShortcut.Match(new(2, 0xbb), new Dictionary<string, Hotkey>()) is null,
    "重做和缩放的默认备用键会随清除而停用");
Check(Settings.Defaults().ContainsKey("quickTranslate") &&
      oldSettings.SelectionBorder == "液态玻璃" &&
      oldSettings.RecordClickStyle == "液态玻璃水波" &&
      oldSettings.RecordScrollStyle == "液态滚动胶囊" &&
      Math.Abs(oldSettings.RecordEffectScale - 1.0) < 0.001,
    "新版设置默认值包含截图秒译快捷键与边框和录屏动效配置");

// v0.2.16 同步验证：保存并复制主确认标题、自定义文件命名、防覆盖原子写入、选区 1px 微调/精确宽高与贴底工具栏上翻
Check(SelectionToolbarModel.ConfirmationTitle(true, true, false) == "保存并复制" &&
      SelectionToolbarModel.ConfirmationTitle(true, true, true) == "检查后保存并复制" &&
      SelectionToolbarModel.ConfirmationTitle(false, true, false) == "保存" &&
      SelectionToolbarModel.ConfirmationTitle(false, true, true) == "检查后保存" &&
      SelectionToolbarModel.ConfirmationTitle(true, false, false) == "复制" &&
      SelectionToolbarModel.ConfirmationTitle(true, false, true) == "检查后复制",
    "框选确认按钮标题随自动保存、自动复制与隐私检查动态同步");

var fixedTime = new DateTime(2026, 11, 27, 16, 50, 0);
string stamp = FileNaming.TimestampString(fixedTime);
Check(FileNaming.ResolveFileName(CaptureFileNamingMode.DefaultTimestamp, "", "", "png", null, fixedTime) == $"TapSnap_{stamp}" &&
      FileNaming.ResolveFileName(CaptureFileNamingMode.TimestampOnly, "", "", "png", null, fixedTime) == stamp &&
      FileNaming.ResolveFileName(CaptureFileNamingMode.SourceAppTimestamp, "", "", "png", "Chrome/Beta:1", fixedTime) == $"Chrome-Beta-1_{stamp}" &&
      FileNaming.ResolveFileName(CaptureFileNamingMode.SourceAppTimestamp, "", "", "png", null, fixedTime) == stamp,
    "自定义文件命名支持默认、去前缀、来源应用清洗与空值回退");

string tempNamingDir = Path.Combine(Path.GetTempPath(), "tapsnap-naming-" + Guid.NewGuid().ToString("N"));
try
{
    string f1 = FileNaming.WriteUniqueBytes(tempNamingDir, "TapSnap_2026-11-27_16-50-00", "png", [1, 2, 3]);
    string f2 = FileNaming.WriteUniqueBytes(tempNamingDir, "TapSnap_2026-11-27_16-50-00", "png", [4, 5, 6]);
    string f3 = FileNaming.WriteUniqueBytes(tempNamingDir, "TapSnap_2026-11-27_16-50-00", "png", [7, 8, 9]);
    Check(Path.GetFileName(f1) == "TapSnap_2026-11-27_16-50-00.png" &&
          Path.GetFileName(f2) == "TapSnap_2026-11-27_16-50-00_2.png" &&
          Path.GetFileName(f3) == "TapSnap_2026-11-27_16-50-00_3.png" &&
          File.ReadAllBytes(f1).SequenceEqual(new byte[] { 1, 2, 3 }) &&
          File.ReadAllBytes(f2).SequenceEqual(new byte[] { 4, 5, 6 }) &&
          File.ReadAllBytes(f3).SequenceEqual(new byte[] { 7, 8, 9 }),
        "同秒连续自动保存原子写入不覆盖，按 _2/_3 递增并保留各自内容");

    string seq1 = FileNaming.ResolveFileName(CaptureFileNamingMode.CustomPrefixSequence, "退款/流程:v1", tempNamingDir, "png");
    FileNaming.WriteUniqueBytes(tempNamingDir, seq1, "png", [1]);
    string seq2 = FileNaming.ResolveFileName(CaptureFileNamingMode.CustomPrefixSequence, "退款/流程:v1", tempNamingDir, "png");
    FileNaming.WriteUniqueBytes(tempNamingDir, seq2, "png", [2]);
    string seq3 = FileNaming.ResolveFileName(CaptureFileNamingMode.CustomPrefixSequence, "退款/流程:v1", tempNamingDir, "png");
    Check(seq1 == "退款-流程-v1-001" && seq2 == "退款-流程-v1-002" && seq3 == "退款-流程-v1-003",
        "自定义前缀 + 序号模式清洗非法字符并连续递增");
}
finally { if (Directory.Exists(tempNamingDir)) Directory.Delete(tempNamingDir, true); }

var nudgeBase = new Rectangle(100, 120, 200, 150);
Check(SelectionGeometry.Nudge(nudgeBase, rightMonitor, 1, 0, resize: false) == new Rectangle(101, 120, 200, 150) &&
      SelectionGeometry.Nudge(nudgeBase, rightMonitor, 0, -10, resize: false) == new Rectangle(100, 110, 200, 150) &&
      SelectionGeometry.Nudge(nudgeBase, rightMonitor, 1, 1, resize: true) == new Rectangle(100, 120, 201, 151) &&
      SelectionGeometry.ApplyPixelSize(nudgeBase, rightMonitor, 800, 600) == new Rectangle(100, 120, 800, 600) &&
      SelectionGeometry.ApplyPixelSize(new Rectangle(3700, 2000, 100, 100), rightMonitor, 800, 600) == new Rectangle(3040, 1560, 800, 600),
    "选区支持 1px/10px 方向键微调、Alt 精确缩放及现场输入精确像素宽高");

double flippedTop = SelectionGeometry.PlaceToolbarTop(rimTop: 960, rimBottom: 1004, toolbarHeight: 44,
    availableTop: 0, availableBottom: 1040, showsSizeLabel: true);
double insideTop = SelectionGeometry.PlaceToolbarTop(rimTop: 10, rimBottom: 1020, toolbarHeight: 44,
    availableTop: 0, availableBottom: 1040, showsSizeLabel: true);
Check(flippedTop == 960 - 44 - 28 && insideTop == 1020 - 44 - 10,
    "贴底小选区工具栏优先翻到上方并避开尺寸胶囊，全高选区才退回选区内部");

oldSettings.NamingMode = CaptureFileNamingMode.CustomPrefixSequence;
oldSettings.FileNamePrefix = "演示步骤";
var namingReloaded = JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(oldSettings))!;
Check(namingReloaded.NamingMode == CaptureFileNamingMode.CustomPrefixSequence &&
      namingReloaded.FileNamePrefix == "演示步骤",
    "自定义文件命名模式与前缀持久化正常");

// 自动更新元数据与版本/校验解析测试
Check(UpdateMetadata.IsNewerVersion("0.2.20", "v0.2.21") &&
      UpdateMetadata.IsNewerVersion("0.2.9", "0.10.0") &&
      UpdateMetadata.IsNewerVersion("0.2.21-beta.1", "0.2.21") &&
      !UpdateMetadata.IsNewerVersion("0.2.21", "v0.2.21") &&
      !UpdateMetadata.IsNewerVersion("0.2.21", "0.2.20") &&
      !UpdateMetadata.IsNewerVersion("0.2.21", "0.2.21-beta.1"),
    "SemVer 版本号比较正确处理 v 前缀、多位数及预发布版本");

Check(UpdateMetadata.IsTrustedDownloadUrl("https://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/TapSnap-v0.2.21-windows-x64-Setup.exe") &&
      UpdateMetadata.IsTrustedDownloadUrl("https://objects.githubusercontent.com/github-production-release-asset/test.exe") &&
      !UpdateMetadata.IsTrustedDownloadUrl("http://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/test.exe") &&
      !UpdateMetadata.IsTrustedDownloadUrl("https://evil.example.com/TapSnap.exe"),
    "仅信任 GitHub HTTPS 下载链接");

const string sampleRelease = """
{
  "tag_name": "v0.2.21",
  "html_url": "https://github.com/Hsenn1015/TapSnap/releases/tag/v0.2.21",
  "body": "修复若干体验问题",
  "draft": false,
  "prerelease": false,
  "assets": [
    { "name": "TapSnap-v0.2.21-windows-x64-Setup.exe", "browser_download_url": "https://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/TapSnap-v0.2.21-windows-x64-Setup.exe", "size": 72000000 },
    { "name": "TapSnap-v0.2.21-windows-x64.zip", "browser_download_url": "https://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/TapSnap-v0.2.21-windows-x64.zip", "size": 99000000 },
    { "name": "TapSnap-v0.2.21-windows-arm64-Setup.exe", "browser_download_url": "https://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/TapSnap-v0.2.21-windows-arm64-Setup.exe", "size": 62000000 },
    { "name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/Hsenn1015/TapSnap/releases/download/v0.2.21/SHA256SUMS.txt", "size": 512 }
  ]
}
""";
var parsedX64 = UpdateMetadata.ParseReleaseJson(sampleRelease, "x64");
var parsedArm64 = UpdateMetadata.ParseReleaseJson(sampleRelease, "arm64");
Check(parsedX64 is { Tag: "v0.2.21", InstallerAsset.Name: "TapSnap-v0.2.21-windows-x64-Setup.exe", PortableAsset.Name: "TapSnap-v0.2.21-windows-x64.zip", ChecksumAsset.Name: "SHA256SUMS.txt" } &&
      parsedArm64 is { InstallerAsset.Name: "TapSnap-v0.2.21-windows-arm64-Setup.exe" },
    "GitHub Release JSON 正确按架构匹配安装包、便携包与校验文件");

const string sampleSums = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  TapSnap-v0.2.21-windows-x64-Setup.exe\nfedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *TapSnap-v0.2.21-windows-arm64-Setup.exe\n";
Check(UpdateMetadata.ParseSha256Sums(sampleSums, "TapSnap-v0.2.21-windows-x64-Setup.exe") == "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef" &&
      UpdateMetadata.ParseSha256Sums(sampleSums, "TapSnap-v0.2.21-windows-arm64-Setup.exe") == "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210" &&
      UpdateMetadata.ParseSha256Sums(sampleSums, "missing.exe") is null,
    "SHA256SUMS 校验清单解析支持标准双空格与星号格式");

Check(oldSettings.AutoCheckUpdates, "默认开启自动检查更新");
Check(Settings.Defaults().ContainsKey("gallery") &&
      Math.Abs(oldSettings.HistoryWindowWidth - 690) < 0.01 &&
      Math.Abs(oldSettings.HistoryWindowHeight - 480) < 0.01 &&
      oldSettings.GalleryStyle == "扭绞天然麻绳" &&
      oldSettings.GalleryEdge == "right",
    "剪贴板历史窗口尺寸与侧边垂落画廊默认值正确");

var styleSettings = new Settings
{
    ToolStyles = new Dictionary<string, SavedToolStyle>
    {
        ["Arrow"] = new SavedToolStyle(ColorArgb: 0xFF007AFF, LineWidth: 5, Opacity: 0.5, Pattern: "Dot", Arrow: "Open")
    }
};
var styleRoundTrip = JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(styleSettings))!;
Check(styleRoundTrip.ToolStyles is not null &&
      styleRoundTrip.ToolStyles.TryGetValue("Arrow", out var savedArrow) &&
      savedArrow.ColorArgb == 0xFF007AFF &&
      Math.Abs(savedArrow.LineWidth - 5) < 0.001 &&
      Math.Abs(savedArrow.Opacity - 0.5) < 0.001 &&
      savedArrow.Pattern == "Dot" &&
      savedArrow.Arrow == "Open",
    "Windows 标注工具上次使用样式可正确序列化持久化");

Check(SelectionColorPicker.Format(0x1A, 0x2B, 0x3C, ColorCopyFormat.Hex) == "#1A2B3C" &&
      SelectionColorPicker.Format(0x1A, 0x2B, 0x3C, ColorCopyFormat.Rgb) == "rgb(26, 43, 60)" &&
      SelectionColorPicker.Format(0x1A, 0x2B, 0x3C, ColorCopyFormat.Hsl) == "hsl(210, 40%, 17%)" &&
      SelectionColorPicker.Format(0x1A, 0x2B, 0x3C, ColorCopyFormat.Hsv) == "hsv(210, 57%, 24%)" &&
      SelectionColorPicker.Next(ColorCopyFormat.Hex) == ColorCopyFormat.Rgb &&
      SelectionColorPicker.Next(ColorCopyFormat.Hsv) == ColorCopyFormat.Hex,
    "取色器支持 HEX / RGB / HSL / HSV 格式化与循环切换");

var snapMonitor = new Rectangle(0, 0, 1920, 1080);
var hierarchy = SelectionSnapHierarchy.Build([
    new Rectangle(100, 100, 80, 32),
    new Rectangle(101, 101, 79, 31),
    new Rectangle(80, 80, 400, 300),
    new Rectangle(50, 50, 900, 700)
], snapMonitor, snapMonitor);
Check(hierarchy.Count == 4 &&
      hierarchy[0] == new Rectangle(100, 100, 80, 32) &&
      hierarchy[3] == snapMonitor &&
      SelectionSnapHierarchy.Step(0, hierarchy.Count, +120) == 1 &&
      SelectionSnapHierarchy.Step(3, hierarchy.Count, +120) == 3 &&
      SelectionSnapHierarchy.Step(1, hierarchy.Count, -120) == 0 &&
      SelectionSnapHierarchy.Step(0, hierarchy.Count, -120) == 0,
    "自动吸附层级去重按面积排序，并支持滚轮逐级放大/缩小到全屏");
var spanningWindow = new Rectangle(-1450, 40, 2800, 1200);
Check(SelectionSnapHierarchy.Build([spanningWindow, across], rightMonitor, desktop)
    .SequenceEqual(new[] { across, spanningWindow, rightMonitor }), "吸附到跨屏窗口时保留另一侧的窗口像素");

var detector = new DoubleTapDetector(AppSnapshotTriggerKind.DoubleCtrl);
Check(!detector.Feed(0xA2, isKeyUp: false, 1000, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: true, 1080, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: false, 1200, otherModifiersHeld: false) &&
      detector.Feed(0xA2, isKeyUp: true, 1280, otherModifiersHeld: false),
    "干净双击 Ctrl 触发应用快照");

Check(!detector.Feed(0xA2, isKeyUp: false, 2000, otherModifiersHeld: false) &&
      !detector.Feed(0x43, isKeyUp: false, 2040, otherModifiersHeld: false) &&
      !detector.Feed(0x43, isKeyUp: true, 2070, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: true, 2100, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: false, 2180, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: true, 2240, otherModifiersHeld: false),
    "Ctrl+C 后再轻按 Ctrl 不会误触发应用快照");

Check(!detector.Feed(0xA2, isKeyUp: false, 3000, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: true, 3500, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: false, 3600, otherModifiersHeld: false) &&
      !detector.Feed(0xA2, isKeyUp: true, 3680, otherModifiersHeld: false),
    "长按修饰键超过阈值不会误触发应用快照");

Check(oldSettings.AutoSnapSelection &&
      AppSnapshotCatalog.ParseTrigger(oldSettings.AppSnapshotTrigger) == AppSnapshotTriggerKind.DoubleCtrl &&
      AppSnapshotCatalog.ParseOutput(oldSettings.AppSnapshotOutput) == AppSnapshotOutputKind.Copy,
    "自动吸附与应用快照默认配置正确");

// 录屏成片工作台：画幅偶数尺寸、自动缩放聚类、防重叠插入、相机缓动与 PCM 音频后期处理
var rawStudio = RecordingStudioSettings.Raw;
Check(rawStudio.IsIdentity && rawStudio.IsVideoIdentity, "默认录屏 Studio 配置保持纯原片零开销直通");
var cinemaStudio = rawStudio.ApplyPreset(RecordingStudioPreset.AuroraCinema);
Check(!cinemaStudio.IsIdentity &&
      cinemaStudio.Aspect == RecordingStudioAspect.Landscape16x9 &&
      cinemaStudio.Padding > 0.05 &&
      cinemaStudio.AutoZoomEnabled,
    "极光电影一键预设正确应用画幅、边距与自动缩放");

foreach (RecordingStudioAspect asp in Enum.GetValues<RecordingStudioAspect>())
{
    var (ow, oh) = RecordingStudioMath.OutputSize(asp, 801, 601);
    Check(ow % 2 == 0 && oh % 2 == 0 && ow >= 2 && oh >= 2, $"输出画幅 {asp} 满足 H.264 偶数尺寸");
}

var clicks = new RecordingClickSample[]
{
    new(1.0, 0.30, 0.40),
    new(1.5, 0.34, 0.42),
    new(4.5, 0.78, 0.22)
};
var zoomSegments = RecordingStudioMath.GenerateZoomSegments(clicks, 8.0);
Check(zoomSegments.Length == 2 &&
      zoomSegments[0].End < zoomSegments[1].Start &&
      Math.Abs(zoomSegments[0].FocusX - 0.32) < 0.02,
    "自动缩放聚类将相近点击合并并确保缩放段互不重叠");

var insertedZoom = RecordingStudioMath.InsertNonOverlappingZoom(3.2, 8.0, zoomSegments);
Check(insertedZoom != null && insertedZoom.Start >= zoomSegments[0].End && insertedZoom.End <= zoomSegments[1].Start,
    "手动插入缩放点自动寻找安全空隙不重叠");

var midCam = RecordingStudioMath.EvaluateCamera(
    (zoomSegments[0].Start + zoomSegments[0].End) / 2.0, zoomSegments, true, RecordingZoomEasing.Cinema);
Check(Math.Abs(midCam.Scale - 1.5) < 0.01 && midCam.ActiveSegmentId == zoomSegments[0].Id,
    "自动缩放相机在中段保持默认目标倍率并报告激活段 ID");

byte[] pcm = new byte[8];
// 帧0: L=10000, R=0; 帧1: L=-20000, R=0
pcm[0] = (byte)(10000 & 0xFF); pcm[1] = (byte)((10000 >> 8) & 0xFF);
short neg = -20000;
pcm[4] = (byte)(neg & 0xFF); pcm[5] = (byte)((neg >> 8) & 0xFF);
RecordingAudioPcm.ProcessStereo16(pcm, new RecordingAudioEdits(IsMuted: false, VolumePercent: 200, ConvertToMono: true));
short outL0 = (short)(pcm[0] | (pcm[1] << 8));
short outR0 = (short)(pcm[2] | (pcm[3] << 8));
short outL1 = (short)(pcm[4] | (pcm[5] << 8));
short outR1 = (short)(pcm[6] | (pcm[7] << 8));
Check(outL0 == 10000 && outR0 == 10000 && outL1 == -20000 && outR1 == -20000,
    "音频后期处理正确执行 200% 增益与立体声转单声道");

RecordingAudioPcm.ProcessStereo16(pcm, new RecordingAudioEdits(IsMuted: true));
Check(pcm.All(b => b == 0), "音频静音处理将全部样本清零");

// Tab 一键全屏：默认排除 Windows 任务栏（工作区），再按 Tab 可在工作区与完整屏幕间切换
var fullMonitor = new Rectangle(0, 0, 1920, 1080);
var workWithoutTaskbar = new Rectangle(0, 0, 1920, 1032);
var tabFirst = SelectionGeometry.TabFullScreenRegion(fullMonitor, workWithoutTaskbar);
Check(tabFirst == workWithoutTaskbar, "首次按 Tab 全屏默认排除底部任务栏");
var tabSecond = SelectionGeometry.TabFullScreenRegion(fullMonitor, workWithoutTaskbar, tabFirst);
Check(tabSecond == fullMonitor, "再次按 Tab 切换为含任务栏的完整屏幕");
var tabThird = SelectionGeometry.TabFullScreenRegion(fullMonitor, workWithoutTaskbar, tabSecond);
Check(tabThird == workWithoutTaskbar, "第三次按 Tab 切回不含任务栏的工作区");
var customRect = new Rectangle(100, 100, 500, 400);
Check(SelectionGeometry.TabFullScreenRegion(fullMonitor, workWithoutTaskbar, customRect) == customRect,
    "非全屏自定义选区按 Tab 不会被意外覆盖");
Check(SelectionGeometry.TabFullScreenRegion(fullMonitor, fullMonitor) == fullMonitor,
    "自动隐藏任务栏时按 Tab 选中完整屏幕");

// 预生成点击缩放段但未开启 AutoZoomEnabled 时，保持 1.0× 原画直通
var disabledZoomStudio = rawStudio with { ZoomSegments = zoomSegments, AutoZoomEnabled = false };
var disabledCam = RecordingStudioMath.EvaluateCamera(
    (zoomSegments[0].Start + zoomSegments[0].End) / 2.0,
    disabledZoomStudio.Segments, disabledZoomStudio.AutoZoomEnabled, disabledZoomStudio.ZoomEasing);
Check(disabledZoomStudio.IsVideoIdentity && Math.Abs(disabledCam.Scale - 1.0) < 1e-6,
    "录屏默认关闭自动缩放时即使保留点击候选段仍保持 1.0x 原画直通");

// 5 套底部操作栏视觉风格：解析、布局完整性、极简折叠展开、双层工作台与配置持久化
var defaultStyleSettings = JsonSerializer.Deserialize<Settings>("{}")!;
Check(defaultStyleSettings.ToolbarStyle == ActionsBarStyle.LiquidGlass,
    "旧配置默认启用液态玻璃浮岛底部操作栏风格");
foreach (var style in ActionsBarStyleCatalog.All)
{
    defaultStyleSettings.ToolbarStyle = style;
    var reloadedStyle = JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(defaultStyleSettings))!;
    Check(reloadedStyle.ToolbarStyle == style &&
          ActionsBarStyleCatalog.Parse(ActionsBarStyleCatalog.DisplayName(style)) == style &&
          ActionsBarStyleCatalog.Parse(ActionsBarStyleCatalog.Key(style)) == style,
        $"底部操作栏风格 {ActionsBarStyleCatalog.DisplayName(style)} 支持持久化与多形态解析");

    var styledDock = SelectionToolbarModel.LayoutForStyle(560, copyOnConfirm: true, style: style);
    var styledAll = styledDock.Tools.Concat(styledDock.Outputs).Concat(styledDock.More).ToList();
    Check(styledAll.Distinct().Count() == styledAll.Count &&
          styledAll.ToHashSet().SetEquals(SelectionToolbarModel.AvailableActions),
        $"底部操作栏风格 {style} 布局完整保留所有动作且无重复");
}

var compactCollapsed = SelectionToolbarModel.LayoutForStyle(900, true, ActionsBarStyle.CompactMinimal, isExpanded: false);
var compactExpanded = SelectionToolbarModel.LayoutForStyle(900, true, ActionsBarStyle.CompactMinimal, isExpanded: true);
Check(compactCollapsed.HasExpandToggle && !compactCollapsed.ShowsMoreMenuButton &&
      compactCollapsed.Tools.Length + compactCollapsed.Outputs.Length <
      compactExpanded.Tools.Length + compactExpanded.Outputs.Length &&
      compactExpanded.HasExpandToggle,
    "极简折叠胶囊默认仅展示核心按钮并支持原地展开全部工具");

var dualTierDock = SelectionToolbarModel.LayoutForStyle(520, true, ActionsBarStyle.DualTier);
Check(dualTierDock.IsTwoRowDeck && ActionsBarStyleCatalog.BarHeight(ActionsBarStyle.DualTier) == 74 &&
      dualTierDock.Tools.Length > 0 && dualTierDock.Outputs.Length > 0,
    "精致双层工作台自动将输出动作与标注工具拆分为上下两层");

static void Check(bool passed, string description)
{
    if (!passed) throw new InvalidOperationException(description);
    Console.WriteLine($"通过 {description}");
}
