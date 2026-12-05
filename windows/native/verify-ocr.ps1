param([Parameter(Mandatory)][string]$Executable)
$ErrorActionPreference = 'Stop'
# The caller extracts the portable app and the optional component into the same directory.
Add-Type -AssemblyName System.Drawing
$dir = [IO.Directory]::CreateTempSubdirectory('tapsnap-ocr-desktop-')
try {
    $image = [Drawing.Image]::FromFile((Resolve-Path "$PSScriptRoot/rapid-ocr/tests/chinese-english.png"))
    $bitmap = Join-Path $dir.FullName 'fixture.bmp'
    try { $image.Save($bitmap, [Drawing.Imaging.ImageFormat]::Bmp) } finally { $image.Dispose() }
    $settings = [IO.Directory]::CreateDirectory((Join-Path $dir.FullName 'TapSnap'))
    '{"OcrEngine":1,"OcrAutoCopy":true}' | Set-Content -Encoding utf8 (Join-Path $settings.FullName 'recognition.json')

    Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class OcrProbe {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowEx(int ex,string cls,string title,uint style,int x,int y,int w,int h,IntPtr owner,IntPtr menu,IntPtr module,IntPtr param);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls,string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr LoadImage(IntPtr module,string name,uint type,int w,int h,uint flags);
    [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr window,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr window,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr window);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr obj);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window,out uint process);
    [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll")] static extern bool CloseClipboard();
    [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool PostThreadMessage(uint thread,uint message,IntPtr w,IntPtr l);
    [StructLayout(LayoutKind.Sequential)] struct Msg { public IntPtr hwnd; public uint message; public UIntPtr w; public IntPtr l; public uint time; public int x,y; public uint privateData; }
    [DllImport("user32.dll")] static extern int GetMessage(out Msg message,IntPtr hwnd,uint min,uint max);
    [DllImport("user32.dll")] static extern bool TranslateMessage(ref Msg message);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessage(ref Msg message);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr window);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr window,IntPtr dc);
    [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc,int x,int y);
    [DllImport("dwmapi.dll")] static extern int DwmFlush();
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr parent,int id);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint msg,IntPtr size,StringBuilder text,uint flags,uint timeout,out IntPtr received);
    static string Result(IntPtr reader){
        var txt=new StringBuilder(2048);
        SendMessageTimeout(GetDlgItem(reader,1),13,new IntPtr(txt.Capacity),txt,2,250,out var ignored);
        return txt.ToString();
    }
    static bool Recognized(string text){
        var value=text.Replace(" ","").Replace("\r","").Replace("\n","");
        return value.Contains("截图工具") && value.Contains("TapSnap2026");
    }
    static IntPtr Wait(Process p,string name) {
        var t=Stopwatch.StartNew();
        while(t.ElapsedMilliseconds<20000 && !p.HasExited){
            var h=FindWindow(name,null);
            uint pid;
            if(h!=IntPtr.Zero && GetWindowThreadProcessId(h,out pid)!=0 && pid==p.Id) return h;
            Thread.Sleep(50);
        }
        throw new Exception("Missing window "+name);
    }
    static string Text(IntPtr window){
        if(!OpenClipboard(window))return "";
        try{
            var h=GetClipboardData(13); if(h==IntPtr.Zero)return "";
            var s=GlobalLock(h); if(s==IntPtr.Zero)return "";
            try{return Marshal.PtrToStringUni(s)??"";}finally{GlobalUnlock(h);}
        }finally{CloseClipboard();}
    }
    static void Drag(IntPtr selection,uint msg,int key,int x,int y){
        if(!PostMessage(selection,msg,new IntPtr(key),new IntPtr((y<<16)|(x&65535)))) throw new Exception("Selection input failed.");
    }
    public static void Run(string exe,string profile,string bmp){
        SetThreadDpiAwarenessContext(new IntPtr(-4));
        var data=LoadImage(IntPtr.Zero,bmp,0,0,0,0x2010);
        if(data==IntPtr.Zero)throw new Exception("Cannot load test bitmap.");
        int x=42,y=58;
        int sx=GetSystemMetrics(76)+x,sy=GetSystemMetrics(77)+y;
        IntPtr fixture=IntPtr.Zero; uint fixtureThread=0;
        using var ready=new ManualResetEventSlim(false);
        var ui=new Thread(()=>{
            SetThreadDpiAwarenessContext(new IntPtr(-4));
            fixtureThread=GetCurrentThreadId();
            fixture=CreateWindowEx(8,"STATIC","",0x9000000e,sx,sy,560,150,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
            if(fixture!=IntPtr.Zero){SendMessage(fixture,0x172,IntPtr.Zero,data); UpdateWindow(fixture);}
            ready.Set();
            if(fixture==IntPtr.Zero)return;
            while(GetMessage(out var m,IntPtr.Zero,0,0)>0){TranslateMessage(ref m);DispatchMessage(ref m);}
            DestroyWindow(fixture);
        }){IsBackground=true};
        ui.Start();
        try{
            if(!ready.Wait(10000)||fixture==IntPtr.Zero)throw new Exception("Cannot display OCR fixture.");
            DwmFlush();
            var dc=GetDC(IntPtr.Zero);
            int dark=0;
            try {for(int yy=23;yy<135;yy+=4)for(int xx=20;xx<255;xx+=4){
                uint pixel=GetPixel(dc,sx+xx,sy+yy);
                if((pixel&255)<100 && ((pixel>>8)&255)<100 && ((pixel>>16)&255)<100)dark++;
            }}finally{ReleaseDC(IntPtr.Zero,dc);}
            Console.WriteLine("Visible dark pixel samples in fixture: "+dark);
            if(dark<15)throw new Exception("The desktop compositor has not displayed the synthetic OCR bitmap.");
            var start=new ProcessStartInfo(exe){UseShellExecute=false};
            start.EnvironmentVariables["LOCALAPPDATA"]=profile;
            using(var app=Process.Start(start)){
                try{
                    var tray=Wait(app,"TapSnap.Native.Tray");
                    PostMessage(tray,0x312,new IntPtr(5),IntPtr.Zero);
                    var selection=Wait(app,"TapSnap.Native.Selection");
                    Drag(selection,0x201,1,x,y);Drag(selection,0x200,1,x+560,y+150);Drag(selection,0x202,0,x+560,y+150);
                    PostMessage(selection,0x100,new IntPtr(13),IntPtr.Zero);
                    var reader=Wait(app,"TapSnap.Native.OcrReader");
                    var t=Stopwatch.StartNew();
                    while(t.ElapsedMilliseconds<120000 && !app.HasExited){
                        string text=Text(fixture);
                        if(Recognized(text)){
                            Console.WriteLine("Packaged app recognized the bilingual desktop screenshot using its installed component.");
                            return;
                        }
                        // The application intentionally avoids replacing a clipboard changed by another process during OCR.
                        if(Recognized(Result(reader))) PostMessage(reader,0x111,new IntPtr(2),IntPtr.Zero);
                        Thread.Sleep(150);
                    }
                    string state=Result(reader);
                    string status=state.Contains("OCR") || state.Contains("组件") || state.Contains("选区") ? state.Substring(0,Math.Min(180,state.Length)) : "result length "+state.Length;
                    throw new Exception("Packaged app did not return expected Chinese and English OCR text ("+status+").");
                }finally{if(!app.HasExited){app.Kill(true);app.WaitForExit(5000);}}
            }
        }finally{if(fixtureThread!=0)PostThreadMessage(fixtureThread,0x12,IntPtr.Zero,IntPtr.Zero);ui.Join(3000);DeleteObject(data);}
    }
}
'@
    [OcrProbe]::Run((Resolve-Path -LiteralPath $Executable).Path, $dir.FullName, $bitmap)
} finally { $dir.Delete($true) }
