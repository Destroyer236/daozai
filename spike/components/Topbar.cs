// 仅通过父进程的匿名管道接收固定格式的显示参数。窗口、菜单和 AppBar 沿用作者实现。
using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Web.Script.Serialization;
using System.Threading;

internal static class DaozaiBarHost {
    private static readonly JavaScriptSerializer Json = new JavaScriptSerializer { MaxJsonLength = 4096, RecursionLimit = 4 };
    private static readonly List<string> Folders = new List<string>();
    private static string avatar = "", wallpaper = "", localStyle = "", localShape = "", lastKey = "";
    private static int lastInput;
    private static uint ownerPid;
    private static bool drawing;

    private static bool Flag(Dictionary<string,object> args, string key) {
        object value;
        return args.TryGetValue(key,out value) && value is bool && (bool)value;
    }

    private static int Number(Dictionary<string,object> args,string key,int min,int max) {
        object value;
        return args.TryGetValue(key,out value) && value is int ? Math.Max(min,Math.Min(max,(int)value)) : min;
    }

    private static string Choice(Dictionary<string,object> args,string key,params string[] allowed) {
        object value;
        return args.TryGetValue(key,out value) && value is string && Array.IndexOf(allowed,value)>=0 ? (string)value : allowed[0];
    }

    private static void StopDrawing() {
        if (drawing) TopBarWindow.Hide();
        drawing = false;
        lastKey = "";
    }

    private static object Update(Dictionary<string,object> config) {
        bool hide = TopBarWindow.ConsumeHideRequest();
        if (hide || !Flag(config,"visible")) {
            StopDrawing();
            return new { visible=false, height=0, hide=hide, error="" };
        }
        IntPtr island = TopBarWindow.FindIsland(ownerPid);
        if (island == IntPtr.Zero) {
            StopDrawing();
            return new { visible=false, height=0, hide=false, error="island_not_found" };
        }
        var monitor = TopBarWindow.MonitorRectOf(island);
        if (monitor.Right <= monitor.Left || monitor.Bottom <= monitor.Top) {
            StopDrawing();
            return new { visible=false, height=0, hide=false, error="monitor_not_found" };
        }
        int height = (int)Math.Ceiling((Flag(config,"minimal") ? 4.5 : 30.0)
            * (TopBarWindow.DpiOf(island) / 96.0) * Number(config,"size",50,250) / 100.0);
        height = Math.Min(Math.Max(height,1), (monitor.Bottom - monitor.Top)/2);
        var picked = TopBarWindow.ConsumePickedAvatar();
        if (!String.IsNullOrEmpty(picked)) avatar = File.Exists(picked) ? picked : "";
        var folder = TopBarWindow.ConsumeWallpaperFolderSelection();
        if (!String.IsNullOrEmpty(folder)) wallpaper = folder;
        var quick = TopBarWindow.ConsumeQuickFolderSelection();
        if (TopBarWindow.ConsumeQuickFoldersClear()) Folders.Clear();
        if (!String.IsNullOrEmpty(quick) && Directory.Exists(quick) && Folders.Count<5 && !Folders.Contains(quick)) Folders.Add(quick);
        var style = TopBarWindow.ConsumeBarStyleSelection();
        var shape = TopBarWindow.ConsumeAvatarShapeSelection();
        if (!String.IsNullOrEmpty(style)) localStyle = style;
        if (!String.IsNullOrEmpty(shape)) localShape = shape;
        if (Flag(config,"apply")) { localStyle=""; localShape=""; }
        style = localStyle.Length>0 ? localStyle : Choice(config,"bar_style","default","translucent","glass_dark","glass_light");
        shape = localShape.Length>0 ? localShape : Choice(config,"avatar_shape","circle","rounded");
        config.Remove("apply");
        string key = Json.Serialize(config)+island.ToInt64()+Json.Serialize(monitor)+height+style+shape+avatar+wallpaper+Json.Serialize(Folders);
        if (!drawing || lastKey != key) {
            var names = Folders.ConvertAll(delegate(string f) { return new DirectoryInfo(f).Name; });
            TopBarWindow.Apply(island,monitor.Left,monitor.Top,monitor.Right,monitor.Bottom,height,style,
                Flag(config,"show_menus"),Flag(config,"show_clock"),Flag(config,"show_date"),Flag(config,"show_battery"),
                Flag(config,"show_radio_status"),Flag(config,"show_control_center"),avatar,shape,names.ToArray(),
                Folders.ToArray(),wallpaper,Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"Help.txt"),
                Number(config,"bar_transparency",0,100),Number(config,"bar_frost",0,100));
            drawing=true;
            lastKey=key;
        }
        if (!String.IsNullOrEmpty(TopBarWindow.LastErrorText())) throw new InvalidOperationException();
        return new {visible=true,height=height,hide=false,error=""};
    }

    static int Main(string[] args) {
        Console.InputEncoding = new UTF8Encoding(false);
        Console.OutputEncoding = new UTF8Encoding(false);
        if (args.Length!=2 || args[0]!="--island" || !uint.TryParse(args[1],out ownerPid) || ownerPid==0) return 2;
        Console.WriteLine("daozai-topbar/1");
        lastInput=Environment.TickCount;
        // 父进程异常退出、无响应或管道断开时释放桌面预留位置。
        using (var watchdog=new Timer(delegate {
            if (unchecked(Environment.TickCount - Volatile.Read(ref lastInput))>16000) {
                try { TopBarWindow.Stop(); } finally { Environment.Exit(1); }
            }
        },null,4000,4000)) {
            try {
                string line;
                while ((line=Console.ReadLine())!=null) {
                    Volatile.Write(ref lastInput,Environment.TickCount);
                    if (line=="quit") break;
                    if (line=="probe") { Console.WriteLine("ok"); continue; }
                    if (line.Length>4096) break;
                    if (!drawing) TopBarWindow.InitDpi();
                    var input=Json.Deserialize<Dictionary<string,object>>(line);
                    Console.WriteLine(Json.Serialize(Update(input)));
                }
                return 0;
            } catch {
                Console.WriteLine("{\"visible\":false,\"error\":\"bar_failed\"}");
                return 1;
            } finally { TopBarWindow.Stop(); }
        }
    }
}
