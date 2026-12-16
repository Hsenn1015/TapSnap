using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Media;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;
using DrawingRect = System.Drawing.Rectangle;
using Forms = System.Windows.Forms;

namespace TapSnap.Windows;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        using var single = new Mutex(true, @"Local\TapSnap.Windows", out bool owns);
        if (!owns) return;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        using var host = new TapSnapHost(app);
        app.SessionEnding += (_, _) => host.PrepareToExit();
        app.Run();
    }
}

internal sealed class TapSnapHost : IDisposable
{
    private readonly Application app;
    private readonly Settings settings = Settings.Load();
    private readonly Shortcuts shortcuts = new();
    private readonly ClipboardHistory history;
    private readonly DropZoneStore dropZoneStore = new();
    private readonly PinManager pins;
    private readonly StatusToast toast = new();
    private readonly AppUpdater updater;
    private readonly Forms.NotifyIcon tray;
    private readonly Dictionary<string, (string Title, Action Action)> hotkeyActions;
    private readonly Dictionary<string, (Forms.ToolStripMenuItem Item, string Title)> hotkeyMenu = new();
    private readonly HashSet<string> conflicts = new();
    private readonly HashSet<string> priorityHotkeys = new();
    private DrawingRect? lastSelection;
    private Window? settingsWindow;
    private Window? desktopBar;
    private Window? toolBall;
    private Window? clipboardWindow;
    private DropGalleryWindow? galleryWindow;
    private DropZoneWindow? dropZoneWindow;
    private DropZoneEdgeSensorWindow? dropZoneSensor;
    private LongShotWindow? longShot;
    private RecordingWindow? recording;
    private RecordingPreview? recent;
    private EditorWindow.Draft? recentScreenshot;
    private EditorWindow? recentEditor;
    private long captureSequence;
    private bool selecting;
    private bool exiting;

    public TapSnapHost(Application application)
    {
        app = application;
        history = new ClipboardHistory(settings.HistoryMaxItems);
        Desktop.AllowSelfCapture = settings.AllowSelfCapture;
        SnapTheme.Initialize(app, settings.DarkTheme);
        pins = new PinManager(toast);
        pins.OnEditPin = pin => Invoke(() => ReeditPin(pin));
        pins.OnAddToDropZone = pin => Invoke(() =>
        {
            bool added = !string.IsNullOrEmpty(pin.Info.SourceText)
                ? dropZoneStore.AddText(pin.Info.SourceText!) != null
                : dropZoneStore.AddImage(pin.Image) != null;
            if (added)
            {
                toast.Show("已移入暂存空间");
                ShowDropZone();
            }
        });
        dropZoneStore.Changed += () => app.Dispatcher.BeginInvoke(SyncDropZoneEdgeSensor);
        TranslationEngine.Prewarm(RecognitionService.Settings);
        updater = new AppUpdater(
            settings,
            toast,
            isBusy: () => selecting || longShot != null || recording != null,
            exitForInstall: () => { PrepareToExit(); app.Shutdown(); });
        hotkeyActions = new()
        {
            ["capture"] = ("截图", () => Select(CaptureAction.Edit)),
            ["appSnapshot"] = ("应用快照（截取当前窗口）", CaptureAppSnapshot),
            ["quickCapture"] = ("极速截图（松手即输出）", () => Select(CaptureAction.QuickCapture)),
            ["repeatLastSelection"] = ("重截上次区域", RepeatLastSelection),
            ["capturePin"] = ("截图并贴图", () => Select(CaptureAction.Pin)),
            ["clipboardPin"] = ("贴图（剪贴板）", PinClipboard),
            ["longShot"] = ("长截图", () => Select(CaptureAction.LongShot)),
            ["record"] = ("屏幕录制", ToggleRecording),
            ["ocr"] = ("文字识别", () => Select(CaptureAction.Text)),
            ["quickOcr"] = ("极速取字", () => Select(CaptureAction.QuickOcr)),
            ["quickTranslate"] = ("截图秒译", () => Select(CaptureAction.QuickTranslate)),
            ["history"] = ("剪贴板历史", ToggleHistory),
            ["gallery"] = ("侧边垂落画廊", ToggleGallery),
            ["dropZone"] = ("Drop Zone 暂存空间", ToggleDropZone),
            ["ocrFull"] = ("全屏文字识别", () => RecognitionService.OpenResult(Desktop.Capture(Desktop.CursorMonitor), RecognitionMode.Text)),
            ["toolBall"] = ("显示／隐藏悬浮球", () => ToggleDesktop(true))
        };

        var menu = new Forms.ContextMenuStrip();
        Forms.ToolStripMenuItem AddTo(Forms.ToolStripItemCollection target, string title, Action action, string icon, string? key = null)
        {
            var row = new Forms.ToolStripMenuItem(title, null, (_, _) => Invoke(action))
            {
                Padding = new Forms.Padding(2, 4, 6, 4),
                Margin = new Forms.Padding(0, 1, 0, 1)
            };
            SnapTrayMenu.SetIcon(row, icon);
            target.Add(row);
            if (key != null) hotkeyMenu[key] = (row, title);
            return row;
        }
        Forms.ToolStripMenuItem AddShortcutTo(Forms.ToolStripItemCollection target, string key, string icon, string? titleOverride = null)
        {
            var item = hotkeyActions[key];
            return AddTo(target, titleOverride ?? item.Title, item.Action, icon, key);
        }
        Forms.ToolStripMenuItem AddSubmenu(string title, string icon, Action<Forms.ToolStripItemCollection> build)
        {
            var parent = new Forms.ToolStripMenuItem(title)
            {
                Padding = new Forms.Padding(2, 4, 6, 4),
                Margin = new Forms.Padding(0, 1, 0, 1)
            };
            SnapTrayMenu.SetIcon(parent, icon);
            build(parent.DropDownItems);
            menu.Items.Add(parent);
            return parent;
        }
        static void AddSeparator(Forms.ToolStripItemCollection target) => target.Add(new Forms.ToolStripSeparator());

        Forms.ToolStripMenuItem repeatLastItem = null!;
        Forms.ToolStripMenuItem editRecentItem = null!;
        Forms.ToolStripMenuItem togglePinsItem = null!;
        Forms.ToolStripMenuItem restorePinItem = null!;
        Forms.ToolStripMenuItem desktopBarItem = null!;
        Forms.ToolStripMenuItem toolBallItem = null!;
        Forms.ToolStripMenuItem demoModeItem = null!;
        Forms.ToolStripMenuItem startAtLoginItem = null!;
        Forms.ToolStripMenuItem updateBannerItem = null!;

        // 核心捕获（与 macOS MenuBarController 对齐）
        AddShortcutTo(menu.Items, "capture", "capture");
        AddShortcutTo(menu.Items, "capturePin", "pin");
        AddShortcutTo(menu.Items, "longShot", "longShot");
        AddShortcutTo(menu.Items, "record", "record");
        AddSubmenu("更多截图与编辑", "moreCircle", sub =>
        {
            AddShortcutTo(sub, "appSnapshot", "window", "应用快照");
            AddShortcutTo(sub, "quickCapture", "bolt");
            repeatLastItem = AddShortcutTo(sub, "repeatLastSelection", "repeat");
            AddSeparator(sub);
            AddTo(sub, "窗口截图", () => Select(CaptureAction.Edit, windowOnly: true), "window");
            AddTo(sub, "全屏截图", () => Capture(Desktop.CursorMonitor), "fullscreen");
            AddTo(sub, "隐私截图", () => Select(CaptureAction.Privacy), "privacy");
            AddTo(sub, "延时截图（3 秒）", DelayCapture, "timer");
            AddTo(sub, "截图预设…", ShowPresets, "sliders");
            AddSeparator(sub);
            editRecentItem = AddTo(sub, "编辑最近截图", EditRecentScreenshot, "pencil");
            AddTo(sub, "编辑剪贴板图片", () =>
            {
                if (Images.ClipboardImage() is { } image) EditImage(image);
                else if (Clipboard.GetFileDropList() is { Count: > 0 } paths && File.Exists(paths[0])) EditImage(Images.Read(paths[0]!));
                else Info("剪贴板中没有图片。");
            }, "clipboardDoc");
            AddTo(sub, "打开图片…", () => { if (Images.OpenImage() is { } image) EditImage(image); }, "photo");
            AddTo(sub, "最近录制…", () => { if (recent == null) Info("当前还没有录制。"); else recent.Show(); }, "film");
        });

        AddSeparator(menu.Items);

        // 识别与翻译
        AddShortcutTo(menu.Items, "ocr", "ocr");
        AddShortcutTo(menu.Items, "quickOcr", "quickOcr");
        AddShortcutTo(menu.Items, "quickTranslate", "quickTranslate");
        AddTo(menu.Items, "截图翻译", () => Select(CaptureAction.Translation), "translate");
        AddSubmenu("更多识别", "sparkles", sub =>
        {
            AddTo(sub, "表格识别", () => Select(CaptureAction.Table), "table");
            AddTo(sub, "公式识别", () => Select(CaptureAction.Formula), "formula");
            AddShortcutTo(sub, "ocrFull", "ocrFull");
            AddTo(sub, "二维码 / 条形码", () => Select(CaptureAction.Barcode), "barcode");
        });

        AddSeparator(menu.Items);

        // 贴图与历史
        AddShortcutTo(menu.Items, "clipboardPin", "paperclip");
        AddSubmenu("贴图管理", "layers", sub =>
        {
            togglePinsItem = AddTo(sub, "隐藏所有贴图", pins.Toggle, "eyeSlash");
            restorePinItem = AddTo(sub, "恢复上次关闭的贴图", () => { if (!pins.Restore()) Info("没有可恢复的贴图。"); }, "restore");
            AddTo(sub, "贴图分组", pins.Groups, "folder");
        });
        AddShortcutTo(menu.Items, "history", "history");
        AddShortcutTo(menu.Items, "gallery", "film");
        AddShortcutTo(menu.Items, "dropZone", "folder");

        AddSeparator(menu.Items);

        // 设置与维护
        AddTo(menu.Items, "设置…", ShowSettings, "settings");
        updateBannerItem = AddTo(menu.Items, "检查更新…", () => updater.OpenAvailableOrCheck(), "update");
        updateBannerItem.Available = false;
        AddSubmenu("更多", "more", sub =>
        {
            desktopBarItem = AddTo(sub, "桌面工具栏", () => ToggleDesktop(false), "dock");
            toolBallItem = AddShortcutTo(sub, "toolBall", "ball", "悬浮球");
            demoModeItem = AddTo(sub, "演示模式（允许录屏）", ToggleDemoMode, "demo");
            startAtLoginItem = AddTo(sub, "开机自动启动", ToggleStartAtLogin, "autostart");
            AddTo(sub, "权限检查", CheckCapture, "shieldCheck");
            AddTo(sub, "使用指南", ShowGuide, "book");
            AddSeparator(sub);
            AddTo(sub, "检查更新…", () => _ = updater.CheckForUpdatesAsync(interactive: true), "update");
            AddTo(sub, "关于 TapSnap", () => Info($"TapSnap {AppUpdater.FormatDisplayVersion(AppUpdater.CurrentVersionString())} · Windows"), "info");
        });
        AddTo(menu.Items, "退出", () => { PrepareToExit(); app.Shutdown(); }, "power");

        void SyncUpdateBanner()
        {
            var latest = updater.AvailableUpdate;
            updateBannerItem.Available = latest is not null;
            updateBannerItem.Text = latest is not null ? $"有新版 {latest.Tag} · 查看…" : "检查更新…";
        }
        updater.AvailabilityChanged += SyncUpdateBanner;

        menu.Opening += (_, _) =>
        {
            SyncUpdateBanner();
            repeatLastItem.Enabled = lastSelection is { Width: >= 2, Height: >= 2 };
            editRecentItem.Enabled = recentScreenshot is not null;
            togglePinsItem.Text = pins.IsAllHidden ? "显示所有贴图" : "隐藏所有贴图";
            restorePinItem.Enabled = pins.CanRestore;
            desktopBarItem.Checked = settings.ShowDesktopToolbar;
            toolBallItem.Checked = settings.ShowToolBall;
            demoModeItem.Checked = settings.AllowSelfCapture;
            startAtLoginItem.Checked = SyncStartAtLoginFromRegistry();
        };
        SnapTrayMenu.Style(menu);

        using var iconStream = Application.GetResourceStream(new Uri("pack://application:,,,/TapSnap.ico"))?.Stream;
        tray = new Forms.NotifyIcon
        {
            Text = "TapSnap", Icon = iconStream == null ? System.Drawing.SystemIcons.Application : new System.Drawing.Icon(iconStream),
            ContextMenuStrip = menu, Visible = true
        };
        tray.DoubleClick += (_, _) => Invoke(hotkeyActions["capture"].Action);
        BindHotkeys();
        if (settings.ShowDesktopToolbar) ShowDesktop(false);
        if (settings.ShowToolBall) ShowDesktop(true);
        if (SyncStartAtLoginFromRegistry()) ApplyStartAtLogin(true, save: false, notify: false);
        updater.Start();
        SyncDropZoneEdgeSensor();
    }

