using System;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using Microsoft.Win32;

namespace TapSnap.Windows;

internal sealed class AppUpdater : IDisposable
{
    private const string UninstallRegistryKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\TapSnap";

    private static readonly HttpClient Client = CreateHttpClient();

    private readonly Settings settings;
    private readonly StatusToast toast;
    private readonly Func<bool> isBusy;
    private readonly Action exitForInstall;
    private readonly DispatcherTimer initialTimer = new() { Interval = TimeSpan.FromSeconds(15) };
    private readonly DispatcherTimer periodicTimer = new() { Interval = TimeSpan.FromHours(6) };
    private readonly CancellationTokenSource lifetimeCts = new();
    private UpdateDialog? openDialog;
    private string? toastedTag;
    private bool checking;
    private bool disposed;

    public UpdateReleaseInfo? AvailableUpdate { get; private set; }
    public event Action? AvailabilityChanged;

    public AppUpdater(Settings settings, StatusToast toast, Func<bool> isBusy, Action exitForInstall)
    {
        this.settings = settings;
        this.toast = toast;
        this.isBusy = isBusy;
        this.exitForInstall = exitForInstall;

        initialTimer.Tick += (_, _) =>
        {
            initialTimer.Stop();
            if (settings.AutoCheckUpdates)
                _ = CheckForUpdatesAsync(interactive: false);
        };
        periodicTimer.Tick += (_, _) =>
        {
            if (settings.AutoCheckUpdates)
                _ = CheckForUpdatesAsync(interactive: false);
        };
    }

    public void Start()
    {
        if (disposed || !settings.AutoCheckUpdates) return;
        initialTimer.Start();
        periodicTimer.Start();
    }

    public void SetAutoCheckEnabled(bool enabled)
    {
        if (disposed) return;
        if (enabled)
        {
            periodicTimer.Start();
        }
        else
        {
            initialTimer.Stop();
            periodicTimer.Stop();
        }
    }

    public void OpenAvailableOrCheck(Window? owner = null)
    {
        if (AvailableUpdate is { } update)
            ShowUpdateDialog(update, owner);
        else
            _ = CheckForUpdatesAsync(interactive: true, owner: owner);
    }

    public async Task CheckForUpdatesAsync(bool interactive, Window? owner = null)
    {
        if (disposed || checking) return;
        if (!interactive && isBusy()) return;

        checking = true;
        try
        {
            if (interactive)
                toast.Show("正在检查更新…", durationSeconds: 2.0);

            string json = await FetchStringAsync(UpdateMetadata.LatestReleaseApiUrl, lifetimeCts.Token);
            if (disposed) return;

            string current = CurrentVersionString();
            var release = UpdateMetadata.ParseReleaseJson(json, CurrentArchTag());
            if (release is null || release.IsPrerelease || !UpdateMetadata.IsNewerVersion(current, release.Tag))
            {
                if (AvailableUpdate is not null)
                {
                    AvailableUpdate = null;
                    AvailabilityChanged?.Invoke();
                }
                if (interactive)
                    toast.Show($"当前已是最新版本（{UpdateMetadata.FormatDisplayVersion(current)}）");
                return;
            }

            bool changed = !string.Equals(AvailableUpdate?.Tag, release.Tag, StringComparison.OrdinalIgnoreCase);
            AvailableUpdate = release;
            if (changed)
                AvailabilityChanged?.Invoke();

            if (interactive)
            {
                ShowUpdateDialog(release, owner);
                return;
            }

            if (!string.Equals(settings.IgnoredUpdateVersion, release.Tag, StringComparison.OrdinalIgnoreCase) &&
                !string.Equals(toastedTag, release.Tag, StringComparison.OrdinalIgnoreCase) &&
                !isBusy())
            {
                toastedTag = release.Tag;
                toast.Show($"发现新版本 {release.Tag}", actionTitle: "查看更新",
                    onAction: () => ShowUpdateDialog(release, null), durationSeconds: 5.5);
            }
        }
        catch (OperationCanceledException) when (lifetimeCts.IsCancellationRequested)
        {
        }
        catch (Exception error)
        {
            if (interactive && !disposed)
            {
                toast.Show($"检查更新失败：{error.Message}", actionTitle: "打开发布页",
                    onAction: () => OpenUrl(UpdateMetadata.ReleasesPageUrl), durationSeconds: 4.5);
            }
        }
        finally
        {
            checking = false;
        }
    }

