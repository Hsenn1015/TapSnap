param([Parameter(Mandatory)][string]$Executable)
$ErrorActionPreference = 'Stop'

# Drive the shipped desktop executable and read the image it puts on the clipboard.
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class DesktopProbe {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowEx(int ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr module, IntPtr param);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr window);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    delegate bool EnumWindow(IntPtr hwnd, IntPtr unused);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindow visitor, IntPtr unused);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint message, UIntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool CloseClipboard();
    [DllImport("user32.dll")] static extern bool EmptyClipboard();
    [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr handle);

    static IntPtr Wait(Process app, string cls, bool open) {
        var timer = Stopwatch.StartNew();
        while (timer.ElapsedMilliseconds < 15000 && !app.HasExited) {
            IntPtr window = FindWindow(cls, null);
            uint pid;
            if (window != IntPtr.Zero && (GetWindowThreadProcessId(window, out pid) == 0 || pid != app.Id))
                throw new Exception("Another TapSnap desktop session is already open");
            if ((window != IntPtr.Zero) == open) return window;
            Thread.Sleep(50);
        }
        var info = new StringBuilder();
        EnumWindows((hwnd, unused) => {
            GetWindowThreadProcessId(hwnd, out uint pid);
            if (pid == app.Id) {
                var kind = new StringBuilder(100);
                var title = new StringBuilder(100);
                GetClassName(hwnd,kind,100);
                GetWindowText(hwnd,title,100);
                info.Append(" [" + kind + ": " + title + "]");
            }
            return true;
        }, IntPtr.Zero);
        throw new Exception("Window state timed out: " + cls + ", open=" + open + ", process=" +
            (app.HasExited ? app.ExitCode.ToString("X8") : "running") + ", owned windows=" + info);
    }
    static void Send(IntPtr hwnd, uint msg, uint w, int x, int y) {
        if (!PostMessage(hwnd, msg, new UIntPtr(w), new IntPtr((y << 16) | (x & 65535))))
            throw new Exception("Cannot deliver desktop message " + msg);
    }
    static void Drag(IntPtr hwnd, int x, int y, int endX, int endY) {
        Send(hwnd, 0x201, 1, x, y);
        Send(hwnd, 0x200, 1, endX, endY);
        Send(hwnd, 0x202, 0, endX, endY);
    }
    static void VerifyClipboard(IntPtr owner) {
        for (int i = 0; !OpenClipboard(owner); ++i) {
            if (i == 50) throw new Exception("Clipboard is busy");
            Thread.Sleep(20);
        }
        try {
            var data = GetClipboardData(8); // CF_DIB
            var bytes = GlobalLock(data);
            if (bytes == IntPtr.Zero) throw new Exception("TapSnap did not copy a DIB");
            try {
                int header = Marshal.ReadInt32(bytes), width = Marshal.ReadInt32(bytes, 4), height = Marshal.ReadInt32(bytes, 8);
                if (width != 120 || height != 80 || Marshal.ReadInt16(bytes, 14) != 32)
                    throw new Exception(String.Format("Expected 120x80 at 32 bpp, got {0}x{1} at {2} bpp", width, height, Marshal.ReadInt16(bytes, 14)));
                // DIB rows are bottom-up. An untouched corner is white and the arrow crosses the centre.
                int clear = header + ((79 - 4) * width + 4) * 4;
                if (Marshal.ReadByte(bytes, clear) < 240 || Marshal.ReadByte(bytes, clear + 1) < 240)
                    throw new Exception("The crop did not preserve the fixture's white pixels");
                bool marked = false;
                for (int y = 37; y <= 43; ++y)
                    for (int x = 56; x <= 64; ++x) {
                        int index = header + ((79 - y) * width + x) * 4;
                        if (Marshal.ReadByte(bytes, index + 2) > Marshal.ReadByte(bytes, index) + 60) marked = true;
                    }
                if (!marked) throw new Exception("Arrow annotation missing from clipboard export");
            } finally { GlobalUnlock(data); }
        } finally { CloseClipboard(); }
    }
    static void VerifyStoredImage(string folder) {
        var timer = Stopwatch.StartNew();
        while (timer.ElapsedMilliseconds < 15000) {
            if (File.Exists(Path.Combine(folder, "index.json"))) {
                var files = Directory.GetFiles(folder, "*.png");
                foreach (var file in files) {
                    var image = File.ReadAllBytes(file);
                    if (image.Length >= 24 && image[0] == 0x89 && image[1] == 0x50
                        && image[16] == 0 && image[17] == 0 && image[18] == 0 && image[19] == 120
                        && image[20] == 0 && image[21] == 0 && image[22] == 0 && image[23] == 80
                        && File.ReadAllText(Path.Combine(folder, "index.json")).Contains(Path.GetFileNameWithoutExtension(file)))
                        return;
                }
            }
            Thread.Sleep(50);
        }
        throw new Exception("Expected indexed 120x80 PNG was not saved in " + folder);
    }
    public static void Run(string executable) {
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        int x = 150, y = 130;
        var fixture = CreateWindowEx(8, "STATIC", "TapSnap desktop regression", 0x90000006, GetSystemMetrics(76) + x - 10, GetSystemMetrics(77) + y - 10, 190, 140, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
        if (fixture == IntPtr.Zero) throw new Exception("Cannot display synthetic desktop fixture");
        var profile = Directory.CreateTempSubdirectory("TapSnap-desktop-regression-");
        try {
            UpdateWindow(fixture);
            var start = new ProcessStartInfo(executable) { UseShellExecute = false };
            start.EnvironmentVariables["LOCALAPPDATA"] = profile.FullName;
            using (var app = Process.Start(start)) {
                try {
                    IntPtr tray = Wait(app, "TapSnap.Native.Tray", true);
                    Thread.Sleep(1500);
                    app.Refresh();
                    Console.WriteLine("Idle working set {0} bytes, private bytes {1}", app.WorkingSet64, app.PrivateMemorySize64);
                    Send(tray, 0x312, 1, 0, 0); // WM_HOTKEY capture, same path as Ctrl+1
                    IntPtr selection = Wait(app, "TapSnap.Native.Selection", true);
                    Drag(selection, x, y, x + 120, y + 80);
                    Send(selection, 0x100, 65, 0, 0); // A selects the arrow tool.
                    Drag(selection, x + 10, y + 10, x + 110, y + 70);
                    Send(selection, 0x100, 13, 0, 0);
                    Wait(app, "TapSnap.Native.Selection", false);
                    VerifyClipboard(fixture);
                    VerifyStoredImage(Path.Combine(profile.FullName, "TapSnap", "Clipboard"));
                    Send(tray, 0x312, 9, 0, 0); // Pin the clipboard image.
                    IntPtr pin = Wait(app, "TapSnap.Rust.Pin", true);
                    VerifyStoredImage(Path.Combine(profile.FullName, "TapSnap", "Pins"));
                    Send(pin, 0x100, 27, 0, 0); // Close and archive the pin.
                    Wait(app, "TapSnap.Rust.Pin", false);
                    Send(tray, 0x312, 19, 0, 0); // Restore the last closed pin.
                    Wait(app, "TapSnap.Rust.Pin", true);
                    Send(tray, 0x312, 1, 0, 0);
                    Send(Wait(app, "TapSnap.Native.Selection", true), 0x100, 27, 0, 0);
                    Wait(app, "TapSnap.Native.Selection", false);
                    Send(tray, 0x10, 0, 0, 0);
                    if (!app.WaitForExit(5000) || app.ExitCode != 0) throw new Exception("Desktop shutdown failed");
                } finally { if (!app.HasExited) app.Kill(); }
            }
            // Clear the input so restoration must use the saved pin session.
            if (!OpenClipboard(fixture)) throw new Exception("Cannot clear regression clipboard");
            try { if (!EmptyClipboard()) throw new Exception("Cannot empty regression clipboard"); }
            finally { CloseClipboard(); }
            using (var restored = Process.Start(start)) {
                try {
                    var tray = Wait(restored, "TapSnap.Native.Tray", true);
                    Wait(restored, "TapSnap.Rust.Pin", true);
                    Send(tray, 0x10, 0, 0, 0);
                    if (!restored.WaitForExit(5000) || restored.ExitCode != 0)
                        throw new Exception("Restored TapSnap session did not close");
                } finally { if (!restored.HasExited) restored.Kill(); }
            }
        } finally { DestroyWindow(fixture); profile.Delete(true); }
    }
}
'@
[DesktopProbe]::Run((Resolve-Path -LiteralPath $Executable).Path)