    private void BindHotkeys()
    {
        conflicts.Clear();
        priorityHotkeys.Clear();
        for (int slot = 1; slot <= hotkeyActions.Count; slot++) shortcuts.Unbind(slot);
        var snapshotTrigger = AppSnapshotCatalog.ParseTrigger(settings.AppSnapshotTrigger);
        shortcuts.SetDoubleTap(snapshotTrigger, () => Invoke(CaptureAppSnapshot));
        int id = 0;
        foreach (var (key, definition) in hotkeyActions)
        {
            int slot = ++id;
            var (menuItem, baseTitle) = hotkeyMenu[key];
            if (key == "appSnapshot" &&
                snapshotTrigger is AppSnapshotTriggerKind.DoubleCtrl or AppSnapshotTriggerKind.DoubleAlt or AppSnapshotTriggerKind.DoubleShift)
            {
                menuItem.Text = baseTitle;
                menuItem.ShortcutKeyDisplayString = AppSnapshotCatalog.TriggerTitle(snapshotTrigger);
                continue;
            }
            if (!settings.Hotkeys.TryGetValue(key, out var combination))
            {
                menuItem.Text = baseTitle;
                menuItem.ShortcutKeyDisplayString = "";
                continue;
            }
            if (!shortcuts.Bind(slot, combination, () => Invoke(definition.Action), settings.PreferPriorityHotkeys, out bool priority))
                conflicts.Add(key);
            if (priority) priorityHotkeys.Add(key);
            menuItem.Text = baseTitle + (conflicts.Contains(key) ? "（快捷键冲突）" : priority ? "（优先响应）" : "");
            menuItem.ShortcutKeyDisplayString = Shortcuts.Display(combination);
        }
    }

    private void ToggleDemoMode()
    {
        bool next = !settings.AllowSelfCapture;
        settings.AllowSelfCapture = next;
        Desktop.AllowSelfCapture = next;
        Desktop.RefreshCaptureVisibility(app);
        settings.Save();
        toast.Show(next ? "已开启演示模式：允许截屏/录屏捕获 TapSnap 窗口" : "已关闭演示模式：已恢复隐藏浮窗保护");
    }

    private const string RunRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string RunRegistryValueName = "TapSnap";

