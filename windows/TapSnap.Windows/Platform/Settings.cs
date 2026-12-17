using System;
using System.Collections.Generic;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace TapSnap.Windows;

internal sealed record CapturePreset(string Name, int X, int Y, int Width, int Height,
    string? SaveFormat = null, bool? AutoSave = null, bool FixedRegion = true, string? MonitorName = null)
{
    public System.Drawing.Rectangle ScreenRegion => new(X, Y, Width, Height);
}

internal sealed record SavedToolStyle(
    uint ColorArgb = 0xFFFF3B30,
    double LineWidth = 3,
    double FontSize = 22,
    double Opacity = 1,
    double CornerRadius = 0,
    string Pattern = "Solid",
    string Fill = "Outline",
    uint? FillColorArgb = null,
    string Arrow = "Solid",
    string FontFamily = "Microsoft YaHei UI",
    bool Bold = false,
    bool Italic = false,
    bool Underline = false,
    bool Strikethrough = false,
    string Alignment = "Left",
    uint? TextBackgroundArgb = null,
    bool RoundedBackground = true,
    double Zoom = 2,
    int BlockSize = 12,
    string? Mask = null,
    bool MosaicBlur = false,
    bool DetectFaces = false,
    bool DetectText = false,
    string Number = "Arabic",
    bool NumberOutlined = false,
    double Angle = -20,
    bool Tiled = false,
    string Watermark = "Text");

