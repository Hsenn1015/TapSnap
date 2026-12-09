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

    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll",EntryPoint="SendMessageW",CharSet=CharSet.Unicode)] static extern IntPtr SendTextMessage(IntPtr hwnd,uint msg,IntPtr size,StringBuilder text);
    [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr window, uint msg, IntPtr w, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] struct Rect {public int left,top,right,bottom;}
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd,IntPtr dc);
    [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc,int x,int y);

    static void Until(string name, Func<bool> ready) {
        var timer=Stopwatch.StartNew();
        while(timer.ElapsedMilliseconds<15000) { if(ready()) return; Thread.Sleep(50); }
        throw new Exception("Desktop regression timed out: "+name);
    }
    static bool GalleryHasArrow(IntPtr list) {
        if(list==IntPtr.Zero || !GetClientRect(list,out Rect r)) return false;
        var dc=GetDC(list);
        try {
            for(int y=35;y<55;y++)
                for(int x=r.right/2-10;x<=r.right/2+10;x++){
                    uint c=GetPixel(dc,x,y);
                    if(c!=0xffffffff && (int)(c&255) > (int)((c>>16)&255)+60) return true;
                }
            return false;
        } finally {ReleaseDC(list,dc);}
    }
    static void ExpectSize(IntPtr fixture,int width,int height) {
        Until("clipboard "+width+" × "+height,()=>{
            if(!OpenClipboard(fixture))return false;
            try {
                var h=GetClipboardData(8);if(h==IntPtr.Zero)return false;
                var data=GlobalLock(h);if(data==IntPtr.Zero)return false;
                try{return Marshal.ReadInt32(data,4)==width && Math.Abs(Marshal.ReadInt32(data,8))==height;}
                finally{GlobalUnlock(h);}
            } finally{CloseClipboard();}
        });
    }
    static string ReadEdit(IntPtr edit) {
        var s=new StringBuilder(256);
        SendTextMessage(edit,0x0d,new IntPtr(s.Capacity),s); // WM_GETTEXT marshals across processes.
        return s.ToString();
    }
    [DllImport("user32.dll",EntryPoint="SendMessageW")] static extern IntPtr SendWideMessage(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    static void TypeInto(IntPtr window,int id,string value) {
        var edit=GetDlgItem(window,id);
        if(edit==IntPtr.Zero) throw new Exception("Missing edit control "+id);
        SendWideMessage(edit,0x00b1,IntPtr.Zero,new IntPtr(-1)); // EM_SETSEL selects any old query.
        foreach(char c in value) SendWideMessage(edit,0x0102,new IntPtr(c),IntPtr.Zero); // WM_CHAR
        string actual=ReadEdit(edit);
        if(actual!=value) throw new Exception("Edit "+id+" should contain "+value+", got "+actual);
    }
    static void Search(IntPtr history,string query,int expected) {
        TypeInto(history,41,query);
        var list=GetDlgItem(history,43);
        var timer=Stopwatch.StartNew();
        long actual=-1;
        while(timer.ElapsedMilliseconds<15000) {
            actual=SendMessage(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt64();
            if(actual==expected) return;
            Thread.Sleep(50);
        }
        throw new Exception("History filter "+ReadEdit(GetDlgItem(history,41))+" expected "+expected+" rows, got "+actual);
    }
    static void CheckHistoryAndLongshot(Process app,IntPtr tray,IntPtr fixture,int x,int y) {
        Send(tray,0x312,6,0,0);
        var history=Wait(app,"TapSnap.Rust.History",true);
        Until("visible populated history",()=>IsWindowVisible(history) && GetDlgItem(history,43)!=IntPtr.Zero &&
            SendMessage(GetDlgItem(history,43),0x18b,IntPtr.Zero,IntPtr.Zero).ToInt64()>=1);
        Search(history,"does-not-exist-3892",0);
        Search(history,"120×80",1);
        Send(history,0x111,45,0,0);
        Wait(app,"TapSnap.Rust.History",false);
        VerifyClipboard(fixture);

        Send(tray,0x312,15,0,0);
        var gallery=Wait(app,"TapSnap.Rust.Gallery",true);
        Until("gallery thumbnail with source arrow",()=>GalleryHasArrow(GetDlgItem(gallery,43)));
        Send(gallery,0x10,0,0,0);
        Wait(app,"TapSnap.Rust.Gallery",false);

        Send(tray,0x312,3,0,0);
        var selection=Wait(app,"TapSnap.Native.Selection",true);
        Drag(selection,x,y,x+120,y+80);
        Send(selection,0x100,13,0,0);
        var scroll=Wait(app,"TapSnap.Rust.LongShot",true);
        Send(scroll,0x111,1,0,0);
        Until("longshot crop controls",()=>GetDlgItem(scroll,31)!=IntPtr.Zero && GetDlgItem(scroll,32)!=IntPtr.Zero);
        TypeInto(scroll,31,"7");
        TypeInto(scroll,32,"11");
        Until("longshot preview dimensions",()=>{
            var title=new StringBuilder(120);GetWindowText(scroll,title,title.Capacity);return title.ToString().Contains("120 × 62");
        });
        Send(scroll,0x111,3,0,0);
        Wait(app,"TapSnap.Rust.LongShot",false);
        ExpectSize(fixture,120,62);
    }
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
    static uint corner, centre;
    static void SampleDesktop(int x,int y) {
        var dc=GetDC(IntPtr.Zero);
        try {
            corner=GetPixel(dc,x+4,y+4);
            centre=GetPixel(dc,x+60,y+40);
        } finally {ReleaseDC(IntPtr.Zero,dc);}
        if(corner==0xffffffff || centre==0xffffffff) throw new Exception("Cannot read source desktop pixels");
        Console.WriteLine("Source desktop COLORREF corner={0:X6}, centre={1:X6}",corner,centre);
    }
    static void ExpectPixel(IntPtr bytes,int offset,uint expected,string label) {
        int r=Marshal.ReadByte(bytes,offset+2), g=Marshal.ReadByte(bytes,offset+1), b=Marshal.ReadByte(bytes,offset);
        int er=(int)(expected&255), eg=(int)((expected>>8)&255), eb=(int)((expected>>16)&255);
        if(Math.Abs(r-er)>3 || Math.Abs(g-eg)>3 || Math.Abs(b-eb)>3)
            throw new Exception(String.Format("{0}: expected source RGB({1},{2},{3}), got ({4},{5},{6})",label,er,eg,eb,r,g,b));
    }
    static void VerifyClipboard(IntPtr owner, bool expectArrow=true) {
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
                // DIB rows are bottom-up. Compare to the desktop actually presented by Windows.
                int clear = header + ((79 - 4) * width + 4) * 4;
                ExpectPixel(bytes,clear,corner,"Untouched crop corner");
                bool marked = false;
                for (int y = 37; y <= 43; ++y)
                    for (int x = 56; x <= 64; ++x) {
                        int index = header + ((79 - y) * width + x) * 4;
                        if (Marshal.ReadByte(bytes, index + 2) > Marshal.ReadByte(bytes, index) + 60) marked = true;
                    }
                if (marked!=expectArrow) throw new Exception(expectArrow ? "Arrow annotation missing from clipboard export" : "Reopened screenshot still contains its erased arrow");
                if (!expectArrow) {
                    int offset = header + ((79 - 40) * width + 60) * 4;
                    ExpectPixel(bytes,offset,centre,"Original desktop after erasing the restored arrow");
                }
            } finally { GlobalUnlock(data); }
        } finally { CloseClipboard(); }
    }
    static void CheckRecentDraft(Process app,IntPtr tray,IntPtr fixture) {
        Send(tray,0x312,29,0,0); // The tray's Edit recent screenshot command.
        var editor=Wait(app,"TapSnap.Native.Selection",true);
        Rect r=new Rect();
        Until("visible sized editor",()=>IsWindowVisible(editor) && GetClientRect(editor,out r) && r.right>=200 && r.bottom>=200);
        // A small source is shown 1:1 in the centre of the editor's image area.
        int x=r.right/2, y=r.bottom/2+18;
        Send(editor,0x100,0x45,0,0); // E selects the object eraser.
        Drag(editor,x,y,x,y);
        Send(editor,0x100,13,0,0);
        Wait(app,"TapSnap.Native.Selection",false);
        VerifyClipboard(fixture,false);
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
            var config = Directory.CreateDirectory(Path.Combine(profile.FullName, "TapSnap"));
            File.WriteAllText(Path.Combine(config.FullName, "settings.json"),
                @"{""SelectionToolbarActions"":[""tool:Arrow"",""action:Save""],""OperationHotkeys"":{""copy"":{""Modifiers"":0,""KeyCode"":86},""Eraser"":{""Modifiers"":0,""KeyCode"":69}}}");
            UpdateWindow(fixture);
            var start = new ProcessStartInfo(executable) { UseShellExecute = false };
            start.EnvironmentVariables["LOCALAPPDATA"] = profile.FullName;
            using (var app = Process.Start(start)) {
                try {
                    IntPtr tray = Wait(app, "TapSnap.Native.Tray", true);
                    Thread.Sleep(1500);
                    app.Refresh();
                    Console.WriteLine("Idle working set {0} bytes, private bytes {1}", app.WorkingSet64, app.PrivateMemorySize64);
                    Send(tray,0x312,7,0,0); // Quick capture chooses the window on a click.
                    IntPtr hover=Wait(app,"TapSnap.Native.Selection",true);
                    Drag(hover,x+5,y+5,x+5,y+5);
                    Wait(app,"TapSnap.Native.Selection",false);
                    ExpectSize(fixture,190,140);
                    SampleDesktop(GetSystemMetrics(76)+x,GetSystemMetrics(77)+y);
                    Send(tray, 0x312, 1, 0, 0); // WM_HOTKEY capture, same path as Ctrl+1
                    IntPtr selection = Wait(app, "TapSnap.Native.Selection", true);
                    Drag(selection, x, y, x + 120, y + 80);
                    Drag(selection, x + 12, y + 100, x + 12, y + 100); // First pinned toolbar button selects Arrow.
                    Drag(selection, x + 10, y + 10, x + 110, y + 70);
                    Send(selection, 0x100, 86, 0, 0); // The legacy profile binds Copy to V.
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
                    CheckHistoryAndLongshot(app,tray,fixture,x,y);
                    CheckRecentDraft(app,tray,fixture);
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
                    long first = 0;
                    for (int i=0; i<12; i++) {
                        Send(tray, 0x312, 1, 0, 0);
                        var selection = Wait(restored, "TapSnap.Native.Selection", true);
                        Send(selection, 0x100, 27, 0, 0);
                        Wait(restored, "TapSnap.Native.Selection", false);
                        restored.Refresh();
                        if(i==2) first = restored.PrivateMemorySize64;
                    }
                    long growth = restored.PrivateMemorySize64 - first;
                    Console.WriteLine("Private bytes after 12 capture/cancel cycles: {0}, growth after warm-up: {1}", restored.PrivateMemorySize64, growth);
                    if (growth > 32L*1024*1024) throw new Exception("Repeated capture retained more than 32 MiB above the warmed-up process");
                    Send(tray, 0x10, 0, 0, 0);
                    if (!restored.WaitForExit(5000) || restored.ExitCode != 0)
                        throw new Exception("Restored TapSnap session did not close");
                } finally { if (!restored.HasExited) restored.Kill(); }
            }
        } finally {
            DestroyWindow(fixture);
            for (int i = 0; i < 15; i++) {
                try { if (profile.Exists) profile.Delete(true); break; }
                catch { Thread.Sleep(300); }
            }
        }
    }
}
'@
[DesktopProbe]::Run((Resolve-Path -LiteralPath $Executable).Path)