    private void ShowUpdateDialog(UpdateReleaseInfo release, Window? owner)
    {
        if (disposed) return;
        if (openDialog is { IsVisible: true })
        {
            openDialog.Activate();
            return;
        }

        bool installed = IsInstalledBuild();
        var dialog = new UpdateDialog(
            release,
            CurrentVersionString(),
            CurrentArchTag(),
            installed,
            onIgnore: () =>
            {
                settings.IgnoredUpdateVersion = release.Tag;
                settings.Save();
            },
            onInstallReady: installerPath =>
            {
                Process.Start(new ProcessStartInfo(installerPath) { UseShellExecute = true });
                exitForInstall();
            },
            onPortableReady: zipPath =>
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{zipPath}\"") { UseShellExecute = true });
                toast.Show("已下载新版压缩包，解压覆盖即可完成更新", durationSeconds: 4.0);
            });

        if (owner is { IsVisible: true })
        {
            dialog.Owner = owner;
            dialog.WindowStartupLocation = WindowStartupLocation.CenterOwner;
        }
        openDialog = dialog;
        dialog.Closed += (_, _) => { if (openDialog == dialog) openDialog = null; };
        dialog.Show();
        dialog.Activate();
    }

    internal static string CurrentVersionString()
    {
        var asm = Assembly.GetExecutingAssembly();
        var info = asm.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion;
        if (!string.IsNullOrWhiteSpace(info))
            return info.Split('+')[0].TrimStart('v', 'V');
        if (asm.GetName().Version is { } v)
            return $"{v.Major}.{v.Minor}.{Math.Max(0, v.Build)}";
        return "0.2.0";
    }

    internal static string FormatDisplayVersion(string raw) => UpdateMetadata.FormatDisplayVersion(raw);

    internal static string CurrentArchTag() =>
        RuntimeInformation.ProcessArchitecture == Architecture.Arm64 ? "arm64" : "x64";

    internal static bool IsInstalledBuild()
    {
        try
        {
            string? exe = Environment.ProcessPath;
            if (string.IsNullOrWhiteSpace(exe)) return false;
            string fullExe = Path.GetFullPath(exe);
            string? appDir = Path.GetDirectoryName(fullExe);
            if (!string.IsNullOrWhiteSpace(appDir))
            {
                string? parent = Directory.GetParent(appDir)?.FullName;
                if (!string.IsNullOrWhiteSpace(parent) && File.Exists(Path.Combine(parent, "Uninstall.exe")))
                    return true;
            }
            using var key = Registry.CurrentUser.OpenSubKey(UninstallRegistryKey);
            if (key?.GetValue("InstallLocation") is string installDir && !string.IsNullOrWhiteSpace(installDir))
            {
                string normalized = Path.GetFullPath(installDir).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
                if (fullExe.StartsWith(normalized, StringComparison.OrdinalIgnoreCase))
                    return true;
            }
        }
        catch
        {
        }
        return false;
    }

    internal static async Task<string> FetchStringAsync(string url, CancellationToken token)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, url);
        request.Headers.Accept.ParseAdd("application/vnd.github+json");
        using var response = await Client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, token);
        response.EnsureSuccessStatusCode();
        return await response.Content.ReadAsStringAsync(token);
    }

    internal static async Task<string> DownloadAndVerifyAsync(
        ReleaseAssetInfo asset,
        ReleaseAssetInfo? checksumAsset,
        IProgress<(double Progress, string Status)> progress,
        CancellationToken token)
    {
        string updatesDir = Path.Combine(Settings.DirectoryPath, "Updates");
        Directory.CreateDirectory(updatesDir);

        // Clean stale temporary downloads from previous update attempts.
        foreach (string stale in Directory.EnumerateFiles(updatesDir, "*.part"))
        {
            try { File.Delete(stale); } catch (IOException) { }
        }

        string? expectedHash = null;
        if (checksumAsset is not null)
        {
            progress.Report((0, "正在获取校验清单…"));
            string sums = await FetchStringAsync(checksumAsset.DownloadUrl, token);
            expectedHash = UpdateMetadata.ParseSha256Sums(sums, asset.Name);
        }

        string destination = Path.Combine(updatesDir, asset.Name);
        string partial = destination + ".part";
        try
        {
            using var response = await Client.GetAsync(asset.DownloadUrl, HttpCompletionOption.ResponseHeadersRead, token);
            response.EnsureSuccessStatusCode();
            long total = response.Content.Headers.ContentLength ?? asset.Size;

            await using (var remote = await response.Content.ReadAsStreamAsync(token))
            await using (var local = new FileStream(partial, FileMode.Create, FileAccess.Write, FileShare.None, 81920, true))
            {
                byte[] buffer = new byte[81920];
                long received = 0;
                long lastReport = 0;
                int read;
                while ((read = await remote.ReadAsync(buffer, token)) > 0)
                {
                    await local.WriteAsync(buffer.AsMemory(0, read), token);
                    received += read;
                    long now = Environment.TickCount64;
                    if (now - lastReport >= 80 || (total > 0 && received >= total))
                    {
                        lastReport = now;
                        double ratio = total > 0 ? Math.Clamp((double)received / total, 0, 1) : 0;
                        string detail = total > 0
                            ? $"正在下载… {FormatBytes(received)} / {FormatBytes(total)}（{ratio * 100:0}%）"
                            : $"正在下载… {FormatBytes(received)}";
                        progress.Report((ratio, detail));
                    }
                }
            }

            if (expectedHash is not null)
            {
                progress.Report((1, "正在校验 SHA-256 完整性…"));
                string actualHash = await ComputeSha256Async(partial, token);
                if (!actualHash.Equals(expectedHash, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidOperationException("安装包 SHA-256 校验未通过，已取消安装。");
            }

            File.Move(partial, destination, overwrite: true);
            return destination;
        }
        catch
        {
            try { if (File.Exists(partial)) File.Delete(partial); } catch (IOException) { }
            throw;
        }
    }

    private static async Task<string> ComputeSha256Async(string filePath, CancellationToken token)
    {
        await using var stream = new FileStream(filePath, FileMode.Open, FileAccess.Read, FileShare.Read, 81920, true);
        byte[] hash = await SHA256.HashDataAsync(stream, token);
        return Convert.ToHexString(hash).ToLowerInvariant();
    }

    private static string FormatBytes(long bytes) =>
        bytes >= 1024 * 1024
            ? $"{bytes / (1024.0 * 1024.0):0.0} MB"
            : $"{Math.Max(1, bytes / 1024.0):0} KB";

    internal static void OpenUrl(string url)
    {
        try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true }); }
        catch { }
    }

    private static HttpClient CreateHttpClient()
    {
        var client = new HttpClient { Timeout = TimeSpan.FromMinutes(10) };
        client.DefaultRequestHeaders.UserAgent.ParseAdd($"TapSnap-Windows/{CurrentVersionString()}");
        return client;
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        initialTimer.Stop();
        periodicTimer.Stop();
        lifetimeCts.Cancel();
        lifetimeCts.Dispose();
    }

    private sealed class UpdateDialog : Window
    {
        private readonly UpdateReleaseInfo release;
        private readonly bool installedBuild;
        private readonly Action<string> onInstallReady;
        private readonly Action<string> onPortableReady;
        private readonly ProgressBar progressBar;
        private readonly TextBlock statusText;
        private readonly Button primaryButton;
        private readonly Button laterButton;
        private readonly Button ignoreButton;
        private CancellationTokenSource? downloadCts;

        public UpdateDialog(
            UpdateReleaseInfo release,
            string currentVersion,
            string archTag,
            bool installedBuild,
            Action onIgnore,
            Action<string> onInstallReady,
            Action<string> onPortableReady)
        {
            this.release = release;
            this.installedBuild = installedBuild;
            this.onInstallReady = onInstallReady;
            this.onPortableReady = onPortableReady;

            Title = $"TapSnap 软件更新 · {release.Tag}";
            Width = 500;
            Height = 410;
            MinWidth = 440;
            MinHeight = 340;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            UseLayoutRounding = true;
            SetResourceReference(BackgroundProperty, "Snap.SettingsCanvas");
            SnapTheme.StyleWindow(this);

            var asset = PreferredAsset();
            string sizeLabel = asset is { Size: > 0 } ? $" · {FormatBytes(asset.Size)}" : "";
            string subtitle = $"当前版本 {FormatDisplayVersion(currentVersion)} → 最新版本 {release.Tag}（{archTag.ToUpperInvariant()}{sizeLabel}）";

            var root = new DockPanel { Margin = new Thickness(20, 18, 20, 18) };

            var header = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 14) };
            header.Children.Add(SettingsLayout.IconBadge("↓", 0x14abf2u, 0x0580dbu, 34));
            var headerText = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 0, 0) };
            headerText.Children.Add(new TextBlock
            {
                Text = $"发现新版本 {release.Tag}",
                FontSize = 16,
                FontWeight = FontWeights.SemiBold
            });
            var subBlock = new TextBlock { Text = subtitle, FontSize = 11.5, Margin = new Thickness(0, 2, 0, 0) };
            subBlock.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
            headerText.Children.Add(subBlock);
            header.Children.Add(headerText);
            DockPanel.SetDock(header, Dock.Top);
            root.Children.Add(header);

            var footer = new StackPanel { Margin = new Thickness(0, 12, 0, 0) };
            statusText = new TextBlock
            {
                FontSize = 11.5,
                Margin = new Thickness(0, 0, 0, 6),
                Visibility = Visibility.Collapsed
            };
            statusText.SetResourceReference(TextBlock.ForegroundProperty, "Snap.Muted");
            progressBar = new ProgressBar
            {
                Minimum = 0,
                Maximum = 100,
                Height = 6,
                Margin = new Thickness(0, 0, 0, 10),
                Visibility = Visibility.Collapsed
            };
            progressBar.SetResourceReference(Control.ForegroundProperty, "Snap.Accent");
            footer.Children.Add(statusText);
            footer.Children.Add(progressBar);

            var actionRow = new DockPanel();
            var leftActions = new StackPanel { Orientation = Orientation.Horizontal };
            ignoreButton = MakeButton("忽略此版本", () =>
            {
                onIgnore();
                Close();
            }, marginRight: 8);
            var releasePageBtn = MakeButton("查看发布页", () => OpenUrl(release.HtmlUrl));
            leftActions.Children.Add(ignoreButton);
            leftActions.Children.Add(releasePageBtn);

            var rightActions = new StackPanel { Orientation = Orientation.Horizontal };
            laterButton = MakeButton("稍后提醒", () =>
            {
                if (downloadCts is not null)
                {
                    downloadCts.Cancel();
                    return;
                }
                Close();
            }, marginRight: 8);

            string primaryLabel = asset is null
                ? "前往下载"
                : installedBuild && release.InstallerAsset is not null
                    ? "立即下载并安装"
                    : "下载新版并打开";
            primaryButton = MakeButton(primaryLabel, () => _ = StartDownloadAsync());
            primaryButton.SetResourceReference(StyleProperty, "SnapPrimary");
            primaryButton.MinWidth = 116;

            rightActions.Children.Add(laterButton);
            rightActions.Children.Add(primaryButton);
            DockPanel.SetDock(rightActions, Dock.Right);
            actionRow.Children.Add(rightActions);
            actionRow.Children.Add(leftActions);
            footer.Children.Add(actionRow);
            DockPanel.SetDock(footer, Dock.Bottom);
            root.Children.Add(footer);

            var notesBox = new TextBlock
            {
                Text = string.IsNullOrWhiteSpace(release.Notes)
                    ? $"TapSnap {release.Tag} 已发布，包含最新的交互优化与问题修复。"
                    : release.Notes,
                TextWrapping = TextWrapping.Wrap,
                FontSize = 12.5,
                LineHeight = 20,
                Padding = new Thickness(14, 12, 14, 12)
            };
            var notesScroll = new ScrollViewer
            {
                Content = notesBox,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto
            };
            var notesCard = new Border
            {
                Child = notesScroll,
                CornerRadius = new CornerRadius(10),
                BorderThickness = new Thickness(1),
                ClipToBounds = true
            };
            notesCard.SetResourceReference(Border.BackgroundProperty, "Snap.SettingsCard");
            notesCard.SetResourceReference(Border.BorderBrushProperty, "Snap.SettingsCardBorder");
            root.Children.Add(notesCard);

            Content = root;

            PreviewKeyDown += (_, e) =>
            {
                if (e.Key == Key.Escape && downloadCts is null)
                {
                    e.Handled = true;
                    Close();
                }
            };
            Closing += (_, _) => downloadCts?.Cancel();
        }

        private ReleaseAssetInfo? PreferredAsset() =>
            installedBuild
                ? release.InstallerAsset ?? release.PortableAsset
                : release.PortableAsset ?? release.InstallerAsset;

        private async Task StartDownloadAsync()
        {
            var asset = PreferredAsset();
            if (asset is null)
            {
                OpenUrl(release.HtmlUrl);
                Close();
                return;
            }
            if (downloadCts is not null) return;

            using var cts = new CancellationTokenSource();
            downloadCts = cts;
            primaryButton.IsEnabled = false;
            ignoreButton.IsEnabled = false;
            laterButton.Content = "取消下载";
            statusText.Visibility = Visibility.Visible;
            progressBar.Visibility = Visibility.Visible;
            progressBar.IsIndeterminate = true;
            statusText.Text = "正在连接 GitHub…";

            var progress = new Progress<(double Progress, string Status)>(update =>
            {
                statusText.Text = update.Status;
                if (update.Progress > 0)
                {
                    progressBar.IsIndeterminate = false;
                    progressBar.Value = update.Progress * 100.0;
                }
            });

            try
            {
                string downloadedPath = await DownloadAndVerifyAsync(asset, release.ChecksumAsset, progress, cts.Token);
                downloadCts = null;

                bool isInstaller = downloadedPath.EndsWith(".exe", StringComparison.OrdinalIgnoreCase);
                statusText.Text = isInstaller ? "校验通过，正在启动安装向导…" : "下载完成，正在打开所在目录…";
                Close();
                if (isInstaller)
                    onInstallReady(downloadedPath);
                else
                    onPortableReady(downloadedPath);
            }
            catch (OperationCanceledException)
            {
                statusText.Text = "已取消下载。";
                progressBar.Visibility = Visibility.Collapsed;
            }
            catch (Exception error)
            {
                statusText.Text = $"更新失败：{error.Message}";
                progressBar.Visibility = Visibility.Collapsed;
            }
            finally
            {
                downloadCts = null;
                primaryButton.IsEnabled = true;
                ignoreButton.IsEnabled = true;
                laterButton.Content = "稍后提醒";
            }
        }

        private static Button MakeButton(string label, Action action, double marginRight = 0)
        {
            var button = new Button
            {
                Content = label,
                Padding = new Thickness(12, 5, 12, 5),
                Margin = new Thickness(0, 0, marginRight, 0),
                Cursor = Cursors.Hand
            };
            button.Click += (_, _) => action();
            return button;
        }
    }
}