internal sealed class Settings
{
    public static string DirectoryPath { get; } = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "TapSnap");
    public static string SettingsPath => Path.Combine(DirectoryPath, "settings.json");
    public static string[] SaveFormats { get; } = ["png", "jpg", "webp", "avif", "heic", "tiff", "bmp", "gif"];

    public Dictionary<string, Hotkey> Hotkeys { get; set; } = Defaults();
    public Dictionary<string, Hotkey>? OperationHotkeys { get; set; }
    public List<CapturePreset> Presets { get; set; } = [];
    public string OutputFolder { get; set; } = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "TapSnap");
    public bool CopyAfterConfirm { get; set; } = true;
    public bool SaveAfterConfirm { get; set; }
    public bool ShutterSound { get; set; } = true;
    public bool DarkTheme { get; set; } = true;
    public string? LastSettingsSection { get; set; }
    public bool PreferPriorityHotkeys { get; set; }
    public double DefaultLineWidth { get; set; } = 3;
    public double DefaultFontSize { get; set; } = 22;
    public int DefaultMosaicBlockSize { get; set; } = 12;
    public bool AutoMosaicFaces { get; set; }
    public string PrivacyMaskStyle { get; set; } = "Frosted";
    public int PrivacyMaskPatternSize { get; set; } = 8;
    public int PrivacyMaskRgb { get; set; } = 0x46566c;
    public bool PrivacyMaskShowsLabel { get; set; }
    public bool HideDesktopIcons { get; set; }
    public bool ShowMagnifier { get; set; } = true;
    public bool ShowSelectionSize { get; set; } = true;
    public bool AutoSnapSelection { get; set; } = true;
    public string AppSnapshotTrigger { get; set; } = nameof(AppSnapshotTriggerKind.DoubleCtrl);
    public string AppSnapshotOutput { get; set; } = nameof(AppSnapshotOutputKind.Copy);
    public bool AllowSelfCapture { get; set; }
    public bool IncludePinsInScreenshots { get; set; }
    public string SelectionBorder { get; set; } = "液态玻璃";
    public string SelectionBorderMotion { get; set; } = "静谧折光";
    public string SelectionBorderPalette { get; set; } = "冰川白晶";
    public string[]? SelectionToolbarActions { get; set; }
    public string SelectionToolbarStyle { get; set; } = "liquidGlass";
    [JsonIgnore]
    public ActionsBarStyle ToolbarStyle
    {
        get => ActionsBarStyleCatalog.Parse(SelectionToolbarStyle);
        set => SelectionToolbarStyle = ActionsBarStyleCatalog.Key(value);
    }
    public string SaveFormat { get; set; } = "png";
    public string FileNamingMode { get; set; } = nameof(CaptureFileNamingMode.DefaultTimestamp);
    public string FileNamePrefix { get; set; } = "";
    [JsonIgnore]
    public CaptureFileNamingMode NamingMode
    {
        get => FileNaming.ParseMode(FileNamingMode);
        set => FileNamingMode = value.ToString();
    }
    public bool LongShotAutoScroll { get; set; } = true;
    public int LongShotStepPixels { get; set; } = 200;
    public int LongShotIntervalMilliseconds { get; set; } = 500;
    public double LongShotOverlap { get; set; } = 0.4;
    public bool ShowDesktopToolbar { get; set; }
    public bool ShowToolBall { get; set; }
    public bool StartAtLogin { get; set; }
    public bool AutoCheckUpdates { get; set; } = true;
    public string? IgnoredUpdateVersion { get; set; }
    public int RecordFrameRate { get; set; } = 30;
    public bool RecordCursor { get; set; } = true;
    public bool RecordMicrophone { get; set; }
    public bool RecordSystemAudio { get; set; }
    public bool RecordCamera { get; set; }
    public bool RecordShowKeys { get; set; }
    public bool RecordShowClicks { get; set; }
    public bool RecordShowScrolls { get; set; }
    public string RecordClickStyle { get; set; } = "液态玻璃水波";
    public string RecordScrollStyle { get; set; } = "液态滚动胶囊";
    public string RecordEffectPalette { get; set; } = "液态冰蓝";
    public double RecordEffectScale { get; set; } = 1.0;
    public int DesktopToolbarX { get; set; } = int.MinValue;
    public int DesktopToolbarY { get; set; } = int.MinValue;
    public int ToolBallX { get; set; } = int.MinValue;
    public int ToolBallY { get; set; } = int.MinValue;
    public double HistoryWindowWidth { get; set; } = 690;
    public double HistoryWindowHeight { get; set; } = 480;
    public int HistoryMaxItems { get; set; } = 50;
    public string GalleryStyle { get; set; } = "扭绞天然麻绳";
    public string GalleryEdge { get; set; } = "right";
    public int GalleryMaxItems { get; set; } = 6;
    public string DropZoneMode { get; set; } = "floatingPod";
    public string DropZoneEdge { get; set; } = "right";
    public bool DropZoneAutoEdgeReveal { get; set; } = true;
    public int DropZonePodX { get; set; } = int.MinValue;
    public int DropZonePodY { get; set; } = int.MinValue;
    public Dictionary<string, SavedToolStyle>? ToolStyles { get; set; }

    public static Dictionary<string, Hotkey> Defaults() => new()
    {
        ["capture"] = new(2, 0x31),
        ["capturePin"] = new(6, 0x32),
        ["clipboardPin"] = new(6, 0x56),
        ["longShot"] = new(6, 0x4C),
        ["record"] = new(6, 0x52),
        ["ocr"] = new(6, 0x4F),
        ["quickTranslate"] = new(6, 0x54),
        ["history"] = new(6, 0x48),
        ["gallery"] = new(6, 0x47),
        ["dropZone"] = new(5, 0x44)
    };

    public static Settings Load()
    {
        try
        {
            if (File.Exists(SettingsPath)) return JsonSerializer.Deserialize<Settings>(File.ReadAllText(SettingsPath)) ?? new Settings();
        }
        catch (IOException) { }
        catch (JsonException) { }
        return new Settings();
    }

    public void Save()
    {
        Directory.CreateDirectory(DirectoryPath);
        string tmp = SettingsPath + ".tmp";
        File.WriteAllText(tmp, JsonSerializer.Serialize(this, new JsonSerializerOptions { WriteIndented = true }));
        File.Move(tmp, SettingsPath, true);
    }
}