    private bool SyncStartAtLoginFromRegistry()
    {
        try
        {
            using var registry = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: false);
            bool registered = registry?.GetValue(RunRegistryValueName) is string value && !string.IsNullOrWhiteSpace(value);
            if (settings.StartAtLogin != registered)
            {
                settings.StartAtLogin = registered;
                settings.Save();
            }
            return registered;
        }
        catch
        {
            return settings.StartAtLogin;
        }
    }

    private void ToggleStartAtLogin()
    {
        bool next = !SyncStartAtLoginFromRegistry();
        ApplyStartAtLogin(next, save: true, notify: true);
    }

    private void ApplyStartAtLogin(bool enabled, bool save, bool notify)
    {
        try
        {
            using var registry = Registry.CurrentUser.CreateSubKey(RunRegistryPath);
            if (enabled)
            {
                if (string.IsNullOrWhiteSpace(Environment.ProcessPath))
                    throw new InvalidOperationException("无法定位当前程序路径");
                registry.SetValue(RunRegistryValueName, $"\"{Environment.ProcessPath}\"");
            }
            else
            {
                registry.DeleteValue(RunRegistryValueName, false);
            }
            settings.StartAtLogin = enabled;
            if (save) settings.Save();
            if (notify) toast.Show(enabled ? "已开启开机自动启动" : "已关闭开机自动启动");
        }
        catch (Exception error)
        {
            if (notify) Info($"设置开机自启失败：{error.Message}", error: true);
        }
    }

    private void Invoke(Action action)
    {
        try { action(); }
        catch (Exception error) { Info(error.Message, error: true); }
    }

    private async void DelayCapture()
    {
        toast.Show("3 秒后开始截图");
        await Task.Delay(TimeSpan.FromSeconds(3));
        Invoke(() => Select(CaptureAction.Edit));
    }

    private void Select(CaptureAction action, bool windowOnly = false, Action<Selection, Action>? accept = null)
    {
        if (selecting) return;
        if (action is CaptureAction.Translation or CaptureAction.QuickTranslate)
            TranslationEngine.Prewarm(RecognitionService.Settings);
        string? sourceApp = Desktop.ForegroundAppName();
        selecting = true;
        try
        {
            Desktop.Flush();
            toast.Dismiss();
            _ = SelectionWindow.Select(action, settings, windowOnly, preset: accept != null,
                lastSelection: lastSelection, sourceAppName: sourceApp,
                handoff: (shot, dismiss) =>
                {
                    lastSelection = shot.ScreenRegion;
                    if (accept != null) accept(shot, dismiss);
                    else Complete(shot, dismissOverlay: dismiss);
                },
                onColorCopied: color => toast.Show($"已复制色值 {color}"));
        }
        finally { selecting = false; }
    }

    private async void CaptureAppSnapshot()
    {
        if (selecting) return;
        if (Desktop.ForegroundWindow() is not { } target)
        {
            toast.Show("未找到可截取的活动应用窗口");
            return;
        }
        selecting = true;
        try
        {
            toast.Dismiss();
            Desktop.Flush();
            BitmapSource? native = null;
            try { native = await GraphicsCapture.WindowAsync(target.Handle); }
            catch { }
            BitmapSource image = native is not null && native.PixelWidth > 1 && native.PixelHeight > 1
                ? native
                : Desktop.CaptureWindow(target.Handle, target.Bounds);

            var capturedAt = DateTime.Now;
            var outputMode = AppSnapshotCatalog.ParseOutput(settings.AppSnapshotOutput);
            string appLabel = string.IsNullOrWhiteSpace(target.AppName) ? "当前窗口" : target.AppName!;
            bool autoPrivacy = RecognitionService.ShouldScanAutomatically;

            if (outputMode == AppSnapshotOutputKind.Copy && !autoPrivacy)
            {
                ++captureSequence;
                recentEditor = null;
                recentScreenshot = new EditorWindow.Draft(image, capturedAt, [], null);
                if (settings.ShutterSound) SystemSounds.Asterisk.Play();
                Images.Copy(image);
                var bounds = target.Bounds;
                var appName = target.AppName;
                long seq = captureSequence;
                toast.Show($"已截取 {appLabel}（已复制）", actionTitle: "编辑",
                    onAction: () => OpenEditor(image, bounds, false, captureID: seq, capturedAt: capturedAt, sourceAppName: appName),
                    durationSeconds: 3.5);
                return;
            }
            if (outputMode == AppSnapshotOutputKind.Save && !autoPrivacy)
            {
                ++captureSequence;
                recentEditor = null;
                recentScreenshot = new EditorWindow.Draft(image, capturedAt, [], null);
                if (settings.ShutterSound) SystemSounds.Asterisk.Play();
                string stem = ResolvedFileName(settings.SaveFormat, target.AppName);
                string savedPath = Images.SaveUnique(image, settings.OutputFolder, stem, settings.SaveFormat);
                toast.Show($"已保存快照 {Path.GetFileName(savedPath)}");
                return;
            }

            var mappedAction = outputMode switch
            {
                AppSnapshotOutputKind.Pin => CaptureAction.Pin,
                AppSnapshotOutputKind.Edit => CaptureAction.Edit,
                AppSnapshotOutputKind.Save => CaptureAction.Save,
                _ => CaptureAction.Copy
            };
            Complete(new Selection(image, target.Bounds, mappedAction)
            {
                CapturedAt = capturedAt,
                SourceAppName = target.AppName
            });
        }
        catch (Exception error)
        {
            toast.Show($"应用快照失败：{error.Message}", durationSeconds: 3.0);
        }
        finally
        {
            selecting = false;
        }
    }

    private void RepeatLastSelection()
    {
        if (lastSelection is not { Width: >= 2, Height: >= 2 } region)
        {
            toast.Show("还没有上次框选区域");
            return;
        }
        if (!Desktop.Monitors().Any(m => m.Bounds.IntersectsWith(region)))
        {
            toast.Show("上次框选区域已不在当前显示器内");
            return;
        }
        string? sourceApp = Desktop.ForegroundAppName();
        toast.Dismiss();
        Desktop.Flush();
        var image = Desktop.CaptureDesktop(region, settings.HideDesktopIcons, settings.IncludePinsInScreenshots);
        Complete(new Selection(image, region, CaptureAction.Confirm) { SourceAppName = sourceApp });
    }

    private void Capture(DrawingRect region, CapturePreset? preset = null)
    {
        string? sourceApp = Desktop.ForegroundAppName();
        toast.Dismiss();
        Complete(new Selection(Desktop.CaptureDesktop(region, settings.HideDesktopIcons, settings.IncludePinsInScreenshots), region, CaptureAction.Edit)
        {
            SourceAppName = sourceApp
        }, preset);
    }

    private string ResolvedFileName(string? formatOverride = null, string? sourceAppName = null)
    {
        string format = formatOverride ?? settings.SaveFormat;
        return FileNaming.ResolveFileName(settings.NamingMode, settings.FileNamePrefix, settings.OutputFolder, format, sourceAppName);
    }

    private void CompleteOutputs(BitmapSource output, CapturePreset? preset = null, string? sourceAppName = null)
    {
        bool autoCopy = settings.CopyAfterConfirm;
        bool autoSave = preset?.AutoSave ?? settings.SaveAfterConfirm;
        string? savedName = null;
        if (autoSave)
        {
            string format = preset?.SaveFormat ?? settings.SaveFormat;
            string stem = ResolvedFileName(format, sourceAppName);
            string savedPath = Images.SaveUnique(output, settings.OutputFolder, stem, format);
            savedName = Path.GetFileName(savedPath);
        }
        if (autoCopy) Images.Copy(output);

        if (savedName is not null && autoCopy) toast.Show($"已保存并复制 {savedName}");
        else if (savedName is not null) toast.Show($"已保存 {savedName}");
        else if (autoCopy) toast.Show("已复制");
    }

    private void CopyImage(BitmapSource image)
    {
        Images.Copy(image);
        toast.Show("已复制");
    }

    private void Complete(Selection shot, CapturePreset? preset = null, Action? dismissOverlay = null)
    {
        bool autoPrivacy = shot.RequiresPrivacy || RecognitionService.ShouldScanAutomatically;
        if (shot.Action is not (CaptureAction.LongShot or CaptureAction.HorizontalLongShot or CaptureAction.Record))
        {
            ++captureSequence;
            recentEditor = null;
            recentScreenshot = autoPrivacy || shot.Action == CaptureAction.Privacy ? null :
                new EditorWindow.Draft(shot.Image, shot.CapturedAt, [], null);
        }
        if (settings.ShutterSound && shot.Action is not (CaptureAction.LongShot or CaptureAction.HorizontalLongShot or CaptureAction.Record))
            SystemSounds.Asterisk.Play();
        void Recognize(RecognitionMode mode)
        {
            if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true,
                output => RecognitionService.OpenResult(output, mode), completionTitle: shot.Action switch
                {
                    CaptureAction.Text => "文字识别", CaptureAction.Barcode => "二维码／条码", CaptureAction.Table => "表格识别",
                    CaptureAction.Translation => "翻译", CaptureAction.Formula => "公式识别", _ => "完成"
                }, captureID: captureSequence, capturedAt: shot.CapturedAt, sourceAppName: shot.SourceAppName,
                onPresented: dismissOverlay);
            else { dismissOverlay?.Invoke(); RecognitionService.OpenResult(shot.Image, mode); }
        }
        switch (shot.Action)
        {
            case CaptureAction.Edit:
            case CaptureAction.Privacy:
                if (shot.Action == CaptureAction.Edit && !autoPrivacy && settings.CopyAfterConfirm)
                {
                    try { Images.Copy(shot.Image); } catch { }
                }
                OpenEditor(shot.Image, shot.ScreenRegion, shot.Action == CaptureAction.Privacy || autoPrivacy, preset: preset,
                    captureID: captureSequence, capturedAt: shot.CapturedAt, initialTool: shot.InitialTool,
                    sourceAppName: shot.SourceAppName, onPresented: dismissOverlay);
                break;
            case CaptureAction.Confirm:
            case CaptureAction.QuickCapture:
                if (autoPrivacy)
                {
                    string confirmLabel = SelectionToolbarModel.ConfirmationTitle(
                        settings.CopyAfterConfirm, preset?.AutoSave ?? settings.SaveAfterConfirm, autoPrivacy: true);
                    OpenEditor(shot.Image, shot.ScreenRegion, true,
                        output => CompleteOutputs(output, preset, shot.SourceAppName),
                        preset: preset, completionTitle: confirmLabel,
                        captureID: captureSequence, capturedAt: shot.CapturedAt, sourceAppName: shot.SourceAppName,
                        onPresented: dismissOverlay);
                }
                else
                {
                    dismissOverlay?.Invoke();
                    CompleteOutputs(shot.Image, preset, shot.SourceAppName);
                }
                break;
            case CaptureAction.Copy:
                if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true, CopyImage, completionTitle: "复制",
                    captureID: captureSequence, capturedAt: shot.CapturedAt, sourceAppName: shot.SourceAppName,
                    onPresented: dismissOverlay);
                else { dismissOverlay?.Invoke(); CopyImage(shot.Image); }
                break;
            case CaptureAction.Pin:
                if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true, img => PinAndAutoCopy(img, shot.ScreenRegion), completionTitle: "贴图",
                    captureID: captureSequence, capturedAt: shot.CapturedAt, sourceAppName: shot.SourceAppName,
                    onPresented: dismissOverlay);
                else PinAndAutoCopy(shot.Image, shot.ScreenRegion, dismissOverlay);
                break;
            case CaptureAction.Save:
                if (autoPrivacy)
                {
                    OpenEditor(shot.Image, shot.ScreenRegion, true, preset: preset,
                        completionTitle: "保存…", captureID: captureSequence, capturedAt: shot.CapturedAt,
                        saveOnConfirm: true, sourceAppName: shot.SourceAppName, onPresented: dismissOverlay);
                }
                else
                {
                    dismissOverlay?.Invoke();
                    string suggested = ResolvedFileName(preset?.SaveFormat, shot.SourceAppName);
                    if (!Images.SaveWithDialog(shot.Image, settings.OutputFolder, preset?.SaveFormat ?? settings.SaveFormat, suggested))
                        OpenEditor(shot.Image, shot.ScreenRegion, false, preset: preset,
                            completionTitle: null, captureID: captureSequence, capturedAt: shot.CapturedAt,
                            saveOnConfirm: false, sourceAppName: shot.SourceAppName);
                }
                break;
            case CaptureAction.Print:
                if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true, i => EditorWindow.PrintImage(i, "TapSnap"),
                    completionTitle: "打印", captureID: captureSequence, capturedAt: shot.CapturedAt,
                    sourceAppName: shot.SourceAppName, onPresented: dismissOverlay);
                else { dismissOverlay?.Invoke(); EditorWindow.PrintImage(shot.Image, "TapSnap"); }
                break;
            case CaptureAction.LongShot:
            case CaptureAction.HorizontalLongShot:
                dismissOverlay?.Invoke();
                // A selection transferred from a screenshot can include pins which
                // will be protected again in subsequent scrolling frames.
                StartLongShot(shot.ScreenRegion, shot.RequiresPrivacy,
                    settings.IncludePinsInScreenshots && !settings.AllowSelfCapture ? null : shot.Image,
                    horizontal: shot.Action == CaptureAction.HorizontalLongShot);
                break;
            case CaptureAction.Record: dismissOverlay?.Invoke(); StartRecording(shot.ScreenRegion); break;
            case CaptureAction.Text: Recognize(RecognitionMode.Text); break;
            case CaptureAction.QuickOcr:
                if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true,
                    output => _ = RecognitionService.RunQuickOcrAsync(output, toast),
                    completionTitle: "极速取字", captureID: captureSequence, capturedAt: shot.CapturedAt,
                    sourceAppName: shot.SourceAppName, onPresented: dismissOverlay);
                else { dismissOverlay?.Invoke(); _ = RecognitionService.RunQuickOcrAsync(shot.Image, toast); }
                break;
            case CaptureAction.Barcode: Recognize(RecognitionMode.Barcode); break;
            case CaptureAction.Table: Recognize(RecognitionMode.Table); break;
            case CaptureAction.Translation: Recognize(RecognitionMode.Translation); break;
            case CaptureAction.QuickTranslate:
                if (autoPrivacy) OpenEditor(shot.Image, shot.ScreenRegion, true,
                    output => RecognitionService.OpenQuickTranslate(output, shot.ScreenRegion),
                    completionTitle: "秒译", captureID: captureSequence, capturedAt: shot.CapturedAt,
                    sourceAppName: shot.SourceAppName, onPresented: dismissOverlay);
                else { dismissOverlay?.Invoke(); RecognitionService.OpenQuickTranslate(shot.Image, shot.ScreenRegion); }
                break;
            case CaptureAction.Formula: Recognize(RecognitionMode.Formula); break;
            default: dismissOverlay?.Invoke(); break;
        }
    }

    private void PinAndAutoCopy(BitmapSource image, DrawingRect? region = null, Action? onPresented = null)
    {
        pins.Add(image, region, onPresented: onPresented);
        if (settings.CopyAfterConfirm)
        {
            try
            {
                Images.Copy(image);
                toast.Show("已贴图并复制到剪贴板");
            }
            catch { }
        }
    }

    private void ReeditPin(PinWindow pin)
    {
        Guid pinId = pin.Info.Id;
        DrawingRect? pinRegion = Desktop.TryWindowBounds(pin, out var bounds) ? bounds : null;
        OpenEditor(
            pin.Image,
            pinRegion,
            scan: false,
            reviewedOutput: updated =>
            {
                if (pins.ReplaceImage(pinId, updated))
                {
                    if (settings.CopyAfterConfirm)
                    {
                        try { Images.Copy(updated); } catch { }
                        toast.Show("已更新贴图并复制");
                    }
                    else
                    {
                        toast.Show("已更新贴图");
                    }
                }
            },
            completionTitle: "更新贴图");
    }

    private void EditImage(BitmapSource image) => OpenEditor(image, null, RecognitionService.ShouldScanAutomatically);

    private void EditRecentScreenshot()
    {
        if (recentScreenshot == null) { Info("还没有可编辑的最近截图。"); return; }
        if (recentEditor is { IsVisible: true }) { recentEditor.Activate(); return; }
        OpenEditor(recentScreenshot.Image, null, RecognitionService.ShouldScanAutomatically, captureID: ++captureSequence,
            capturedAt: recentScreenshot.CapturedAt, restoring: recentScreenshot);
    }

    private void OpenEditor(BitmapSource image, DrawingRect? region, bool scan, Action<BitmapSource>? reviewedOutput = null,
        CapturePreset? preset = null, string? completionTitle = null, Orientation? longShotOrientation = null, long? captureID = null,
        DateTime? capturedAt = null, EditorWindow.Draft? restoring = null, bool saveOnConfirm = false, AnnotationTool? initialTool = null,
        string? sourceAppName = null, Action? onPresented = null)
    {
        EditorWindow editor = null!;
        void Transfer(Action<DrawingRect> run, CaptureAction fallback)
        {
            if (region is { } r)
            {
                var crop = editor.PixelCrop;
                var selected = new DrawingRect(r.X + crop.X, r.Y + crop.Y, crop.Width, crop.Height);
                editor.Close();
                _ = app.Dispatcher.BeginInvoke(() =>
                {
                    Desktop.Flush();
                    if (SelectionGeometry.IsOnDesktop(selected, Desktop.Monitors().Select(m => m.Bounds))) Invoke(() => run(selected));
                    else Select(fallback);
                }, DispatcherPriority.Background);
            }
            else { editor.Close(); Select(fallback); }
        }
        editor = new EditorWindow(image, i => Invoke(() => CopyImage(i)),
            i => Invoke(() =>
            {
                string fmt = preset?.SaveFormat ?? settings.SaveFormat;
                if (Images.SaveWithDialog(i, settings.OutputFolder, fmt, ResolvedFileName(fmt, sourceAppName)))
                    toast.Show("已保存");
            }),
            i => Invoke(() =>
            {
                DrawingRect? pinnedRegion = region is { } r
                    ? new DrawingRect(r.X + editor.PixelCrop.X, r.Y + editor.PixelCrop.Y, editor.PixelCrop.Width, editor.PixelCrop.Height)
                    : null;
                PinAndAutoCopy(i, pinnedRegion);
            }), () => Transfer(r => StartLongShot(r, scan || editor.LocalScanCompleted), CaptureAction.LongShot),
            () => Transfer(StartRecording, CaptureAction.Record), i => Scan(editor, i), settings.DarkTheme,
            settings.DefaultLineWidth, settings.DefaultFontSize, settings.DefaultMosaicBlockSize, settings.AutoMosaicFaces);
        editor.ApplyOperationHotkeys(settings.OperationHotkeys);
        editor.ApplyToolbarStyle(settings.ToolbarStyle);
        editor.CapturedAt = capturedAt ?? DateTime.Now;
        if (restoring != null) editor.RestoreDraft(restoring);
        if (captureID.HasValue)
        {
            bool protectedDraft = scan;
            recentEditor = editor;
            editor.ProtectOriginal += () =>
            {
                protectedDraft = true;
                if (captureID == captureSequence) { recentScreenshot = null; recentEditor = null; }
            };
            editor.ReviewedOutput += output =>
            {
                if (captureID == captureSequence && protectedDraft)
                    recentScreenshot = new EditorWindow.Draft(output, editor.CapturedAt, [], null);
            };
            editor.Closing += (_, _) =>
            {
                if (captureID == captureSequence && !protectedDraft) recentScreenshot = editor.SaveDraft();
                if (recentEditor == editor) recentEditor = null;
            };
        }
        editor.SetCompletionAction(output =>
        {
            try
            {
                if (saveOnConfirm)
                {
                    string fmt = preset?.SaveFormat ?? settings.SaveFormat;
                    return Images.SaveWithDialog(output, settings.OutputFolder, fmt, ResolvedFileName(fmt, sourceAppName));
                }
                if (reviewedOutput is not null) reviewedOutput(output);
                else CompleteOutputs(output, preset, sourceAppName);
                return true;
            }
            catch (Exception error) { Info(error.Message, error: true); return false; }
        }, completionTitle);
        if (region is { } source)
        {
            if (longShotOrientation is null) editor.AnchorInPlace(source, scan);
            else editor.AnchorToCapture(source, scan);
        }
        editor.RegisterOutput("导出…", i => ImageOutputWindow.Export(editor, i, settings.OutputFolder, preset?.SaveFormat ?? settings.SaveFormat));
        editor.RegisterOutput("追加一张图片…", i =>
        {
            if (Images.OpenImage() is { } second && ImageOutputWindow.Combine(editor, i, second) is { } combined)
                OpenEditor(combined, null, scan || editor.LocalScanCompleted || RecognitionService.ShouldScanAutomatically);
        });
        foreach (var (title, kind) in new[]
        {
            ("文字识别", RecognitionMode.Text), ("二维码／条码", RecognitionMode.Barcode),
            ("表格识别", RecognitionMode.Table), ("截图翻译", RecognitionMode.Translation), ("公式识别", RecognitionMode.Formula)
        })
            editor.RegisterOutput(title, i => RecognitionService.OpenResult(i, kind));
        editor.RegisterPrivacyActions(RecognitionService.OpenSettings, (i, crop) => ScanAi(editor, i, crop, false),
            (i, crop) => ScanAi(editor, i, crop, true));
        editor.RegisterMosaicDetection(RecognitionService.DetectMosaicAsync);
        editor.RegisterPrivacyControls(() => StopPrivacyScan(editor), () => RecognitionService.IsAiConfigured);
        editor.ConfigurePrivacyAppearance(settings.PrivacyMaskStyle, settings.PrivacyMaskPatternSize,
            settings.PrivacyMaskRgb, settings.PrivacyMaskShowsLabel,
            (style, size, rgb, showsLabel) =>
            {
                settings.PrivacyMaskStyle = style;
                settings.PrivacyMaskPatternSize = size;
                settings.PrivacyMaskRgb = rgb;
                settings.PrivacyMaskShowsLabel = showsLabel;
                settings.Save();
            });
        editor.ConfigureToolStyles(settings.ToolStyles, saved =>
        {
            settings.ToolStyles = saved;
            settings.Save();
        });
        editor.Closed += (_, _) => StopPrivacyScan(editor);
        if (longShotOrientation is { } orientation) editor.UseLongShotLayout(orientation == Orientation.Horizontal);
        if (onPresented is not null)
        {
            Action? pending = onPresented;
            EventHandler? onRendered = null;
            EventHandler? onClosed = null;
            void Notify()
            {
                var callback = pending;
                if (callback is null) return;
                pending = null;
                if (onRendered is not null) { editor.ContentRendered -= onRendered; onRendered = null; }
                if (onClosed is not null) { editor.Closed -= onClosed; onClosed = null; }
                callback();
                if (editor.IsVisible)
                {
                    Desktop.BringToFront(editor);
                    // 选区覆盖层关闭时 Windows 可能会把焦点退回给旧编辑器窗口，在下一拍再确保新窗口压在最上方。
                    _ = editor.Dispatcher.BeginInvoke(() =>
                    {
                        if (editor.IsVisible) Desktop.BringToFront(editor);
                    }, DispatcherPriority.Input);
                }
            }
            onRendered = (_, _) => Notify();
            onClosed = (_, _) => Notify();
            editor.ContentRendered += onRendered;
            editor.Closed += onClosed;
        }
        editor.Show();
        if (onPresented is null) Desktop.BringToFront(editor);
        if (initialTool is { } tool) editor.PickTool(tool);
        if (scan) Scan(editor, image);
    }

    private readonly Dictionary<EditorWindow, CancellationTokenSource> privacyScans = new();

    private void StopPrivacyScan(EditorWindow editor)
    {
        if (privacyScans.TryGetValue(editor, out var pending)) pending.Cancel();
    }

    private void Scan(EditorWindow editor, BitmapSource image)
    {
        if (privacyScans.ContainsKey(editor)) return;
        editor.BeginPrivacyReview();
        RunPrivacyScan(editor, "隐私扫描失败", async (update, token) =>
        {
            update.Report("正在扫描图片…");
            var matches = await RecognitionService.ScanPrivacyAsync(image, token);
            ApplyPrivacyMatches(editor, matches, 0, 0);
            if (!token.IsCancellationRequested) editor.LocalScanCompleted = true;
        });
    }

    private void ScanAi(EditorWindow editor, BitmapSource image, Int32Rect crop, bool visual)
    {
        if (privacyScans.ContainsKey(editor)) return;
        editor.BeginPrivacyReview(startsLocalScan: false);
        RunPrivacyScan(editor, "AI 补查失败", (update, token) =>
            RecognitionService.ScanPrivacyWithAiAsync(image, visual, editor,
                matches => ApplyPrivacyMatches(editor, matches, crop.X, crop.Y), update, token));
    }

    private async void RunPrivacyScan(EditorWindow editor, string title, Func<IProgress<string>, CancellationToken, Task> run)
    {
        if (privacyScans.ContainsKey(editor)) return;
        using var source = new CancellationTokenSource();
        privacyScans.Add(editor, source);
        editor.SetPrivacyScanning(true);
        var progress = new Progress<string>(message =>
        {
            if (!source.IsCancellationRequested && editor.IsLoaded && privacyScans.GetValueOrDefault(editor) == source)
                editor.SetPrivacyScanning(true, message);
        });
        try { await run(progress, source.Token); }
        catch (OperationCanceledException) when (source.IsCancellationRequested) { }
        catch (Exception error)
        {
            if (editor.IsLoaded && !source.IsCancellationRequested)
                MessageBox.Show(editor, error.Message, title, MessageBoxButton.OK, MessageBoxImage.Information);
        }
        finally
        {
            privacyScans.Remove(editor);
            if (editor.IsLoaded) editor.SetPrivacyScanning(false);
        }
    }

    private static void ApplyPrivacyMatches(EditorWindow editor, IReadOnlyList<PrivacyCandidate> matches, int x, int y)
    {
        void Apply()
        {
            if (!editor.IsLoaded) return;
            Rect Translate(Rect rect) => new(rect.X + x, rect.Y + y, rect.Width, rect.Height);
            editor.AddPrivacyMasks(matches.Where(m => m.ApplyAutomatically).Select(m => (m.Label, Translate(m.Bounds))));
            editor.AddPrivacyCandidates(matches.Where(m => !m.ApplyAutomatically).Select(m => (m.Label, Translate(m.Bounds))));
        }

        if (editor.Dispatcher.CheckAccess()) Apply();
        else editor.Dispatcher.Invoke(Apply);
    }

    private void StartLongShot(DrawingRect region, bool forcePrivacy = false, BitmapSource? initialImage = null, bool horizontal = false)
    {
        if (longShot != null) { longShot.Activate(); return; }
        Desktop.Flush();
        bool requirePrivacy = forcePrivacy || RecognitionService.ShouldScanAutomatically;
        var orientation = horizontal ? Orientation.Horizontal : Orientation.Vertical;
        var panel = new LongShotWindow(region, Desktop.Capture, image =>
        {
            if (requirePrivacy)
            {
                OpenEditor(image, null, true, longShotOrientation: orientation);
                return;
            }
            var resultWindow = new LongShotResultWindow(
                image,
                onCopy: CopyImage,
                onSave: output => Images.SaveWithDialog(output, settings.OutputFolder, settings.SaveFormat,
                    ResolvedFileName(settings.SaveFormat, null)),
                onPin: output => pins.Add(output),
                onEdit: output => OpenEditor(output, null, false, longShotOrientation: orientation),
                horizontal: horizontal, sourceRegion: region);
            resultWindow.Show();
            resultWindow.Activate();
        }, settings, initialImage, horizontal);
        longShot = panel;
        panel.Closed += (_, _) => longShot = null;
        panel.Show();
    }

    private void ToggleRecording()
    {
        if (recording != null) recording.Finish();
        else Select(CaptureAction.Record);
    }

    private void StartRecording(DrawingRect region)
    {
        if (recording != null) { recording.Activate(); return; }
        var panel = new RecordingWindow(region, settings, preview =>
        {
            recent?.Dispose();
            recent = preview;
            preview.Show();
        });
        recording = panel;
        panel.Closed += (_, _) => recording = null;
        panel.Show();
    }

    private void PinClipboard()
    {
        if (Images.ClipboardImage() is { } image)
        {
            pins.Add(image);
            return;
        }
        if (Clipboard.ContainsText() && Clipboard.GetText() is { } text && pins.AddText(text, settings.DarkTheme))
        {
            toast.Show("已贴图（纯文字）");
            return;
        }
        Info("剪贴板中没有图片或文字。");
    }

    private void ToggleHistory()
    {
        if (clipboardWindow != null) { clipboardWindow.Close(); return; }
        clipboardWindow = new ClipboardHistoryWindow(
            history,
            EditImage,
            dark: settings.DarkTheme,
            pinImage: img => { pins.Add(img); toast.Show("已贴图"); },
            pinText: text =>
            {
                if (pins.AddText(text, settings.DarkTheme)) toast.Show("已贴图（纯文字）");
            },
            recognizeImage: img => RecognitionService.OpenResult(img, RecognitionMode.Text),
            openGallery: ToggleGallery,
            notify: msg => toast.Show(msg),
            initialWidth: settings.HistoryWindowWidth,
            initialHeight: settings.HistoryWindowHeight,
            onSizeSaved: (w, h) =>
            {
                if (Math.Abs(settings.HistoryWindowWidth - w) >= 1 || Math.Abs(settings.HistoryWindowHeight - h) >= 1)
                {
                    settings.HistoryWindowWidth = Math.Round(w);
                    settings.HistoryWindowHeight = Math.Round(h);
                    settings.Save();
                }
            });
        clipboardWindow.Closed += (_, _) => clipboardWindow = null;
        clipboardWindow.Show();
    }

    private void ToggleGallery()
    {
        if (galleryWindow != null)
        {
            if (galleryWindow.IsRetracting) galleryWindow.Expand();
            else galleryWindow.RetractAndClose();
            return;
        }
        galleryWindow = new DropGalleryWindow(
            history,
            settings,
            editImage: EditImage,
            pinImageAt: (img, region) => PinAndAutoCopy(img, region),
            recognizeImage: img => RecognitionService.OpenResult(img, RecognitionMode.Text),
            openHistory: ToggleHistory,
            startCapture: () => Select(CaptureAction.Edit),
            notify: msg => toast.Show(msg),
            addToDropZone: img =>
            {
                if (dropZoneStore.AddImage(img) != null)
                {
                    toast.Show("已移入暂存空间");
                    ShowDropZone();
                }
            });
        galleryWindow.Closed += (_, _) => galleryWindow = null;
        galleryWindow.Show();
    }

    private void ToggleDropZone()
    {
        if (dropZoneWindow != null)
        {
            dropZoneWindow.Close();
            return;
        }
        ShowDropZone();
    }

    private void ShowDropZone()
    {
        if (dropZoneWindow != null)
        {
            dropZoneWindow.Activate();
            return;
        }
        dropZoneSensor?.Hide();
        dropZoneWindow = new DropZoneWindow(
            dropZoneStore,
            settings,
            pinImageAt: (img, region) => pins.Add(img, region),
            copyImageSilently: img => { try { Images.Copy(img); } catch { } },
            notify: msg => toast.Show(msg));
        dropZoneWindow.Closed += (_, _) =>
        {
            dropZoneWindow = null;
            SyncDropZoneEdgeSensor();
        };
        dropZoneWindow.Show();
    }

    private void SyncDropZoneEdgeSensor()
    {
        if (exiting || !settings.DropZoneAutoEdgeReveal || dropZoneWindow != null)
        {
            dropZoneSensor?.Hide();
            return;
        }
        if (dropZoneSensor == null)
        {
            dropZoneSensor = new DropZoneEdgeSensorWindow(settings.DropZoneEdge, settings.DarkTheme, dropZoneStore.Items.Count, ShowDropZone);
            dropZoneSensor.Show();
        }
        else
        {
            dropZoneSensor.UpdateAppearance(settings.DropZoneEdge, settings.DarkTheme, dropZoneStore.Items.Count);
            if (!dropZoneSensor.IsVisible) dropZoneSensor.Show();
        }
    }

    private void ShowPresets()
    {
        var manager = new Window
        {
            Title = "截图预设", Width = 660, Height = 430, MinWidth = 600, MinHeight = 400,
            WindowStartupLocation = WindowStartupLocation.CenterScreen
        };
        SnapTheme.StyleWindow(manager);
        var layout = new DockPanel { Margin = new Thickness(14) };
        var left = new DockPanel { Width = 190, Margin = new Thickness(0, 0, 16, 0) };
        DockPanel.SetDock(left, Dock.Left);
        layout.Children.Add(left);
        var entries = new ListBox();
        var listActions = new WrapPanel { Margin = new Thickness(0, 8, 0, 0) };
        DockPanel.SetDock(listActions, Dock.Bottom);
        left.Children.Add(listActions);
        left.Children.Add(entries);
        var fields = new StackPanel();
        layout.Children.Add(fields);
        var name = new TextBox { Margin = new Thickness(0, 0, 0, 8) };
        const string autoLocate = "按区域自动定位";
        var monitors = Desktop.Monitors();
        var screenPicker = new ComboBox { ItemsSource = new[] { autoLocate }.Concat(monitors.Select(m => m.Name)) };
        var formats = new ComboBox { ItemsSource = new[] { "全局格式" }.Concat(Settings.SaveFormats), SelectedIndex = 0 };
        var save = new ComboBox { ItemsSource = new[] { "全局保存设置", "自动保存", "不自动保存" }, SelectedIndex = 0 };
        var fixedRegion = new CheckBox { Content = "使用固定区域", Margin = new Thickness(0, 8, 0, 5) };
        var position = new StackPanel();
        var coordinates = new[] { new TextBox(), new TextBox(), new TextBox(), new TextBox() };
        var feedback = new TextBlock { Foreground = System.Windows.Media.Brushes.Firebrick, TextWrapping = TextWrapping.Wrap };
        int editing = -1;

        void Row(Panel panel, string label, FrameworkElement control)
        {
            var row = new DockPanel { Margin = new Thickness(0, 3, 0, 3) };
            var title = new TextBlock { Text = label, Width = 106, VerticalAlignment = VerticalAlignment.Center };
            DockPanel.SetDock(title, Dock.Left);
            row.Children.Add(title);
            row.Children.Add(control);
            panel.Children.Add(row);
        }
        Row(fields, "预设名称", name);
        Row(fields, "图片格式", formats);
        Row(fields, "自动保存", save);
        fields.Children.Add(fixedRegion);
        fields.Children.Add(position);
        Row(position, "显示器", screenPicker);
        Row(position, "X", coordinates[0]);
        Row(position, "Y", coordinates[1]);
        Row(position, "宽", coordinates[2]);
        Row(position, "高", coordinates[3]);
        void SetArea(DrawingRect area)
        {
            coordinates[0].Text = area.X.ToString();
            coordinates[1].Text = area.Y.ToString();
            coordinates[2].Text = area.Width.ToString();
            coordinates[3].Text = area.Height.ToString();
            var screen = monitors.FirstOrDefault(monitor => monitor.Bounds.Contains(area)).Name;
            screenPicker.SelectedItem = screen ?? autoLocate;
        }
        if (lastSelection is { } recentArea)
            position.Children.Add(RecordingWindow.Button("使用最近一次框选区域", () => SetArea(recentArea)));
        var help = new TextBlock { TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 8) };
        fields.Children.Add(help);
        fields.Children.Add(feedback);
        void ToggleFixed()
        {
            bool use = fixedRegion.IsChecked == true;
            position.Visibility = use ? Visibility.Visible : Visibility.Collapsed;
            help.Text = use ? "以桌面原点计算像素坐标。原点左侧或上方的扩展屏可使用负坐标。"
                : "启动后手动框选，本次截图沿用预设的输出格式和保存方式。";
        }
        fixedRegion.Checked += (_, _) => ToggleFixed();
        fixedRegion.Unchecked += (_, _) => ToggleFixed();
        void Fill(CapturePreset? preset)
        {
            name.Text = preset?.Name ?? "新预设";
            formats.SelectedItem = preset?.SaveFormat ?? "全局格式";
            save.SelectedIndex = preset?.AutoSave switch { true => 1, false => 2, _ => 0 };
            fixedRegion.IsChecked = preset?.FixedRegion == true;
            var bounds = Desktop.CursorMonitor;
            SetArea(preset?.ScreenRegion ?? new DrawingRect(bounds.X, bounds.Y, Math.Min(640, bounds.Width), Math.Min(480, bounds.Height)));
            if (preset?.MonitorName is { } monitorName && monitors.Any(screen => screen.Name == monitorName))
                screenPicker.SelectedItem = monitorName;
            feedback.Text = "";
            ToggleFixed();
        }
        void Refresh(int selection = -1)
        {
            entries.ItemsSource = settings.Presets.Select(preset =>
                $"{preset.Name}   {preset.SaveFormat?.ToUpperInvariant() ?? "全局"} · {(preset.FixedRegion ? "固定区域" : "每次框选")}").ToArray();
            entries.SelectedIndex = selection;
            editing = selection;
            Fill(selection >= 0 ? settings.Presets[selection] : null);
        }
        entries.SelectionChanged += (_, _) =>
        {
            editing = entries.SelectedIndex;
            Fill(editing >= 0 ? settings.Presets[editing] : null);
        };
        listActions.Children.Add(RecordingWindow.Button("新增", () => Refresh()));
        listActions.Children.Add(RecordingWindow.Button("删除", () =>
        {
            if (editing < 0) return;
            settings.Presets.RemoveAt(editing);
            settings.Save();
            Refresh();
        }));
        CapturePreset? Save()
        {
            var title = name.Text.Trim();
            if (title.Length == 0) { feedback.Text = "请输入预设名称。"; return null; }
            bool use = fixedRegion.IsChecked == true;
            int[] values = new int[4];
            if (use && (coordinates.Where((control, i) => !int.TryParse(control.Text, out values[i])).Any() ||
                values[2] < 2 || values[3] < 2 || (long)values[0] + values[2] > int.MaxValue || (long)values[1] + values[3] > int.MaxValue))
            {
                feedback.Text = "请填写有效坐标，宽和高至少为 2 像素。";
                return null;
            }
            var preset = new CapturePreset(title, values[0], values[1], values[2], values[3],
                formats.SelectedIndex > 0 ? formats.SelectedItem as string : null,
                save.SelectedIndex switch { 1 => true, 2 => false, _ => null }, use,
                screenPicker.SelectedIndex > 0 ? screenPicker.SelectedItem as string : null);
            int index = editing;
            if (index < 0) { index = settings.Presets.Count; settings.Presets.Add(preset); }
            else settings.Presets[index] = preset;
            settings.Save();
            Refresh(index);
            return preset;
        }
        var actions = new WrapPanel { HorizontalAlignment = HorizontalAlignment.Right };
        actions.Children.Add(RecordingWindow.Button("保存预设", () => Save()));
        actions.Children.Add(RecordingWindow.Button("使用此预设截图", () =>
        {
            if (Save() is not { } preset) return;
            manager.Close();
            Desktop.Flush();
            if (preset.FixedRegion && SelectionGeometry.IsOnDesktop(preset.ScreenRegion, Desktop.Monitors()
                .Where(screen => preset.MonitorName is null || screen.Name == preset.MonitorName).Select(screen => screen.Bounds)))
                Invoke(() => Capture(preset.ScreenRegion, preset));
            else
            {
                if (preset.FixedRegion) Info("预设区域已不在指定屏幕。请重新框选，本次仍使用预设的输出格式。");
                Invoke(() => Select(CaptureAction.Edit, accept: (shot, dismiss) => Complete(shot, preset, dismiss)));
            }
        }));
        fields.Children.Add(actions);
        manager.Content = new ScrollViewer { Content = layout, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        Refresh();
        manager.Show();
    }

    private void ShowSettings()
    {
        if (settingsWindow != null) { settingsWindow.Activate(); return; }
        var window = new Window
        {
            Title = "TapSnap 设置", Width = 760, Height = 580, MinWidth = 680, MinHeight = 480,
            WindowStartupLocation = WindowStartupLocation.CenterScreen, UseLayoutRounding = true
        };
        window.SetResourceReference(Control.BackgroundProperty, "Snap.SettingsCanvas");
        SnapTheme.StyleWindow(window);
        var settingsLifetime = new CancellationTokenSource();
        settingsWindow = window;
        window.Closed += (_, _) =>
        {
            settingsWindow = null;
            settingsLifetime.Cancel();
            settingsLifetime.Dispose();
        };

        var layout = new DockPanel();
        var sidebarDock = new DockPanel();
        var sidebar = new Border { Width = 196, Child = sidebarDock, BorderThickness = new Thickness(0, 0, 1, 0) };
        sidebar.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsSidebar");
        sidebar.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
        DockPanel.SetDock(sidebar, Dock.Left);
        layout.Children.Add(sidebar);
        var page = new ContentControl();
        page.SetResourceReference(Control.BackgroundProperty, "Snap.SettingsCanvas");
        layout.Children.Add(page);
        window.Content = layout;

        var general = new StackPanel();
        var keys = new StackPanel();
        var recordOptions = new StackPanel();
        var captureOptions = new StackPanel();
        var translationPage = RecognitionSettingsWindow.BuildTranslationPanel(settingsLifetime.Token);
        var annotation = new StackPanel();
        var privacy = new StackPanel();
        var pin = new StackPanel();
        var about = new StackPanel();
        var longShot = LongShotWindow.SettingsContent(settings);

        var sectionDefs = new Dictionary<string, (string Title, string Subtitle, string Icon, uint TopRgb, uint BottomRgb, FrameworkElement Content)>
        {
            ["general"] = ("通用", "外观主题、悬浮入口与演示录屏模式", "settings", 0x478ffcu, 0x246bf2u, general),
            ["shortcut"] = ("快捷键", "点击录制即可自定义全局与操作快捷键", "keyboard", 0x6e70f5u, 0x4f47e3u, keys),
            ["capture"] = ("截图", "框选工具栏、选区边框风格与默认输出", "⌗", 0x14abf2u, 0x0580dbu, captureOptions),
            ["annotate"] = ("标注", "画笔线宽、文字字号与马赛克默认参数", "✎", 0x9e61f7u, 0x7a3be8u, annotation),
            ["pin"] = ("贴图", "贴图阴影质感、窗口行为与不透明度", "pin", 0xfaa324u, 0xe6750fu, pin),
            ["longShot"] = ("长截图", "自动滚动节奏与长图拼接重叠比例", "↕", 0x1cbda8u, 0x0d948au, longShot),
            ["record"] = ("录屏", "录屏帧率、鼠标动效与音频录制", "●", 0xf55257u, 0xd92938u, recordOptions),
            ["translation"] = ("截图翻译", "翻译服务引擎、目标语言与秒译卡片样式", "译", 0x12b8d9u, 0x2678f0u, translationPage),
            ["privacy"] = ("隐私打码", "本机脱敏规则、AI 补查与打码外观", "shield", 0x1fbf82u, 0x0d9666u, privacy),
            ["about"] = ("关于", "版本信息与使用指南", "info", 0x78879eu, 0x54637au, about)
        };
        var groups = new (string? Header, string[] Items)[]
        {
            (null, ["general", "shortcut"]),
            ("截图", ["capture", "annotate", "pin", "longShot"]),
            ("录屏", ["record"]),
            ("智能", ["translation", "privacy"])
        };

        var views = new Dictionary<string, FrameworkElement>();
        var navButtons = new Dictionary<string, RadioButton>();
        var shortcutIds = new List<string>();
        bool selectingSection = false;

        void SelectSection(string id, bool saveSelection = true)
        {
            if (!views.ContainsKey(id)) id = "general";
            selectingSection = true;
            page.Content = views[id];
            if (navButtons.TryGetValue(id, out var radio)) radio.IsChecked = true;
            selectingSection = false;
            if (saveSelection && settings.LastSettingsSection != id)
            {
                settings.LastSettingsSection = id;
                settings.Save();
            }
        }

        RadioButton CreateNavItem(string id, int shortcutIndex = 0)
        {
            var def = sectionDefs[id];
            var body = new StackPanel { Margin = new Thickness(24, 20, 24, 24) };
            body.Children.Add(def.Content);
            var scroll = new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
            var pageDock = new DockPanel();
            var header = SettingsLayout.PageHeader(def.Icon, def.TopRgb, def.BottomRgb, def.Title, def.Subtitle);
            DockPanel.SetDock(header, Dock.Top);
            pageDock.Children.Add(header);
            pageDock.Children.Add(scroll);
            views[id] = pageDock;

            var label = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            label.Children.Add(SettingsLayout.IconBadge(def.Icon, def.TopRgb, def.BottomRgb, 21));
            label.Children.Add(new TextBlock
            {
                Text = def.Title,
                Margin = new Thickness(9, 0, 0, 0),
                VerticalAlignment = VerticalAlignment.Center
            });
            var entry = new RadioButton
            {
                GroupName = "TapSnapSettingsSection",
                Content = label,
                ToolTip = shortcutIndex > 0 ? $"{def.Title}（Ctrl+{shortcutIndex}）" : def.Title
            };
            entry.SetResourceReference(FrameworkElement.StyleProperty, "SnapNavigationRadio");
            AutomationProperties.SetName(entry, def.Title);
            entry.Checked += (_, _) => { if (!selectingSection) SelectSection(id); };
            navButtons[id] = entry;
            return entry;
        }

        var bottomSection = new StackPanel { Margin = new Thickness(10, 0, 10, 10) };
        var bottomDivider = new Border { Height = 1, Margin = new Thickness(2, 0, 2, 10) };
        bottomDivider.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCardBorder");
        bottomSection.Children.Add(bottomDivider);
        bottomSection.Children.Add(CreateNavItem("about"));

        var asm = System.Reflection.Assembly.GetExecutingAssembly();
        var infoVersion = System.Reflection.CustomAttributeExtensions
            .GetCustomAttribute<System.Reflection.AssemblyInformationalVersionAttribute>(asm)?
            .InformationalVersion;
        string rawVersion = !string.IsNullOrWhiteSpace(infoVersion)
            ? infoVersion.Split('+')[0]
            : (asm.GetName().Version is { } v ? $"{v.Major}.{v.Minor}.{v.Build}" : "0.2");
        string versionText = rawVersion.StartsWith('v') ? rawVersion : $"v{rawVersion}";

        var footer = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Margin = new Thickness(10, 6, 10, 0),
            Opacity = 0.75
        };
        var footerName = new TextBlock { Text = "TapSnap", FontSize = 10.5, FontWeight = FontWeights.Medium, Margin = new Thickness(0, 0, 6, 0) };
        footerName.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        var footerVer = new TextBlock { Text = versionText, FontSize = 10.5 };
        footerVer.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        footer.Children.Add(footerName);
        footer.Children.Add(footerVer);
        bottomSection.Children.Add(footer);
        DockPanel.SetDock(bottomSection, Dock.Bottom);
        sidebarDock.Children.Add(bottomSection);

        var navList = new StackPanel { Margin = new Thickness(10, 12, 10, 8) };
        foreach (var (groupHeader, items) in groups)
        {
            if (groupHeader is not null)
            {
                var heading = new TextBlock
                {
                    Text = groupHeader,
                    FontSize = 11,
                    FontWeight = FontWeights.Medium,
                    Margin = new Thickness(10, 11, 10, 4),
                    Opacity = 0.85
                };
                heading.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
                navList.Children.Add(heading);
            }
            foreach (var id in items)
            {
                shortcutIds.Add(id);
                navList.Children.Add(CreateNavItem(id, shortcutIds.Count));
            }
        }
        sidebarDock.Children.Add(new ScrollViewer { Content = navList, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });

        window.PreviewKeyDown += (_, e) =>
        {
            if (System.Windows.Input.Keyboard.Modifiers != System.Windows.Input.ModifierKeys.Control) return;
            int digit = e.Key switch
            {
                System.Windows.Input.Key.D1 => 1,
                System.Windows.Input.Key.D2 => 2,
                System.Windows.Input.Key.D3 => 3,
                System.Windows.Input.Key.D4 => 4,
                System.Windows.Input.Key.D5 => 5,
                System.Windows.Input.Key.D6 => 6,
                System.Windows.Input.Key.D7 => 7,
                System.Windows.Input.Key.D8 => 8,
                System.Windows.Input.Key.D9 => 9,
                _ => 0
            };
            if (digit >= 1 && digit <= shortcutIds.Count)
            {
                e.Handled = true;
                SelectSection(shortcutIds[digit - 1]);
            }
        };

        void Option(Panel group, string title, bool enabled, Action<bool> change, string? subtitle = null)
        {
            SettingsLayout.Toggle(group, title, enabled, value => Invoke(() => { change(value); settings.Save(); }), subtitle);
        }

        var appearance = SettingsLayout.Group(general, "外观");
        Option(appearance, "深色界面", settings.DarkTheme, v => { settings.DarkTheme = v; SnapTheme.Apply(app, v); });
        Option(appearance, "显示悬浮球", settings.ShowToolBall, v => { if (v != settings.ShowToolBall) ToggleDesktop(true); });
        Option(appearance, "显示桌面工具栏", settings.ShowDesktopToolbar, v => { if (v != settings.ShowDesktopToolbar) ToggleDesktop(false); });
        var historyGroup = SettingsLayout.Group(general, "剪贴板历史");
        settings.HistoryMaxItems = Math.Clamp(settings.HistoryMaxItems, ClipboardHistory.MinMaxItems, ClipboardHistory.MaxMaxItems);
        var historyCountOptions = new[] { 50, 100, 200, 500, 1000 }
            .Append(settings.HistoryMaxItems)
            .Distinct()
            .OrderBy(v => v)
            .Select(v => $"{v} 条")
            .ToList();
        var historyCountBox = new ComboBox
        {
            ItemsSource = historyCountOptions,
            SelectedItem = $"{settings.HistoryMaxItems} 条",
            Width = 152,
            ToolTip = "支持自定义最大保留条数，超出上限时优先保留已钉住记录"
        };
        AutomationProperties.SetName(historyCountBox, "剪贴板最大记录条数");
        historyCountBox.SelectionChanged += (_, _) =>
        {
            if (historyCountBox.SelectedItem is not string chosen) return;
            string digits = chosen.Replace("条", "").Trim();
            if (!int.TryParse(digits, out int count)) return;
            settings.HistoryMaxItems = Math.Clamp(count, ClipboardHistory.MinMaxItems, ClipboardHistory.MaxMaxItems);
            settings.Save();
            history.SetMaxItems(settings.HistoryMaxItems);
        };
        SettingsLayout.Row(historyGroup, "最大记录条数", historyCountBox);

        var dropZoneGroup = SettingsLayout.Group(general, "Drop Zone 暂存空间");
        settings.DropZoneMode = DropZoneCatalog.ResolveMode(settings.DropZoneMode);
        settings.DropZoneEdge = DropGalleryCatalog.ResolveEdge(settings.DropZoneEdge);
        var dzModeBox = new ComboBox
        {
            ItemsSource = DropZoneCatalog.ModeLabels,
            SelectedItem = DropZoneCatalog.ModeToDisplay(settings.DropZoneMode),
            Width = 152
        };
        AutomationProperties.SetName(dzModeBox, "Drop Zone 默认形态");
        dzModeBox.SelectionChanged += (_, _) =>
        {
            if (dzModeBox.SelectedItem is not string chosen) return;
            settings.DropZoneMode = DropZoneCatalog.DisplayToMode(chosen);
            settings.Save();
            dropZoneWindow?.SyncPreferences();
        };
        SettingsLayout.Row(dropZoneGroup, "默认形态", dzModeBox);
        var dzEdgeBox = new ComboBox
        {
            ItemsSource = DropGalleryCatalog.Edges,
            SelectedItem = DropGalleryCatalog.EdgeToDisplay(settings.DropZoneEdge),
            Width = 152
        };
        AutomationProperties.SetName(dzEdgeBox, "Drop Zone 停靠边缘");
        dzEdgeBox.SelectionChanged += (_, _) =>
        {
            if (dzEdgeBox.SelectedItem is not string chosen) return;
            settings.DropZoneEdge = DropGalleryCatalog.DisplayToEdge(chosen);
            settings.Save();
            dropZoneWindow?.SyncPreferences();
            SyncDropZoneEdgeSensor();
        };
        SettingsLayout.Row(dropZoneGroup, "停靠边缘", dzEdgeBox);
        Option(dropZoneGroup, "拖近边缘自动滑出", settings.DropZoneAutoEdgeReveal, v =>
        {
            settings.DropZoneAutoEdgeReveal = v;
            SyncDropZoneEdgeSensor();
        }, "从资源管理器或浏览器拖文件靠近屏幕边缘时自动展开暂存空间");
        SettingsLayout.Row(dropZoneGroup, "即时体验", RecordingWindow.Button("呼出暂存空间", ToggleDropZone));

        var galleryGroup = SettingsLayout.Group(general, "侧边垂落画廊");
        settings.GalleryStyle = DropGalleryCatalog.ResolveStyle(settings.GalleryStyle);
        settings.GalleryEdge = DropGalleryCatalog.ResolveEdge(settings.GalleryEdge);
        var galleryStyleBox = new ComboBox { ItemsSource = DropGalleryCatalog.Styles, SelectedItem = settings.GalleryStyle, Width = 152 };
        AutomationProperties.SetName(galleryStyleBox, "垂落画廊样式");
        galleryStyleBox.SelectionChanged += (_, _) =>
        {
            if (galleryStyleBox.SelectedItem is not string chosen) return;
            settings.GalleryStyle = DropGalleryCatalog.ResolveStyle(chosen);
            settings.Save();
            galleryWindow?.SyncPreferences();
        };
        SettingsLayout.Row(galleryGroup, "悬挂样式", galleryStyleBox);
        var galleryEdgeBox = new ComboBox
        {
            ItemsSource = DropGalleryCatalog.Edges,
            SelectedItem = DropGalleryCatalog.EdgeToDisplay(settings.GalleryEdge),
            Width = 152
        };
        AutomationProperties.SetName(galleryEdgeBox, "垂落画廊位置");
        galleryEdgeBox.SelectionChanged += (_, _) =>
        {
            if (galleryEdgeBox.SelectedItem is not string chosen) return;
            settings.GalleryEdge = DropGalleryCatalog.DisplayToEdge(chosen);
            settings.Save();
            galleryWindow?.SyncPreferences();
        };
        SettingsLayout.Row(galleryGroup, "垂落位置", galleryEdgeBox);
        settings.GalleryMaxItems = DropGalleryCatalog.ResolveMaxItems(settings.GalleryMaxItems);
        var galleryCountOptions = DropGalleryCatalog.MaxItemPresets
            .Append(settings.GalleryMaxItems)
            .Distinct()
            .OrderBy(v => v)
            .Select(v => $"{v} 张")
            .ToList();
        var galleryCountBox = new ComboBox
        {
            ItemsSource = galleryCountOptions,
            SelectedItem = $"{settings.GalleryMaxItems} 张",
            Width = 152,
            ToolTip = "拖动底部拉手或右键画廊也可随时调节长度"
        };
        AutomationProperties.SetName(galleryCountBox, "垂落画廊展示数量");
        galleryCountBox.SelectionChanged += (_, _) =>
        {
            if (galleryCountBox.SelectedItem is not string chosen) return;
            string digits = chosen.Replace("张", "").Trim();
            if (!int.TryParse(digits, out int count)) return;
            settings.GalleryMaxItems = DropGalleryCatalog.ResolveMaxItems(count);
            settings.Save();
            galleryWindow?.SyncPreferences();
        };
        SettingsLayout.Row(galleryGroup, "展示数量", galleryCountBox);
        SettingsLayout.Row(galleryGroup, "即时体验", RecordingWindow.Button("呼出预览", ToggleGallery));
        var demoGroup = SettingsLayout.Group(general, "录屏与演示");
        Option(demoGroup, "演示模式（允许录屏）", settings.AllowSelfCapture, v =>
        {
            settings.AllowSelfCapture = v;
            Desktop.AllowSelfCapture = v;
            Desktop.RefreshCaptureVisibility(app);
        });
        demoGroup.ToolTip = "开启后允许系统截屏、录屏软件捕获本应用的选区、贴图与工具栏";
        Option(SettingsLayout.Group(general, "启动"), "开机自动启动", SyncStartAtLoginFromRegistry(), v =>
        {
            ApplyStartAtLogin(v, save: false, notify: true);
        }, "登录 Windows 时自动启动 TapSnap");

        void AddChoice<T>(Panel group, string title, T[] choices, T current, Action<T> change, double width = 144)
        {
            var list = new ComboBox { ItemsSource = choices, SelectedItem = current, Width = width };
            AutomationProperties.SetName(list, title);
            list.SelectionChanged += (_, _) => { if (list.SelectedItem is T value) { change(value); settings.Save(); } };
            SettingsLayout.Row(group, title, list);
        }

        var selectionTools = SettingsLayout.Group(captureOptions, "底部操作栏");
        var toolbarStyleNames = ActionsBarStyleCatalog.All.Select(ActionsBarStyleCatalog.DisplayName).ToArray();
        var toolbarStyleBox = new ComboBox
        {
            ItemsSource = toolbarStyleNames,
            SelectedIndex = Math.Max(0, Array.IndexOf(ActionsBarStyleCatalog.All, settings.ToolbarStyle)),
            Width = 152
        };
        AutomationProperties.SetName(toolbarStyleBox, "操作栏风格");

        var toolbarStyleSummary = new TextBlock
        {
            Text = ActionsBarStyleCatalog.Summary(settings.ToolbarStyle),
            FontSize = 11.5,
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(16, 0, 16, 8)
        };
        toolbarStyleSummary.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");

        var toolbarPreviewHost = new ContentControl { HorizontalAlignment = HorizontalAlignment.Center };
        var toolbarPreviewStage = new Border
        {
            Margin = new Thickness(16, 2, 16, 12),
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(1),
            Padding = new Thickness(12, 14, 12, 14),
            ClipToBounds = true,
            Background = new LinearGradientBrush(
                settings.DarkTheme ? Color.FromRgb(0x1b, 0x25, 0x45) : Color.FromRgb(0xd2, 0xe7, 0xfd),
                settings.DarkTheme ? Color.FromRgb(0x15, 0x1e, 0x33) : Color.FromRgb(0xed, 0xe1, 0xf9),
                new Point(0, 0), new Point(1, 1)),
            Child = toolbarPreviewHost
        };
        toolbarPreviewStage.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");

        AnnotationTool? previewSelectedTool = AnnotationTool.Arrow;
        bool previewMinimalExpanded = false;
        var stylePillButtons = new List<(ActionsBarStyle Style, Button Button)>();

        void RefreshToolbarStylePreview()
        {
            var currentStyle = settings.ToolbarStyle;
            var pal = SnapPalette.For(settings.DarkTheme);
            toolbarStyleSummary.Text = ActionsBarStyleCatalog.Summary(currentStyle);
            foreach (var (s, pill) in stylePillButtons)
            {
                bool active = s == currentStyle;
                pill.BorderBrush = active ? pal.Accent : pal.SettingsCardBorder;
                pill.BorderThickness = new Thickness(active ? 1.3 : 0.8);
                pill.Background = active
                    ? SnapTheme.Brush(0x0a84ff, settings.DarkTheme ? (byte)46 : (byte)26)
                    : pal.FieldSurface;
                pill.FontWeight = active ? FontWeights.SemiBold : FontWeights.Normal;
            }
            var layout = SelectionToolbarModel.LayoutForStyle(460, true, currentStyle, previewMinimalExpanded, settings.SelectionToolbarActions);
            var bar = ToolbarStyleChrome.BuildFloatingSelectionDock(
                layout,
                pal,
                settings.DarkTheme,
                "复制",
                _ => null,
                item =>
                {
                    if (item.Tool is { } chosenTool)
                    {
                        previewSelectedTool = previewSelectedTool == chosenTool ? null : chosenTool;
                        RefreshToolbarStylePreview();
                    }
                },
                () => { },
                () => { },
                onToggleExpand: () =>
                {
                    previewMinimalExpanded = !previewMinimalExpanded;
                    RefreshToolbarStylePreview();
                },
                selectedTool: previewSelectedTool,
                floating: true);

            var previewStack = new StackPanel { Orientation = Orientation.Vertical, HorizontalAlignment = HorizontalAlignment.Center };
            var miniSelection = new Border
            {
                Width = 360,
                Height = 30,
                Margin = new Thickness(0, 0, 0, 10),
                CornerRadius = new CornerRadius(4),
                Background = settings.DarkTheme ? SnapTheme.Brush(0x161a24, 224) : SnapTheme.Brush(0xffffff, 236),
                BorderBrush = SnapTheme.Brush(0x7dd3fc, 230),
                BorderThickness = new Thickness(1.2),
                Padding = new Thickness(10, 0, 10, 0),
                Child = new TextBlock
                {
                    Text = "860 × 520 · 点击按钮可预览选中态",
                    FontSize = 10.5,
                    Foreground = settings.DarkTheme ? SnapTheme.Brush(0xffffff, 155) : SnapTheme.Brush(0x1e293b, 145),
                    VerticalAlignment = VerticalAlignment.Center
                }
            };
            previewStack.Children.Add(miniSelection);
            previewStack.Children.Add(bar);
            toolbarPreviewHost.Content = previewStack;
        }

        bool syncingToolbarStyle = false;
        void SelectToolbarStyle(ActionsBarStyle chosen)
        {
            if (syncingToolbarStyle) return;
            syncingToolbarStyle = true;
            settings.ToolbarStyle = chosen;
            previewMinimalExpanded = false;
            toolbarStyleBox.SelectedIndex = Math.Max(0, Array.IndexOf(ActionsBarStyleCatalog.All, chosen));
            syncingToolbarStyle = false;
            settings.Save();
            RefreshToolbarStylePreview();
        }

        toolbarStyleBox.SelectionChanged += (_, _) =>
        {
            if (syncingToolbarStyle || toolbarStyleBox.SelectedIndex < 0 || toolbarStyleBox.SelectedIndex >= ActionsBarStyleCatalog.All.Length)
                return;
            SelectToolbarStyle(ActionsBarStyleCatalog.All[toolbarStyleBox.SelectedIndex]);
        };

        SettingsLayout.Row(selectionTools, "操作栏风格", toolbarStyleBox);
        selectionTools.Children.Add(toolbarStyleSummary);

        var styleStrip = new WrapPanel { Margin = new Thickness(16, 0, 16, 10) };
        foreach (var candidateStyle in ActionsBarStyleCatalog.All)
        {
            var capturedStyle = candidateStyle;
            var pillContent = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            pillContent.Children.Add(new System.Windows.Shapes.Ellipse
            {
                Width = 8, Height = 8, Margin = new Thickness(0, 0, 6, 0),
                Fill = ToolbarStyleChrome.StyleAccentBrush(capturedStyle),
                VerticalAlignment = VerticalAlignment.Center
            });
            pillContent.Children.Add(new TextBlock
            {
                Text = ActionsBarStyleCatalog.DisplayName(capturedStyle),
                FontSize = 11.5,
                VerticalAlignment = VerticalAlignment.Center
            });
            var pill = new Button
            {
                Content = pillContent,
                Padding = new Thickness(9, 4, 10, 4),
                Margin = new Thickness(0, 0, 6, 6),
                Cursor = System.Windows.Input.Cursors.Hand
            };
            pill.Click += (_, _) => SelectToolbarStyle(capturedStyle);
            stylePillButtons.Add((capturedStyle, pill));
            styleStrip.Children.Add(pill);
        }
        selectionTools.Children.Add(styleStrip);
        selectionTools.Children.Add(toolbarPreviewStage);
        RefreshToolbarStylePreview();

        SettingsLayout.Row(selectionTools, "框选常用按钮",
            RecordingWindow.Button("自定义…", () =>
            {
                if (new SelectionToolbarSettingsWindow(settings) { Owner = window }.ShowDialog() == true)
                    RefreshToolbarStylePreview();
            }), "调整框选后展示的按钮顺序或收纳进「更多」");

        var borders = SettingsLayout.Group(captureOptions, "选区边框");
        settings.SelectionBorder = SelectionBorderCatalog.ResolveStyle(settings.SelectionBorder);
        settings.SelectionBorderMotion = SelectionBorderCatalog.ResolveMotion(settings.SelectionBorder, settings.SelectionBorderMotion);
        settings.SelectionBorderPalette = SelectionBorderCatalog.ResolvePalette(settings.SelectionBorder, settings.SelectionBorderPalette);
        var preview = new SelectionBorder(settings.SelectionBorder, settings.SelectionBorderMotion, settings.SelectionBorderPalette);
        var sample = new Grid { Height = 108, IsHitTestVisible = false, ClipToBounds = true, UseLayoutRounding = true };
        sample.ColumnDefinitions.Add(new ColumnDefinition());
        sample.ColumnDefinitions.Add(new ColumnDefinition());
        sample.Children.Add(new Border { Background = SnapTheme.Brush(0xf5f7fa) });
        var darkHalf = new Border { Background = SnapTheme.Brush(0x161c25) };
        Grid.SetColumn(darkHalf, 1);
        sample.Children.Add(darkHalf);
        var tint = new System.Windows.Shapes.Path { Fill = SnapTheme.Brush(0, 64) };
        Grid.SetColumnSpan(tint, 2);
        Grid.SetColumnSpan(preview, 2);
        sample.Children.Add(tint);
        sample.Children.Add(preview);
        void PreviewBorder()
        {
            if (sample.ActualWidth < 60) return;
            var bounds = new Rect(0, 0, sample.ActualWidth, sample.ActualHeight);
            sample.Clip = new RectangleGeometry(bounds, 6, 6);
            var selection = bounds;
            selection.Inflate(-Math.Max(28, bounds.Width * 0.18), -25);
            tint.Data = new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(bounds), new RectangleGeometry(selection));
            preview.Update(selection, true, settings.SelectionBorder, settings.SelectionBorderMotion, settings.SelectionBorderPalette);
        }
        sample.SizeChanged += (_, _) => PreviewBorder();
        var borderStyleBox = new ComboBox { ItemsSource = SelectionBorderCatalog.Styles, SelectedItem = settings.SelectionBorder, Width = 152 };
        var borderMotionBox = new ComboBox { ItemsSource = SelectionBorderCatalog.MotionsFor(settings.SelectionBorder), SelectedItem = settings.SelectionBorderMotion, Width = 152 };
        var borderPaletteBox = new ComboBox { ItemsSource = SelectionBorderCatalog.PalettesFor(settings.SelectionBorder), SelectedItem = settings.SelectionBorderPalette, Width = 152 };
        bool syncingBorderBoxes = false;
        borderStyleBox.SelectionChanged += (_, _) =>
        {
            if (syncingBorderBoxes || borderStyleBox.SelectedItem is not string chosen) return;
            syncingBorderBoxes = true;
            settings.SelectionBorder = chosen;
            settings.SelectionBorderMotion = SelectionBorderCatalog.ResolveMotion(chosen, settings.SelectionBorderMotion);
            settings.SelectionBorderPalette = SelectionBorderCatalog.ResolvePalette(chosen, settings.SelectionBorderPalette);
            borderMotionBox.ItemsSource = SelectionBorderCatalog.MotionsFor(chosen);
            borderMotionBox.SelectedItem = settings.SelectionBorderMotion;
            borderPaletteBox.ItemsSource = SelectionBorderCatalog.PalettesFor(chosen);
            borderPaletteBox.SelectedItem = settings.SelectionBorderPalette;
            syncingBorderBoxes = false;
            settings.Save();
            PreviewBorder();
        };
        borderMotionBox.SelectionChanged += (_, _) =>
        {
            if (syncingBorderBoxes || borderMotionBox.SelectedItem is not string m) return;
            settings.SelectionBorderMotion = m;
            settings.Save();
            PreviewBorder();
        };
        borderPaletteBox.SelectionChanged += (_, _) =>
        {
            if (syncingBorderBoxes || borderPaletteBox.SelectedItem is not string p) return;
            settings.SelectionBorderPalette = p;
            settings.Save();
            PreviewBorder();
        };
        SettingsLayout.Row(borders, "边框风格", borderStyleBox);
        SettingsLayout.Row(borders, "动态效果", borderMotionBox);
        SettingsLayout.Row(borders, "主题配色", borderPaletteBox);
        borders.Children.Add(new Border { Child = sample, Margin = new Thickness(16, 4, 16, 14) });
        var behavior = SettingsLayout.Group(captureOptions, "行为");
        Option(behavior, "截图时隐藏桌面图标", settings.HideDesktopIcons, v => settings.HideDesktopIcons = v);
        Option(behavior, "播放快门声", settings.ShutterSound, v => settings.ShutterSound = v);
        Option(behavior, "自动复制到剪贴板", settings.CopyAfterConfirm, v => settings.CopyAfterConfirm = v);
        Option(behavior, "自动保存到文件", settings.SaveAfterConfirm, v => settings.SaveAfterConfirm = v);
        var assist = SettingsLayout.Group(captureOptions, "选区辅助");
        Option(assist, "自动吸附窗口与控件", settings.AutoSnapSelection, v => settings.AutoSnapSelection = v,
            "待选状态下悬停自动识别窗口与界面元素，滚轮可放大或缩小范围，按 Tab 选中全屏");
        Option(assist, "显示放大镜", settings.ShowMagnifier, v => settings.ShowMagnifier = v,
            "待选状态下按 C 复制色值，按 Shift 切换 HEX / RGB / HSL / HSV");
        Option(assist, "显示选区尺寸", settings.ShowSelectionSize, v => settings.ShowSelectionSize = v);

        var snapshotGroup = SettingsLayout.Group(captureOptions, "应用快照");
        var triggerBox = new ComboBox
        {
            ItemsSource = AppSnapshotCatalog.Triggers.Select(t => t.Title).ToArray(),
            SelectedItem = AppSnapshotCatalog.TriggerTitle(AppSnapshotCatalog.ParseTrigger(settings.AppSnapshotTrigger)),
            Width = 152
        };
        triggerBox.SelectionChanged += (_, _) =>
        {
            if (triggerBox.SelectedIndex < 0 || triggerBox.SelectedIndex >= AppSnapshotCatalog.Triggers.Length) return;
            settings.AppSnapshotTrigger = AppSnapshotCatalog.Triggers[triggerBox.SelectedIndex].Kind.ToString();
            settings.Save();
            BindHotkeys();
            Refresh();
        };
        SettingsLayout.Row(snapshotGroup, "触发快捷键", triggerBox, "双击修饰键直接截取最前面应用窗口，也可在「快捷键」中自定义组合键");
        var snapshotOutputBox = new ComboBox
        {
            ItemsSource = AppSnapshotCatalog.Outputs.Select(o => o.Title).ToArray(),
            SelectedItem = AppSnapshotCatalog.OutputTitle(AppSnapshotCatalog.ParseOutput(settings.AppSnapshotOutput)),
            Width = 152
        };
        snapshotOutputBox.SelectionChanged += (_, _) =>
        {
            if (snapshotOutputBox.SelectedIndex < 0 || snapshotOutputBox.SelectedIndex >= AppSnapshotCatalog.Outputs.Length) return;
            settings.AppSnapshotOutput = AppSnapshotCatalog.Outputs[snapshotOutputBox.SelectedIndex].Kind.ToString();
            settings.Save();
        };
        SettingsLayout.Row(snapshotGroup, "应用快照目标位置", snapshotOutputBox);
        var output = SettingsLayout.Group(captureOptions, "输出");
        var namingPreview = new TextBlock
        {
            FontSize = 11.5, Margin = new Thickness(16, 0, 16, 12), TextWrapping = TextWrapping.Wrap
        };
        namingPreview.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        void UpdateNamingPreview() =>
            namingPreview.Text = $"命名示例：{FileNaming.ExampleFileName(settings.NamingMode, settings.FileNamePrefix, settings.SaveFormat)}";

        AddChoice(output, "保存格式", Settings.SaveFormats, settings.SaveFormat, choice =>
        {
            settings.SaveFormat = choice;
            UpdateNamingPreview();
        });
        var namingLabels = FileNaming.Modes.Select(m => m.DisplayName).ToArray();
        var namingBox = new ComboBox
        {
            ItemsSource = namingLabels,
            SelectedItem = FileNaming.DisplayName(settings.NamingMode),
            Width = 170
        };
        var prefixBox = new TextBox { Text = settings.FileNamePrefix, Width = 170 };
        var prefixContainer = new StackPanel();
        SettingsLayout.Row(prefixContainer, "自定义前缀", prefixBox);
        void SyncPrefixVisibility() =>
            prefixContainer.Visibility = settings.NamingMode == CaptureFileNamingMode.CustomPrefixSequence
                ? Visibility.Visible : Visibility.Collapsed;
        namingBox.SelectionChanged += (_, _) =>
        {
            if (namingBox.SelectedIndex >= 0 && namingBox.SelectedIndex < FileNaming.Modes.Length)
            {
                settings.NamingMode = FileNaming.Modes[namingBox.SelectedIndex].Mode;
                settings.Save();
                SyncPrefixVisibility();
                UpdateNamingPreview();
            }
        };
        prefixBox.TextChanged += (_, _) =>
        {
            settings.FileNamePrefix = prefixBox.Text.Trim();
            settings.Save();
            UpdateNamingPreview();
        };
        SettingsLayout.Row(output, "文件命名", namingBox);
        output.Children.Add(prefixContainer);
        output.Children.Add(namingPreview);
        SyncPrefixVisibility();
        UpdateNamingPreview();
        var folder = new StackPanel { Orientation = Orientation.Horizontal };
        var path = new TextBlock { Text = settings.OutputFolder, ToolTip = settings.OutputFolder, MaxWidth = 190,
            TextTrimming = TextTrimming.CharacterEllipsis, FontSize = 11, VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 8, 0) };
        path.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        folder.Children.Add(path);
        folder.Children.Add(RecordingWindow.Button("更改…", () =>
        {
            var picker = new OpenFolderDialog { InitialDirectory = settings.OutputFolder };
            if (picker.ShowDialog(window) == true)
            {
                settings.OutputFolder = picker.FolderName;
                settings.Save();
                path.Text = picker.FolderName;
                path.ToolTip = picker.FolderName;
            }
        }));
        SettingsLayout.Row(output, "保存目录", folder);

        var defaults = SettingsLayout.Group(annotation, "工具默认值");
        SettingsLayout.Slider(defaults, "默认线宽", 1, 12, settings.DefaultLineWidth, 1, v => settings.DefaultLineWidth = v, settings.Save);
        SettingsLayout.Slider(defaults, "默认字号", 10, 48, settings.DefaultFontSize, 1, v => settings.DefaultFontSize = v, settings.Save);
        SettingsLayout.Slider(defaults, "马赛克像素块", 4, 40, settings.DefaultMosaicBlockSize, 1, v => settings.DefaultMosaicBlockSize = (int)v, settings.Save, " px");
        Option(SettingsLayout.Group(annotation, "智能"), "马赛克自动识别人脸", settings.AutoMosaicFaces, v => settings.AutoMosaicFaces = v);

        var video = SettingsLayout.Group(recordOptions, "画面");
        AddChoice(video, "帧率", new[] { 30, 60 }, settings.RecordFrameRate == 60 ? 60 : 30, rate => settings.RecordFrameRate = rate, 88);
        Option(video, "包含光标", settings.RecordCursor, v => settings.RecordCursor = v);

        var effectsGroup = SettingsLayout.Group(recordOptions, "演示与鼠标动效");
        var mousePreview = new RecordingMouseEffectsPreview
        {
            Height = 112,
            ShowsClicks = settings.RecordShowClicks,
            ShowsScrolls = settings.RecordShowScrolls,
            ClickStyle = RecordingMouseEffectCatalog.ResolveClickStyle(settings.RecordClickStyle),
            ScrollStyle = RecordingMouseEffectCatalog.ResolveScrollStyle(settings.RecordScrollStyle),
            Palette = RecordingMouseEffectCatalog.ResolvePalette(settings.RecordEffectPalette),
            EffectScale = settings.RecordEffectScale
        };
        Option(effectsGroup, "摄像头画中画", settings.RecordCamera, v => settings.RecordCamera = v);
        Option(effectsGroup, "显示快捷键", settings.RecordShowKeys, v => settings.RecordShowKeys = v);
        Option(effectsGroup, "显示鼠标点击", settings.RecordShowClicks, v =>
        {
            settings.RecordShowClicks = v;
            mousePreview.ShowsClicks = v;
            mousePreview.Refresh();
        });
        Option(effectsGroup, "显示滚轮滑动", settings.RecordShowScrolls, v =>
        {
            settings.RecordShowScrolls = v;
            mousePreview.ShowsScrolls = v;
            mousePreview.Refresh();
        });
        AddChoice(effectsGroup, "点击动效样式", RecordingMouseEffectCatalog.ClickStyles,
            RecordingMouseEffectCatalog.ResolveClickStyle(settings.RecordClickStyle),
            s => { settings.RecordClickStyle = s; mousePreview.ClickStyle = s; mousePreview.Refresh(); }, 152);
        AddChoice(effectsGroup, "滚轮动效样式", RecordingMouseEffectCatalog.ScrollStyles,
            RecordingMouseEffectCatalog.ResolveScrollStyle(settings.RecordScrollStyle),
            s => { settings.RecordScrollStyle = s; mousePreview.ScrollStyle = s; mousePreview.Refresh(); }, 152);
        AddChoice(effectsGroup, "动效配色", RecordingMouseEffectCatalog.Palettes,
            RecordingMouseEffectCatalog.ResolvePalette(settings.RecordEffectPalette),
            p => { settings.RecordEffectPalette = p; mousePreview.Palette = p; mousePreview.Refresh(); }, 152);
        SettingsLayout.Slider(effectsGroup, "动效尺寸", 75, 145, Math.Round(settings.RecordEffectScale * 100), 5,
            v => { settings.RecordEffectScale = v / 100d; mousePreview.EffectScale = settings.RecordEffectScale; mousePreview.Refresh(); },
            settings.Save, "%");
        effectsGroup.Children.Add(new Border
        {
            Child = mousePreview,
            CornerRadius = new CornerRadius(8),
            ClipToBounds = true,
            Margin = new Thickness(16, 4, 16, 14)
        });

        var audio = SettingsLayout.Group(recordOptions, "声音");
        Option(audio, "录制系统声音", settings.RecordSystemAudio, v => settings.RecordSystemAudio = v);
        Option(audio, "录制麦克风", settings.RecordMicrophone, v => settings.RecordMicrophone = v);

        SettingsLayout.Row(SettingsLayout.Group(privacy, "识别与打码"), "脱敏规则与识别模型",
            RecordingWindow.Button("打开设置…", RecognitionService.OpenSettings));
        SettingsLayout.Row(SettingsLayout.Group(pin, "分组"), "贴图分组", RecordingWindow.Button("管理…", pins.Groups));
        Option(SettingsLayout.Group(pin, "截图"), "普通截图包含桌面贴图", settings.IncludePinsInScreenshots,
            v => settings.IncludePinsInScreenshots = v, "将可见贴图一起截入区域或全屏截图。");
        pin.Children.Add(pins.PreferencesContent());
        var product = SettingsLayout.Group(about, "TapSnap");
        var versionBadge = new TextBlock { Text = versionText, FontSize = 12, VerticalAlignment = VerticalAlignment.Center };
        versionBadge.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
        SettingsLayout.Row(product, "当前版本", versionBadge);
        Option(product, "自动检查更新", settings.AutoCheckUpdates, v =>
        {
            settings.AutoCheckUpdates = v;
            updater.SetAutoCheckEnabled(v);
        });
        var checkUpdateButton = RecordingWindow.Button(
            updater.AvailableUpdate is { } availableUpdate ? $"更新到 {availableUpdate.Tag}…" : "检查更新…",
            () => updater.OpenAvailableOrCheck(window));
        SettingsLayout.Row(product, "软件更新", checkUpdateButton);
        SettingsLayout.Row(product, "使用指南", RecordingWindow.Button("打开…", ShowGuide));
        SettingsLayout.Row(product, "桌面截图", RecordingWindow.Button("检查权限", CheckCapture));

        void Refresh()
        {
            keys.Children.Clear();
            var conflictGroup = SettingsLayout.Group(keys, "冲突处理");
            Option(conflictGroup, "尝试优先响应冲突组合", settings.PreferPriorityHotkeys,
                value => { settings.PreferPriorityHotkeys = value; BindHotkeys(); Refresh(); });
            conflictGroup.ToolTip = "检测到冲突时尝试响应；系统保留快捷键仍由 Windows 处理";
            var bindings = SettingsLayout.Group(keys, "全局快捷键");
            foreach (var (id, definition) in hotkeyActions)
            {
                var button = RecordingWindow.Button("录制", () => EditShortcut(id, operation: false));
                AutomationProperties.SetName(button, $"录制{definition.Title}快捷键");
                var snapTrigger = AppSnapshotCatalog.ParseTrigger(settings.AppSnapshotTrigger);
                string displayed = id == "appSnapshot" &&
                    snapTrigger is AppSnapshotTriggerKind.DoubleCtrl or AppSnapshotTriggerKind.DoubleAlt or AppSnapshotTriggerKind.DoubleShift
                    ? AppSnapshotCatalog.TriggerTitle(snapTrigger)
                    : settings.Hotkeys.TryGetValue(id, out var key) ? Shortcuts.Display(key) : "未分配";
                SettingsLayout.Row(bindings, definition.Title, button, displayed
                    + (conflicts.Contains(id) ? "（被系统或其他应用占用）" : priorityHotkeys.Contains(id) ? "（优先响应）" : ""));
            }
            var operationBindings = SettingsLayout.Group(keys, "框选与编辑");
            foreach (var operation in OperationShortcut.All)
            {
                var button = RecordingWindow.Button("录制", () => EditShortcut(operation.Id, operation: true));
                AutomationProperties.SetName(button, $"录制{operation.Title}快捷键");
                string displayed = operation.Binding(settings.OperationHotkeys) is { } key ? Shortcuts.Display(key) : "未分配";
                SettingsLayout.Row(operationBindings, operation.Title, button, displayed);
            }
            var reset = RecordingWindow.Button("恢复默认快捷键", () =>
            {
                settings.Hotkeys = Settings.Defaults();
                settings.OperationHotkeys = null;
                settings.AppSnapshotTrigger = nameof(AppSnapshotTriggerKind.DoubleCtrl);
                settings.Save();
                triggerBox.SelectedItem = AppSnapshotCatalog.TriggerTitle(AppSnapshotTriggerKind.DoubleCtrl);
                BindHotkeys();
                UpdateEditorShortcuts();
                Refresh();
            });
            reset.HorizontalAlignment = HorizontalAlignment.Left;
            keys.Children.Add(reset);
        }

        void EditShortcut(string id, bool operation)
        {
            Hotkey? recorded;
            shortcuts.SetDoubleTap(AppSnapshotTriggerKind.Off, null);
            for (int slot = 1; slot <= hotkeyActions.Count; slot++) shortcuts.Unbind(slot);
            try { recorded = Shortcuts.Record(window, allowsSingleKeys: operation); }
            finally { BindHotkeys(); }
            if (recorded is not { } key) return;
            if (key.KeyCode != 0)
            {
                var globalConflict = hotkeyActions.FirstOrDefault(pair => (operation || pair.Key != id) &&
                    settings.Hotkeys.GetValueOrDefault(pair.Key) == key).Value.Title;
                var operationConflict = OperationShortcut.All.FirstOrDefault(action => (!operation || action.Id != id) &&
                    action.Binding(settings.OperationHotkeys) == key);
                string? conflict = globalConflict ?? operationConflict?.Title;
                if (conflict is not null)
                {
                    MessageBox.Show(window, $"该快捷键已分配给“{conflict}”，请更换键位。", "快捷键冲突");
                    return;
                }
            }
            var bindings = operation
                ? new Dictionary<string, Hotkey>(settings.OperationHotkeys ?? OperationShortcut.Defaults)
                : settings.Hotkeys;
            if (key.KeyCode == 0) bindings.Remove(id);
            else bindings[id] = key;
            if (!operation && id == "appSnapshot" && key.KeyCode != 0)
            {
                settings.AppSnapshotTrigger = nameof(AppSnapshotTriggerKind.CustomShortcut);
                triggerBox.SelectedItem = AppSnapshotCatalog.TriggerTitle(AppSnapshotTriggerKind.CustomShortcut);
            }
            if (operation) settings.OperationHotkeys = bindings;
            settings.Save();
            if (operation) UpdateEditorShortcuts();
            else BindHotkeys();
            Refresh();
        }

        void UpdateEditorShortcuts()
        {
            foreach (var editor in app.Windows.OfType<EditorWindow>())
                editor.ApplyOperationHotkeys(settings.OperationHotkeys);
        }
        Refresh();
        SelectSection(settings.LastSettingsSection ?? "general", saveSelection: false);
        window.Show();
    }

    private void ToggleDesktop(bool ball)
    {
        if (ball) settings.ShowToolBall = !settings.ShowToolBall;
        else settings.ShowDesktopToolbar = !settings.ShowDesktopToolbar;
        var existing = ball ? toolBall : desktopBar;
        if (existing != null) existing.Close();
        else ShowDesktop(ball);
        settings.Save();
    }

    private void ShowDesktop(bool ball)
    {
        var window = new Window
        {
            Title = ball ? "TapSnap 悬浮球" : "TapSnap 桌面工具栏",
            SizeToContent = SizeToContent.WidthAndHeight, WindowStyle = WindowStyle.None, ResizeMode = ResizeMode.NoResize,
            Topmost = true, ShowInTaskbar = false, ShowActivated = false, AllowsTransparency = true,
            Background = Brushes.Transparent, UseLayoutRounding = true
        };
        var tools = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var chrome = new Border
        {
            Child = tools, Height = ball ? 46 : 34, CornerRadius = new CornerRadius(ball ? 24 : 10),
            BorderThickness = new Thickness(1), Margin = new Thickness(ball ? 3 : 8), Padding = new Thickness(ball ? 0 : 7, 0, ball ? 0 : 7, 0),
            Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 12, ShadowDepth = 3, Direction = 270, Opacity = .20 }
        };
        chrome.SetResourceReference(Border.BackgroundProperty, "Snap.Panel");
        chrome.SetResourceReference(Border.BorderBrushProperty, "Snap.Border");
        window.Content = chrome;
        if (ball)
        {
            window.Opacity = 0.78;
            window.MouseEnter += (_, _) => window.Opacity = 1;
            window.MouseLeave += (_, _) => window.Opacity = 0.78;
        }
        Button Icon(string symbol, string title, Action action, double width = 28, double height = 28, double size = 15)
        {
            var button = new Button { Content = ToolbarGlyph.Make(symbol, size), Width = width, Height = height,
                ToolTip = title, VerticalAlignment = VerticalAlignment.Center, Cursor = System.Windows.Input.Cursors.Hand };
            button.SetResourceReference(FrameworkElement.StyleProperty, "SnapGhost");
            AutomationProperties.SetName(button, title);
            button.Click += (_, _) => Invoke(action);
            return button;
        }
        var handle = ball
            ? Icon("frame", "单击截图，右键打开工具", () => Select(CaptureAction.Edit), 44, 44, 22)
            : Icon("grip", "拖动工具栏", () => { }, width: 17, size: 12);
        if (ball) handle.Clip = new EllipseGeometry(new Point(22, 22), 22, 22);
        else handle.Cursor = System.Windows.Input.Cursors.SizeAll;
        var items = new (string Key, string Glyph)[] { ("capture", "⌗"), ("clipboardPin", "pin"), ("longShot", "↕"),
            ("record", "●"), ("ocr", "⌑"), ("history", "clipboard") };
        var context = new ContextMenu();
        foreach (var (key, glyph) in items)
        {
            var command = hotkeyActions[key];
            if (!ball) tools.Children.Add(Icon(glyph, command.Title, command.Action));
            var item = new MenuItem { Header = command.Title };
            item.Click += (_, _) => Invoke(command.Action);
            context.Items.Add(item);
        }
        context.Items.Add(new Separator());
        var close = new MenuItem { Header = ball ? "隐藏悬浮球" : "隐藏桌面工具栏" };
        close.Click += (_, _) => ToggleDesktop(ball);
        context.Items.Add(close);
        tools.Children.Insert(0, handle);
        chrome.ContextMenu = context;
        handle.PreviewMouseMove += (_, e) =>
        {
            if (e.LeftButton != System.Windows.Input.MouseButtonState.Pressed) return;
            e.Handled = true;
            window.DragMove();
            if (Desktop.TryWindowBounds(window, out var bounds))
            {
                if (ball)
                {
                    var area = Forms.Screen.FromPoint(new System.Drawing.Point(bounds.Left + bounds.Width / 2,
                        bounds.Top + bounds.Height / 2)).WorkingArea;
                    int x = bounds.Left + bounds.Width / 2 < area.Left + area.Width / 2
                        ? area.Left + 7 : area.Right - bounds.Width - 7;
                    int y = Math.Clamp(bounds.Y, area.Top, Math.Max(area.Top, area.Bottom - bounds.Height));
                    Desktop.Place(window, new DrawingRect(x, y, 1, 1), true);
                    settings.ToolBallX = x;
                    settings.ToolBallY = y;
                }
                else { settings.DesktopToolbarX = bounds.X; settings.DesktopToolbarY = bounds.Y; }
                settings.Save();
            }
        };
        window.SourceInitialized += (_, _) => Desktop.Exclude(window);
        window.Loaded += (_, _) =>
        {
            var r = Desktop.CursorMonitor;
            int x = ball ? settings.ToolBallX : settings.DesktopToolbarX;
            int y = ball ? settings.ToolBallY : settings.DesktopToolbarY;
            if (!Desktop.Monitors().Any(m => m.Bounds.Contains(x, y))) { x = r.Left + 25; y = r.Top + 50; }
            Desktop.Place(window, new DrawingRect(x, y, 1, 1), true);
        };
        window.Closed += (_, _) => { if (ball) toolBall = null; else desktopBar = null; };
        if (ball) toolBall = window; else desktopBar = window;
        window.Show();
    }

    private void ShowGuide()
    {
        var window = new Window { Title = "TapSnap 使用指南", Width = 465, Height = 470, WindowStartupLocation = WindowStartupLocation.CenterScreen };
        SnapTheme.StyleWindow(window);
        var list = new StackPanel { Margin = new Thickness(15) };
        var items = new (string Title, string Steps, Action Start)[]
        {
            ("区域截图与标注", "拖动框选，按回车打开编辑器。拖动标题栏可移动整个编辑窗口。", () => Select(CaptureAction.Edit)),
            ("长截图", "框选后滚动内容，可以指定实际滚动视口。", () => Select(CaptureAction.LongShot)),
            ("录屏和 GIF", "选择区域，完成后在预览中选择区间并复制 GIF。", ToggleRecording),
            ("贴图", "截图后点贴图，或把剪贴板图片贴在桌面上。", () => Select(CaptureAction.Pin)),
            ("隐私打码", "自动识别后检查遮盖框，再复制或保存。", () => Select(CaptureAction.Privacy)),
            ("文字识别", "选择文字区域，核对识别结果并复制。", () => Select(CaptureAction.Text)),
            ("剪贴板历史", "拖动标题区移动面板，点击记录还原。", ToggleHistory),
            ("录制快捷键", "在设置里点击录制，按下你想用的组合。", ShowSettings)
        };
        foreach (var item in items)
        {
            list.Children.Add(RecordingWindow.Button(item.Title + "  ·  开始", () => { window.Close(); Invoke(item.Start); }));
            list.Children.Add(new TextBlock { Text = item.Steps, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(5, 0, 5, 8) });
        }
        window.Content = new ScrollViewer { Content = list };
        window.Show();
    }

    private void CheckCapture()
    {
        var image = Desktop.Capture(Desktop.CursorMonitor);
        Info($"桌面抓屏可用（{image.PixelWidth} × {image.PixelHeight}）。"
            + (conflicts.Count > 0 ? " 可在设置中修改被占用的快捷键。" : " 已注册当前配置的快捷键。"));
    }

    private void Info(string message, bool error = false) => MessageBox.Show(message, "TapSnap", MessageBoxButton.OK,
        error ? MessageBoxImage.Error : MessageBoxImage.Information);

    public void PrepareToExit()
    {
        if (exiting) return;
        toast.Dismiss();
        galleryWindow?.Close();
        dropZoneWindow?.Close();
        dropZoneSensor?.Close();
        clipboardWindow?.Close();
        recent?.Dispose();
        pins.Shutdown();
        exiting = true;
    }

    public void Dispose()
    {
        PrepareToExit();
        updater.Dispose();
        shortcuts.Dispose();
        history.Dispose();
        tray.Visible = false;
        tray.Dispose();
    }
}
