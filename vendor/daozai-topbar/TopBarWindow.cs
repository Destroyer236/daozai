using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

public static class TopBarWindow
{
    private static Thread _uiThread;
    private static readonly ManualResetEvent _ready = new ManualResetEvent(false);
    private static BarForm _form;
    private static Exception _startError;
    private static readonly object _gate = new object();
    private static readonly object _pendingGate = new object();
    private static string _lastError = "";
    private static string _pendingBarStyle;
    private static string _pendingAvatarShape;
    private static string _pendingAvatarPath;
    private static bool _pendingWallpaperNext;
    private static string _pendingWallpaperFolder;
    private static string _pendingQuickFolder;
    private static bool _pendingQuickFoldersClear;
    private static string _pendingRadioToggle;
    private static bool _wifiAvailable;
    private static bool _wifiOn;
    private static bool _bluetoothAvailable;
    private static bool _bluetoothOn;
    private static volatile bool _hideRequested;

    private const uint SWP_NOACTIVATE = 0x0010;
    private const uint SWP_SHOWWINDOW = 0x0040;
    private const uint ABM_NEW = 0;
    private const uint ABM_REMOVE = 1;
    private const uint ABM_QUERYPOS = 2;
    private const uint ABM_SETPOS = 3;
    private const uint ABE_TOP = 1;
    private const uint APPBAR_CALLBACK = 0x8000 + 0x53;
    private const int WCA_ACCENT_POLICY = 19;

    private delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    [StructLayout(LayoutKind.Sequential)]
    private struct POINT { public int X; public int Y; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct MONITORINFOEX
    {
        public int cbSize;
        public RECT rcMonitor;
        public RECT rcWork;
        public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string szDevice;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct APPBARDATA
    {
        public uint cbSize;
        public IntPtr hWnd;
        public uint uCallbackMessage;
        public uint uEdge;
        public RECT rc;
        public IntPtr lParam;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ACCENT_POLICY
    {
        public int AccentState;
        public int AccentFlags;
        public int GradientColor;
        public int AnimationId;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WINDOWCOMPOSITIONATTRIBUTEDATA
    {
        public int Attribute;
        public IntPtr Data;
        public int SizeOfData;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct SYSTEM_POWER_STATUS
    {
        public byte ACLineStatus;
        public byte BatteryFlag;
        public byte BatteryLifePercent;
        public byte SystemStatusFlag;
        public int BatteryLifeTime;
        public int BatteryFullLifeTime;
    }

    [DllImport("user32.dll")] private static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] private static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr hwnd, StringBuilder buffer, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassNameW(IntPtr hwnd, StringBuilder buffer, int size);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern IntPtr GetWindowLongPtrW(IntPtr hwnd, int index);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool GetMonitorInfoW(IntPtr monitor, ref MONITORINFOEX info);
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr hwnd, int command);
    [DllImport("user32.dll")] private static extern bool IsZoomed(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentProcessId();
    [DllImport("kernel32.dll")] private static extern bool GetSystemPowerStatus(out SYSTEM_POWER_STATUS status);
    [DllImport("user32.dll")] private static extern int SetWindowCompositionAttribute(IntPtr hwnd, ref WINDOWCOMPOSITIONATTRIBUTEDATA data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool SystemParametersInfoW(uint action, uint param, string data, uint init);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern UIntPtr SHAppBarMessage(uint message, ref APPBARDATA data);

    public static void InitDpi()
    {
        try
        {
            if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) { SetProcessDPIAware(); }
        }
        catch
        {
            try { SetProcessDPIAware(); } catch { }
        }
    }

    public static string LastErrorText() { return _lastError; }

    public static bool ConsumeHideRequest()
    {
        bool value = _hideRequested;
        _hideRequested = false;
        return value;
    }

    private static void RequestHide() { _hideRequested = true; }

    public static string ConsumeBarStyleSelection()
    {
        lock (_pendingGate)
        {
            string value = _pendingBarStyle;
            _pendingBarStyle = null;
            return value;
        }
    }

    public static string ConsumeAvatarShapeSelection()
    {
        lock (_pendingGate)
        {
            string value = _pendingAvatarShape;
            _pendingAvatarShape = null;
            return value;
        }
    }

    public static string ConsumePickedAvatar()
    {
        lock (_pendingGate)
        {
            string value = _pendingAvatarPath;
            _pendingAvatarPath = null;
            return value;
        }
    }

    public static bool ConsumeWallpaperNextRequest()
    {
        lock (_pendingGate)
        {
            bool value = _pendingWallpaperNext;
            _pendingWallpaperNext = false;
            return value;
        }
    }

    public static string ConsumeWallpaperFolderSelection()
    {
        lock (_pendingGate)
        {
            string value = _pendingWallpaperFolder;
            _pendingWallpaperFolder = null;
            return value;
        }
    }

    public static string ConsumeQuickFolderSelection()
    {
        lock (_pendingGate)
        {
            string value = _pendingQuickFolder;
            _pendingQuickFolder = null;
            return value;
        }
    }

    public static bool ConsumeQuickFoldersClear()
    {
        lock (_pendingGate)
        {
            bool value = _pendingQuickFoldersClear;
            _pendingQuickFoldersClear = false;
            return value;
        }
    }

    private static void RequestBarStyle(string style)
    {
        lock (_pendingGate) { _pendingBarStyle = style; }
    }

    private static void RequestAvatarShape(string shape)
    {
        lock (_pendingGate) { _pendingAvatarShape = shape; }
    }

    private static void RequestAvatarPath(string path)
    {
        lock (_pendingGate) { _pendingAvatarPath = path; }
    }

    private static void RequestWallpaperNext()
    {
        lock (_pendingGate) { _pendingWallpaperNext = true; }
    }

    private static void RequestWallpaperFolder(string path)
    {
        lock (_pendingGate) { _pendingWallpaperFolder = path; }
    }

    private static void RequestQuickFolder(string path)
    {
        lock (_pendingGate) { _pendingQuickFolder = path; }
    }

    private static void RequestQuickFoldersClear()
    {
        lock (_pendingGate) { _pendingQuickFoldersClear = true; }
    }

    public static void RequestRadioToggle(string kind)
    {
        lock (_pendingGate) { _pendingRadioToggle = kind; }
    }

    public static string ConsumeRadioToggle()
    {
        lock (_pendingGate)
        {
            string value = _pendingRadioToggle;
            _pendingRadioToggle = null;
            return value;
        }
    }

    public static void SetRadioStates(bool wifiAvailable, bool wifiOn, bool bluetoothAvailable, bool bluetoothOn)
    {
        lock (_pendingGate)
        {
            _wifiAvailable = wifiAvailable;
            _wifiOn = wifiOn;
            _bluetoothAvailable = bluetoothAvailable;
            _bluetoothOn = bluetoothOn;
        }
    }

    public static bool GetWifiAvailable() { lock (_pendingGate) { return _wifiAvailable; } }
    public static bool GetWifiOn() { lock (_pendingGate) { return _wifiOn; } }
    public static bool GetBluetoothAvailable() { lock (_pendingGate) { return _bluetoothAvailable; } }
    public static bool GetBluetoothOn() { lock (_pendingGate) { return _bluetoothOn; } }

    public static bool SetWallpaper(string path)
    {
        if (string.IsNullOrEmpty(path)) { return false; }
        try { return SystemParametersInfoW(0x0014, 0, path, 0x0001 | 0x0002); }
        catch { return false; }
    }

    public static void Start()
    {
        lock (_gate)
        {
            if (_uiThread != null && _uiThread.IsAlive) { return; }
            _ready.Reset();
            _startError = null;
            _uiThread = new Thread(new ThreadStart(ThreadMain));
            _uiThread.IsBackground = true;
            _uiThread.SetApartmentState(ApartmentState.STA);
            _uiThread.Start();
            if (!_ready.WaitOne(5000))
            {
                _uiThread = null;
                throw new Exception("top bar UI start timed out");
            }
            if (_startError != null)
            {
                Exception error = _startError;
                _uiThread = null;
                throw new Exception("top bar UI failed: " + error.Message);
            }
        }
    }

    private static void ThreadMain()
    {
        try
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            _form = new BarForm();
            IntPtr handle = _form.Handle;
            _ready.Set();
            Application.Run(new ApplicationContext());
        }
        catch (Exception error)
        {
            _startError = error;
            _lastError = error.ToString();
            try { _ready.Set(); } catch { }
        }
    }

    public static void Apply(IntPtr island, int monitorLeft, int monitorTop, int monitorRight, int monitorBottom,
        int height, string barStyle, bool showMenus, bool showClock, bool showDate, bool showBattery, bool showRadioStatus,
        bool showControlCenter, string avatarPath, string avatarShape, string[] quickNames, string[] quickPaths,
        string wallpaperFolder, string helpPath, int barTransparency, int barFrost)
    {
        try
        {
            Start();
            BarForm form = _form;
            if (form == null) { throw new Exception("top bar form unavailable"); }
            if (form.InvokeRequired)
            {
                form.Invoke(new Action(delegate
                {
                    form.Apply(island, monitorLeft, monitorTop, monitorRight, monitorBottom, height, barStyle,
                        showMenus, showClock, showDate, showBattery, showRadioStatus, showControlCenter,
                        avatarPath, avatarShape, quickNames, quickPaths, wallpaperFolder, helpPath, barTransparency, barFrost);
                }));
            }
            else
            {
                form.Apply(island, monitorLeft, monitorTop, monitorRight, monitorBottom, height, barStyle,
                    showMenus, showClock, showDate, showBattery, showRadioStatus, showControlCenter,
                    avatarPath, avatarShape, quickNames, quickPaths, wallpaperFolder, helpPath, barTransparency, barFrost);
            }
            _lastError = "";
        }
        catch (Exception error)
        {
            _lastError = error.ToString();
        }
    }

    public static void Hide()
    {
        try
        {
            BarForm form = _form;
            if (form == null) { return; }
            if (form.InvokeRequired) { form.Invoke(new Action(delegate { form.HideBar(); })); }
            else { form.HideBar(); }
            _lastError = "";
        }
        catch (Exception error)
        {
            _lastError = error.ToString();
        }
    }

    public static void Stop()
    {
        lock (_gate)
        {
            Thread thread = _uiThread;
            BarForm form = _form;
            _uiThread = null;
            _form = null;
            if (form != null)
            {
                try
                {
                    form.Invoke(new Action(delegate
                    {
                        try { form.HideBar(); } catch { }
                        try { form.Close(); } catch { }
                        try { Application.ExitThread(); } catch { }
                    }));
                }
                catch { }
            }
            if (thread != null)
            {
                try { thread.Join(3000); } catch { }
            }
            if (form != null)
            {
                try { form.Dispose(); } catch { }
            }
        }
    }

    public static IntPtr FindIsland(uint ownerPid)
    {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hwnd, IntPtr lParam)
        {
            if (!IsWindowVisible(hwnd)) { return true; }
            string title = TitleOf(hwnd);
            if (title != "\u5c9b\u4ed4" && !string.Equals(title, "Daozai", StringComparison.OrdinalIgnoreCase)) { return true; }
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid != ownerPid || ProcessNameOf(pid) != "daozai") { return true; }
            long exStyle = GetWindowLongPtrW(hwnd, -20).ToInt64();
            if ((exStyle & 0x00000080L) == 0) { return true; }
            RECT rect;
            if (!GetWindowRect(hwnd, out rect)) { return true; }
            int width = rect.Right - rect.Left;
            int height = rect.Bottom - rect.Top;
            if (width < 80 || height < 20) { return true; }
            found = hwnd;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    public static RECT MonitorRectOf(IntPtr hwnd)
    {
        IntPtr monitor = MonitorFromWindow(hwnd, 2);
        MONITORINFOEX info = new MONITORINFOEX();
        info.cbSize = Marshal.SizeOf(typeof(MONITORINFOEX));
        if (!GetMonitorInfoW(monitor, ref info)) { return new RECT(); }
        return info.rcMonitor;
    }

    public static uint DpiOf(IntPtr hwnd)
    {
        uint dpi = 0;
        try { dpi = GetDpiForWindow(hwnd); } catch { dpi = 0; }
        return dpi == 0 ? 96u : dpi;
    }

    private static string ProcessNameOf(uint pid)
    {
        try { return Process.GetProcessById((int)pid).ProcessName.ToLowerInvariant(); }
        catch { return ""; }
    }

    private static string TitleOf(IntPtr hwnd)
    {
        StringBuilder buffer = new StringBuilder(256);
        GetWindowTextW(hwnd, buffer, buffer.Capacity);
        return buffer.ToString();
    }

    private static string ClassOf(IntPtr hwnd)
    {
        StringBuilder buffer = new StringBuilder(256);
        GetClassNameW(hwnd, buffer, buffer.Capacity);
        return buffer.ToString();
    }

    private static void EnableAccent(IntPtr hwnd, int state, Color tint)
    {
        try
        {
            ACCENT_POLICY policy = new ACCENT_POLICY();
            policy.AccentState = state;
            policy.AccentFlags = 0;
            policy.GradientColor = unchecked((int)(((uint)tint.A << 24) | ((uint)tint.B << 16) | ((uint)tint.G << 8) | (uint)tint.R));
            policy.AnimationId = 0;
            int size = Marshal.SizeOf(typeof(ACCENT_POLICY));
            IntPtr pointer = Marshal.AllocHGlobal(size);
            Marshal.StructureToPtr(policy, pointer, false);
            WINDOWCOMPOSITIONATTRIBUTEDATA data = new WINDOWCOMPOSITIONATTRIBUTEDATA();
            data.Attribute = WCA_ACCENT_POLICY;
            data.Data = pointer;
            data.SizeOfData = size;
            SetWindowCompositionAttribute(hwnd, ref data);
            Marshal.FreeHGlobal(pointer);
        }
        catch { }
    }

    public static void DrawWifiIcon(Graphics graphics, float centerX, float centerY, float size, Color color, float thickness)
    {
        float s = Math.Max(12f, size);
        GraphicsState state = graphics.Save();
        try
        {
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            graphics.TranslateTransform(centerX, centerY);
            float dotY = 0.14f * s;
            float dotRadius = 0.06f * s;
            using (SolidBrush dot = new SolidBrush(color))
            {
                graphics.FillEllipse(dot, -dotRadius, dotY - dotRadius, dotRadius * 2f, dotRadius * 2f);
            }
            using (Pen pen = new Pen(color, Math.Max(1.2f, thickness)))
            {
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                float[] radii = { 0.16f * s, 0.27f * s, 0.38f * s };
                for (int i = 0; i < radii.Length; i++)
                {
                    float radius = radii[i];
                    graphics.DrawArc(pen, -radius, dotY - radius, radius * 2f, radius * 2f, 225f, 90f);
                }
            }
        }
        finally
        {
            graphics.Restore(state);
        }
    }

    private class BarForm : Form
    {
        private const int RK_TIME = 1;
        private const int RK_DATE = 2;
        private const int RK_BATTERY = 3;
        private const int RK_CONTROL = 5;
        private const int RK_WIFI = 6;
        private const int RK_BLUETOOTH = 7;
        private const uint WM_CLOSE = 0x0010;
        private const int SW_RESTORE = 9;
        private const int SW_MAXIMIZE = 3;
        private const int SW_MINIMIZE = 6;

        private readonly System.Windows.Forms.Timer _timer;
        private readonly List<MenuHit> _menuHits = new List<MenuHit>();
        private readonly List<RightItem> _rightHits = new List<RightItem>();
        private IntPtr _island = IntPtr.Zero;
        private Rectangle _monitor;
        private Rectangle _barRect;
        private int _height;
        private bool _registered;
        private string _helpPath = "";
        private bool _showMenus = true;
        private bool _showClock = true;
        private bool _showDate = true;
        private bool _showBattery = true;
        private bool _showRadioStatus = true;
        private bool _showControlCenter = true;
        private string _barStyle = "default";
        private int _barTransparency = 30;
        private int _barFrost = 0;
        private string _avatarPath = "";
        private string _avatarShape = "circle";
        private Image _avatarImage;
        private string _loadedAvatarPath = "";
        private DateTime _loadedAvatarStamp = DateTime.MinValue;
        private string[] _quickNames = new string[0];
        private string[] _quickPaths = new string[0];
        private string _wallpaperFolder = "";
        private int _hoverIndex = -1;
        private MenuPopupForm _openMenu;
        private CalendarPopup _calendarForm;
        private ControlCenterPopup _controlCenterForm;
        private IntPtr _targetWindow = IntPtr.Zero;
        private IntPtr _lastExternalWindow = IntPtr.Zero;
        private BarHitForm _hitForm;
        private BarVeilForm _frostVeil;

        public BarForm()
        {
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = false;
            TopMost = true;
            AutoScaleMode = AutoScaleMode.None;
            Text = "DaozaiTopBar";
            BackColor = Color.Black;
            TransparencyKey = Color.Black;
            DoubleBuffered = true;
            SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.Opaque, true);
            Visible = false;
            _timer = new System.Windows.Forms.Timer();
            _timer.Interval = 250;
            _timer.Tick += delegate { TimerTick(); };
            _timer.Start();
        }

        protected override CreateParams CreateParams
        {
            get
            {
                CreateParams parameters = base.CreateParams;
                parameters.ExStyle |= 0x00000080;
                parameters.ExStyle |= 0x08000000;
                return parameters;
            }
        }

        protected override bool ShowWithoutActivation { get { return true; } }

        protected override void WndProc(ref Message message)
        {
            if (message.Msg == 0x0021)
            {
                message.Result = new IntPtr(3);
                return;
            }
            if (message.Msg == (int)APPBAR_CALLBACK)
            {
                BeginInvoke(new MethodInvoker(delegate
                {
                    if (_registered) { PositionBar(); Invalidate(); }
                }));
                return;
            }
            base.WndProc(ref message);
        }

        public void Apply(IntPtr island, int monitorLeft, int monitorTop, int monitorRight, int monitorBottom,
            int height, string barStyle, bool showMenus, bool showClock, bool showDate, bool showBattery,
            bool showRadioStatus, bool showControlCenter, string avatarPath, string avatarShape,
            string[] quickNames, string[] quickPaths, string wallpaperFolder, string helpPath,
            int barTransparency, int barFrost)
        {
            Rectangle monitor = Rectangle.FromLTRB(monitorLeft, monitorTop, monitorRight, monitorBottom);
            string newStyle = barStyle;
            if (newStyle != "translucent" && newStyle != "glass_dark" && newStyle != "glass_light") { newStyle = "default"; }
            bool styleChanged = _barStyle != newStyle;
            bool geometryChanged = !_registered || monitor != _monitor || height != _height || !Visible;
            int newTransparency = Math.Max(0, Math.Min(100, barTransparency));
            int newFrost = Math.Max(0, Math.Min(100, barFrost));
            bool slidersChanged = _barTransparency != newTransparency || _barFrost != newFrost;

            _island = island;
            _barStyle = newStyle;
            _barTransparency = newTransparency;
            _barFrost = newFrost;
            _showMenus = showMenus;
            _showClock = showClock;
            _showDate = showDate;
            _showBattery = showBattery;
            _showRadioStatus = showRadioStatus;
            _showControlCenter = showControlCenter;
            _avatarPath = avatarPath == null ? "" : avatarPath;
            _avatarShape = avatarShape == "rounded" ? "rounded" : "circle";
            _quickNames = quickNames == null ? new string[0] : (string[])quickNames.Clone();
            _quickPaths = quickPaths == null ? new string[0] : (string[])quickPaths.Clone();
            _wallpaperFolder = wallpaperFolder == null ? "" : wallpaperFolder;
            if (!string.IsNullOrEmpty(helpPath)) { _helpPath = helpPath; }
            LoadAvatar();

            if (styleChanged || geometryChanged)
            {
                CloseCalendar();
                CloseControlCenter();
            }

            if (geometryChanged)
            {
                UnregisterAppBar();
                _monitor = monitor;
                _height = Math.Max(1, height);
                _barRect = new Rectangle(monitor.Left, monitor.Top, monitor.Width, _height);
                Bounds = _barRect;
                if (!Visible) { Show(); }
                ApplyWindowStyle();
                EnsureHitForm();
                RegisterAppBar();
                PositionBar();
            }
            else
            {
                if (styleChanged || slidersChanged) { ApplyWindowStyle(); }
                PositionBar();
            }
            Invalidate();
        }

        private void ApplyWindowStyle()
        {
            int alpha = (int)Math.Round(255.0 * (100 - _barTransparency) / 100.0);
            if (alpha < 0) { alpha = 0; }
            if (alpha > 255) { alpha = 255; }
            if (_barStyle == "translucent")
            {
                EnableAccent(Handle, 2, Color.FromArgb(alpha, 24, 27, 31));
            }
            else if (_barStyle == "glass_dark")
            {
                EnableAccent(Handle, 4, Color.FromArgb(alpha, 24, 26, 30));
            }
            else if (_barStyle == "glass_light")
            {
                EnableAccent(Handle, 4, Color.FromArgb(alpha, 244, 245, 247));
            }
            else
            {
                EnableAccent(Handle, 0, Color.Black);
            }
            UpdateFrostVeil();
        }

        private void UpdateFrostVeil()
        {
            bool shouldShow = _barStyle != "default" && _barFrost > 0;
            if (!shouldShow)
            {
                try { if (_frostVeil != null && _frostVeil.Visible) { _frostVeil.Hide(); } } catch { }
                return;
            }
            if (_frostVeil == null || _frostVeil.IsDisposed)
            {
                _frostVeil = new BarVeilForm();
            }
            _frostVeil.BackColor = _barStyle == "glass_light"
                ? Color.White
                : Color.FromArgb(235, 238, 244);
            double veilOpacity = 0.55 * _barFrost / 100.0;
            _frostVeil.Opacity = Math.Max(0.005, Math.Min(0.55, veilOpacity));
            _frostVeil.Bounds = _barRect;
            if (!_frostVeil.Visible)
            {
                _frostVeil.Show();
                _frostVeil.Bounds = _barRect;
            }
            if (_registered) { PositionBar(); }
        }

        private void LoadAvatar()
        {
            if (string.IsNullOrEmpty(_avatarPath))
            {
                if (_avatarImage != null) { _avatarImage.Dispose(); _avatarImage = null; }
                _loadedAvatarPath = "";
                _loadedAvatarStamp = DateTime.MinValue;
                return;
            }
            try
            {
                if (!File.Exists(_avatarPath))
                {
                    if (_avatarImage != null) { _avatarImage.Dispose(); _avatarImage = null; }
                    _loadedAvatarPath = _avatarPath;
                    _loadedAvatarStamp = DateTime.MinValue;
                    return;
                }
                DateTime stamp = File.GetLastWriteTimeUtc(_avatarPath);
                if (_avatarImage != null && _loadedAvatarPath == _avatarPath && _loadedAvatarStamp == stamp) { return; }
                Image loaded = null;
                using (FileStream stream = new FileStream(_avatarPath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                using (Image temp = Image.FromStream(stream))
                {
                    loaded = new Bitmap(temp);
                }
                if (_avatarImage != null) { _avatarImage.Dispose(); }
                _avatarImage = loaded;
                _loadedAvatarPath = _avatarPath;
                _loadedAvatarStamp = stamp;
            }
            catch
            {
                if (_avatarImage != null) { _avatarImage.Dispose(); _avatarImage = null; }
                _loadedAvatarPath = _avatarPath;
                _loadedAvatarStamp = DateTime.MinValue;
            }
        }

        private void TimerTick()
        {
            if (!Visible) { return; }
            IntPtr foreground = GetForegroundWindow();
            if (IsUsableTarget(foreground)) { _lastExternalWindow = foreground; }
            if (_registered && Bounds != _barRect) { PositionBar(); }
            Invalidate();
        }

        private void PositionBar()
        {
            if (!_registered || !IsWindow(Handle)) { return; }
            IntPtr after = IsWindow(_island) ? _island : new IntPtr(-1);
            if (_hitForm != null && _hitForm.Visible && IsWindow(_hitForm.Handle))
            {
                SetWindowPos(_hitForm.Handle, after, _barRect.Left, _barRect.Top, _barRect.Width, _barRect.Height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                after = _hitForm.Handle;
            }
            SetWindowPos(Handle, after, _barRect.Left, _barRect.Top, _barRect.Width, _barRect.Height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if (_frostVeil != null && _frostVeil.Visible && IsWindow(_frostVeil.Handle))
            {
                SetWindowPos(_frostVeil.Handle, Handle, _barRect.Left, _barRect.Top, _barRect.Width, _barRect.Height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }

        private void EnsureHitForm()
        {
            if (_hitForm == null || _hitForm.IsDisposed)
            {
                _hitForm = new BarHitForm(this);
            }
            _hitForm.Bounds = _barRect;
            if (!_hitForm.Visible)
            {
                _hitForm.Show();
                _hitForm.Bounds = _barRect;
            }
        }

        private void RegisterAppBar()
        {
            APPBARDATA data = new APPBARDATA();
            data.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA));
            data.hWnd = Handle;
            data.uCallbackMessage = APPBAR_CALLBACK;
            data.uEdge = ABE_TOP;
            data.rc = new RECT { Left = _monitor.Left, Top = _monitor.Top, Right = _monitor.Right, Bottom = _monitor.Bottom };
            UIntPtr added = SHAppBarMessage(ABM_NEW, ref data);
            if (added == UIntPtr.Zero) { throw new Exception("ABM_NEW failed"); }
            SHAppBarMessage(ABM_QUERYPOS, ref data);
            data.rc.Bottom = data.rc.Top + _height;
            UIntPtr set = SHAppBarMessage(ABM_SETPOS, ref data);
            if (set == UIntPtr.Zero)
            {
                SHAppBarMessage(ABM_REMOVE, ref data);
                throw new Exception("ABM_SETPOS failed");
            }
            _barRect = Rectangle.FromLTRB(data.rc.Left, data.rc.Top, data.rc.Right, data.rc.Bottom);
            _registered = true;
        }

        private void UnregisterAppBar()
        {
            if (!_registered) { return; }
            APPBARDATA data = new APPBARDATA();
            data.cbSize = (uint)Marshal.SizeOf(typeof(APPBARDATA));
            data.hWnd = Handle;
            SHAppBarMessage(ABM_REMOVE, ref data);
            _registered = false;
        }

        public void HideBar()
        {
            CloseCalendar();
            CloseControlCenter();
            CloseOpenMenu();
            UnregisterAppBar();
            try { if (_hitForm != null) { _hitForm.Hide(); } } catch { }
            try { if (_frostVeil != null) { _frostVeil.Hide(); } } catch { }
            if (Visible) { Hide(); }
        }

        protected override void Dispose(bool disposing)
        {
            try { UnregisterAppBar(); } catch { }
            if (disposing)
            {
                try { _timer.Stop(); _timer.Dispose(); } catch { }
                try { if (_avatarImage != null) { _avatarImage.Dispose(); _avatarImage = null; } } catch { }
                try { if (_hitForm != null) { _hitForm.Dispose(); _hitForm = null; } } catch { }
                try { if (_frostVeil != null) { _frostVeil.Dispose(); _frostVeil = null; } } catch { }
            }
            base.Dispose(disposing);
        }

        private bool IsLightStyle() { return _barStyle == "glass_light"; }

        private float GetScale()
        {
            uint dpi = DpiOf(Handle);
            return dpi <= 0 ? 1f : dpi / 96f;
        }

        private void GetBattery(out string text, out int level, out bool charging)
        {
            text = "AC";
            level = -1;
            charging = false;
            try
            {
                SYSTEM_POWER_STATUS status;
                if (!GetSystemPowerStatus(out status)) { return; }
                bool hasBattery = (status.BatteryFlag & 128) == 0;
                if (status.BatteryLifePercent <= 100 && hasBattery)
                {
                    level = status.BatteryLifePercent;
                    text = level + "%";
                }
                if (hasBattery && (status.ACLineStatus == 1 || (status.BatteryFlag & 8) != 0))
                {
                    charging = true;
                }
            }
            catch { }
        }

        private List<RightItem> BuildRightItems(Graphics graphics, Font font, StringFormat format, Color primary, Color secondary)
        {
            List<RightItem> items = new List<RightItem>();
            if (_showClock)
            {
                string time = DateTime.Now.ToString("HH:mm");
                items.Add(new RightItem { Kind = RK_TIME, Text = time, Width = graphics.MeasureString(time, font, 10000, format).Width, Color = primary });
            }
            if (_showDate)
            {
                string[] weekdays = { "\u5468\u65e5", "\u5468\u4e00", "\u5468\u4e8c", "\u5468\u4e09", "\u5468\u56db", "\u5468\u4e94", "\u5468\u516d" };
                DateTime now = DateTime.Now;
                string date = now.Month + "\u6708" + now.Day + "\u65e5 " + weekdays[(int)now.DayOfWeek];
                items.Add(new RightItem { Kind = RK_DATE, Text = date, Width = graphics.MeasureString(date, font, 10000, format).Width, Color = primary });
            }
            if (_showControlCenter)
            {
                items.Add(new RightItem { Kind = RK_CONTROL, Text = "", Width = Math.Max(16f, _height * 0.45f), Color = primary });
            }
            if (_showBattery)
            {
                string text; int level; bool charging;
                GetBattery(out text, out level, out charging);
                float iconWidth = Math.Max(18f, _height * 0.42f);
                float chargeArea = charging ? Math.Max(12f, _height * 0.24f) : 0f;
                float textWidth = graphics.MeasureString(text, font, 10000, format).Width;
                items.Add(new RightItem { Kind = RK_BATTERY, Text = text, Width = iconWidth + chargeArea + _height * 0.12f + textWidth, Color = primary, BatteryLevel = level, Charging = charging });
            }
            if (_showRadioStatus)
            {
                bool light = IsLightStyle();
                bool bluetoothAvailable = TopBarWindow.GetBluetoothAvailable();
                bool bluetoothOn = bluetoothAvailable && TopBarWindow.GetBluetoothOn();
                bool wifiAvailable = TopBarWindow.GetWifiAvailable();
                bool wifiOn = wifiAvailable && TopBarWindow.GetWifiOn();
                Color offColor = light ? Color.FromArgb(120, 122, 126) : Color.FromArgb(150, 155, 162);
                Color unavailableColor = light ? Color.FromArgb(165, 166, 168) : Color.FromArgb(95, 100, 106);
                items.Add(new RightItem
                {
                    Kind = RK_BLUETOOTH, Text = "\uE702", Glyph = true,
                    Width = Math.Max(16f, _height * 0.36f),
                    Color = !bluetoothAvailable ? unavailableColor : (bluetoothOn ? primary : offColor)
                });
                items.Add(new RightItem
                {
                    Kind = RK_WIFI, Text = "", Glyph = false,
                    Width = Math.Max(22f, _height * 0.46f),
                    Color = !wifiAvailable ? unavailableColor : (wifiOn ? primary : offColor)
                });
            }
            return items;
        }

        private void DrawBattery(Graphics graphics, Font font, StringFormat format, RightItem item)
        {
            float iconWidth = Math.Max(18f, _height * 0.42f);
            float iconHeight = Math.Max(10f, _height * 0.25f);
            float chargeArea = item.Charging ? Math.Max(12f, _height * 0.24f) : 0f;
            float iconY = (_height - iconHeight) / 2f;
            RectangleF body = new RectangleF(item.Rect.X, iconY, iconWidth * 0.86f, iconHeight);
            using (GraphicsPath path = RoundedRect(body, iconHeight * 0.22f))
            using (SolidBrush brush = new SolidBrush(item.Color))
            using (Pen pen = new Pen(item.Color, Math.Max(1.2f, _height * 0.028f)))
            {
                graphics.DrawPath(pen, path);
                if (item.BatteryLevel >= 0)
                {
                    float fillWidth = (body.Width - 4f) * Math.Max(0, Math.Min(100, item.BatteryLevel)) / 100f;
                    RectangleF fill = new RectangleF(body.Left + 2f, body.Top + 2f, Math.Max(0f, fillWidth), body.Height - 4f);
                    if (fill.Width > 0) { graphics.FillRectangle(brush, fill); }
                }
                float tipWidth = Math.Max(2f, _height * 0.045f);
                graphics.FillRectangle(brush, new RectangleF(body.Right + 1f, body.Top + body.Height * 0.32f, tipWidth, body.Height * 0.36f));
            }
            if (item.Charging)
            {
                DrawBatteryChargeBolt(graphics, item, iconWidth, chargeArea, item.Color);
            }
            using (SolidBrush brush = new SolidBrush(item.Color))
            {
                graphics.DrawString(item.Text, font, brush,
                    new RectangleF(item.Rect.X + iconWidth + chargeArea + _height * 0.12f, 0, item.Rect.Width - iconWidth - chargeArea - _height * 0.12f, _height), format);
            }
        }

        private void DrawBatteryChargeBolt(Graphics graphics, RightItem item, float iconWidth, float chargeArea, Color color)
        {
            float boltHeight = Math.Max(12f, _height * 0.32f);
            float boltWidth = Math.Max(7f, _height * 0.14f);
            float centerX = item.Rect.X + iconWidth + chargeArea * 0.5f;
            float top = (_height - boltHeight) / 2f;
            using (SolidBrush brush = new SolidBrush(color))
            {
                graphics.FillPolygon(brush, new PointF[]
                {
                    new PointF(centerX + boltWidth * 0.36f, top),
                    new PointF(centerX - boltWidth * 0.43f, top + boltHeight * 0.56f),
                    new PointF(centerX - boltWidth * 0.08f, top + boltHeight * 0.56f),
                    new PointF(centerX - boltWidth * 0.28f, top + boltHeight),
                    new PointF(centerX + boltWidth * 0.43f, top + boltHeight * 0.40f),
                    new PointF(centerX + boltWidth * 0.08f, top + boltHeight * 0.40f)
                });
            }
        }

        private void DrawControlCenterIcon(Graphics graphics, RightItem item)
        {
            float width = Math.Max(8f, item.Width * 0.92f);
            float x = item.Rect.X + (item.Width - width) / 2f;
            float lineHeight = Math.Max(2f, _height * 0.05f);
            float knob = Math.Max(2.5f, _height * 0.055f);
            using (SolidBrush brush = new SolidBrush(item.Color))
            {
                float y1 = _height * 0.38f;
                float y2 = _height * 0.62f;
                graphics.FillRectangle(brush, x, y1 - lineHeight / 2f, width, lineHeight);
                graphics.FillRectangle(brush, x, y2 - lineHeight / 2f, width, lineHeight);
                graphics.FillEllipse(brush, x + width * 0.26f - knob, y1 - knob, knob * 2f, knob * 2f);
                graphics.FillEllipse(brush, x + width * 0.72f - knob, y2 - knob, knob * 2f, knob * 2f);
            }
        }

        private void DrawRightSide(Graphics graphics, Font font, StringFormat format, Color primary, Color secondary, float padding, float gap)
        {
            List<RightItem> items = BuildRightItems(graphics, font, format, primary, secondary);
            using (Font iconFont = new Font("Segoe MDL2 Assets", Math.Max(10f, _height * 0.36f), FontStyle.Regular, GraphicsUnit.Pixel))
            using (StringFormat iconFormat = new StringFormat())
            {
                iconFormat.Alignment = StringAlignment.Center;
                iconFormat.LineAlignment = StringAlignment.Center;
            float x = Width - padding;
            foreach (RightItem item in items)
            {
                x -= item.Width;
                item.Rect = new RectangleF(x, 0, item.Width, _height);
                _rightHits.Add(item);
                if (item.Kind == RK_BATTERY)
                {
                    DrawBattery(graphics, font, format, item);
                }
                else if (item.Kind == RK_CONTROL)
                {
                    DrawControlCenterIcon(graphics, item);
                }
                else if (item.Kind == RK_WIFI)
                {
                    TopBarWindow.DrawWifiIcon(graphics,
                        item.Rect.X + item.Width / 2f, _height / 2f,
                        Math.Max(22f, _height * 0.75f), item.Color,
                        Math.Max(1.4f, _height * 0.05f));
                }
                else if (item.Glyph)
                {
                    using (SolidBrush brush = new SolidBrush(item.Color))
                    {
                        graphics.DrawString(item.Text, iconFont, brush, new RectangleF(x, 0, item.Width, _height), iconFormat);
                    }
                }
                else
                {
                    using (SolidBrush brush = new SolidBrush(item.Color))
                    {
                        graphics.DrawString(item.Text, font, brush, new RectangleF(x, 0, item.Width + 1f, _height), format);
                    }
                }
                x -= gap;
            }
            }
        }

        private static GraphicsPath RoundedRect(RectangleF rect, float radius)
        {
            float r = Math.Min(radius, Math.Min(rect.Width, rect.Height) / 2f);
            GraphicsPath path = new GraphicsPath();
            if (r <= 0.01f)
            {
                path.AddRectangle(rect);
                return path;
            }
            float d = r * 2f;
            path.AddArc(rect.Left, rect.Top, d, d, 180, 90);
            path.AddArc(rect.Right - d, rect.Top, d, d, 270, 90);
            path.AddArc(rect.Right - d, rect.Bottom - d, d, d, 0, 90);
            path.AddArc(rect.Left, rect.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        private void DrawAvatar(Graphics graphics, RectangleF rect, bool light)
        {
            GraphicsPath path;
            if (_avatarShape == "rounded")
            {
                path = RoundedRect(rect, Math.Min(rect.Width, rect.Height) * 0.28f);
            }
            else
            {
                path = new GraphicsPath();
                path.AddEllipse(rect);
            }
            using (path)
            {
                if (_avatarImage != null)
                {
                    graphics.SetClip(path);
                    graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
                    graphics.DrawImage(_avatarImage, rect);
                    graphics.ResetClip();
                }
                else
                {
                    using (LinearGradientBrush brush = new LinearGradientBrush(rect, Color.FromArgb(86, 139, 239), Color.FromArgb(123, 97, 255), 45f))
                    {
                        graphics.FillPath(brush, path);
                    }
                    using (Font font = new Font("Microsoft YaHei UI", Math.Max(8f, rect.Height * 0.46f), FontStyle.Bold, GraphicsUnit.Pixel))
                    using (StringFormat format = new StringFormat())
                    using (SolidBrush brush = new SolidBrush(Color.FromArgb(250, 250, 250)))
                    {
                        format.Alignment = StringAlignment.Center;
                        format.LineAlignment = StringAlignment.Center;
                        graphics.DrawString("\u5c9b", font, brush, rect, format);
                    }
                }
                using (Pen pen = new Pen(light ? Color.FromArgb(90, 0, 0, 0) : Color.FromArgb(90, 255, 255, 255), Math.Max(1f, _height * 0.022f)))
                {
                    graphics.DrawPath(pen, path);
                }
            }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics graphics = e.Graphics;
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
            graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            Rectangle bounds = ClientRectangle;
            if (bounds.Width <= 0 || bounds.Height <= 0) { return; }
            bool light = IsLightStyle();
            // The layered window uses pure black as its TransparencyKey, so use near-black
            // for light-theme ink; pure black would become click-through/transparent.
            Color primary = light ? Color.FromArgb(8, 8, 10) : Color.FromArgb(246, 246, 246);
            Color secondary = light ? Color.FromArgb(32, 32, 34) : Color.FromArgb(214, 219, 224);

            if (_barStyle == "default")
            {
                using (LinearGradientBrush background = new LinearGradientBrush(bounds, Color.FromArgb(37, 40, 44), Color.FromArgb(17, 19, 22), LinearGradientMode.Vertical))
                {
                    graphics.FillRectangle(background, bounds);
                }
                using (Pen border = new Pen(Color.FromArgb(62, 255, 255, 255), 1f))
                {
                    graphics.DrawLine(border, 0, bounds.Height - 1, bounds.Width, bounds.Height - 1);
                }
            }

            _menuHits.Clear();
            _rightHits.Clear();
            if (_showMenus)
            {
                float padding = Math.Max(8f, _height * 0.22f);
                float fontSize = Math.Max(12f, _height * 0.38f);
                float avatarSize = Math.Max(14f, _height * 0.64f);
                float avatarX = padding;
                float avatarY = (_height - avatarSize) / 2f;
                RectangleF avatarRect = new RectangleF(avatarX, avatarY, avatarSize, avatarSize);
                using (Font font = new Font("Microsoft YaHei UI", fontSize, FontStyle.Bold, GraphicsUnit.Pixel))
                using (StringFormat format = new StringFormat(StringFormat.GenericTypographic))
                using (SolidBrush textBrush = new SolidBrush(primary))
                using (SolidBrush hoverBrush = new SolidBrush(light ? Color.FromArgb(32, 0, 0, 0) : Color.FromArgb(36, 255, 255, 255)))
                {
                    format.FormatFlags |= StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces;
                    format.LineAlignment = StringAlignment.Center;
                    format.Alignment = StringAlignment.Near;

                    if (_hoverIndex == 0)
                    {
                        RectangleF hover = new RectangleF(avatarRect.X - 3f, avatarRect.Y - 3f, avatarRect.Width + 6f, avatarRect.Height + 6f);
                        using (GraphicsPath hoverPath = RoundedRect(hover, Math.Min(hover.Width, hover.Height) * 0.28f))
                        {
                            graphics.FillPath(hoverBrush, hoverPath);
                        }
                    }
                    DrawAvatar(graphics, avatarRect, light);
                    MenuHit avatarHit = new MenuHit();
                    avatarHit.Key = "avatar";
                    avatarHit.Rect = Rectangle.Round(new RectangleF(avatarRect.X - 3f, avatarRect.Y - 3f, avatarRect.Width + 6f, avatarRect.Height + 6f));
                    _menuHits.Add(avatarHit);

                    float buttonPadding = Math.Max(9f, _height * 0.22f);
                    float labelGap = Math.Max(4f, _height * 0.12f);
                    float x = avatarRect.Right + Math.Max(10f, _height * 0.28f);
                    string[] labels = { "\u6587\u4ef6", "\u7f16\u8f91", "\u663e\u793a", "\u524d\u5f80", "\u7a97\u53e3", "\u5e2e\u52a9" };
                    string[] keys = { "file", "edit", "view", "go", "window", "help" };
                    for (int i = 0; i < labels.Length; i++)
                    {
                        float width = graphics.MeasureString(labels[i], font, 10000, format).Width;
                        RectangleF rect = new RectangleF(x, 2f, width + buttonPadding * 2f, _height - 4f);
                        MenuHit hit = new MenuHit();
                        hit.Key = keys[i];
                        hit.Rect = Rectangle.Round(rect);
                        _menuHits.Add(hit);
                        int hitIndex = _menuHits.Count - 1;
                        if (_hoverIndex == hitIndex)
                        {
                            using (GraphicsPath hover = RoundedRect(rect, Math.Max(4f, _height * 0.14f)))
                            {
                                graphics.FillPath(hoverBrush, hover);
                            }
                        }
                        graphics.DrawString(labels[i], font, textBrush, new RectangleF(x + buttonPadding, 0, width + 2f, _height), format);
                        x = rect.Right + labelGap;
                    }
                }
            }

            float rightPadding = Math.Max(9f, _height * 0.32f);
            float rightGap = Math.Max(7f, _height * 0.26f);
            using (Font statusFont = new Font("Microsoft YaHei UI", Math.Max(11f, _height * 0.35f), FontStyle.Bold, GraphicsUnit.Pixel))
            using (StringFormat statusFormat = new StringFormat(StringFormat.GenericTypographic))
            {
                statusFormat.FormatFlags |= StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces;
                statusFormat.LineAlignment = StringAlignment.Center;
                statusFormat.Alignment = StringAlignment.Near;
                DrawRightSide(graphics, statusFont, statusFormat, primary, secondary, rightPadding, rightGap);
            }
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            base.OnMouseMove(e);
            HandlePointerMove(e.Location);
            Cursor = IsPointerInteractive(e.Location) ? Cursors.Hand : Cursors.Default;
        }

        private void HandlePointerMove(Point location)
        {
            int index = HitMenu(location);
            if (index != _hoverIndex)
            {
                _hoverIndex = index;
                Invalidate();
            }
        }

        protected override void OnMouseLeave(EventArgs e)
        {
            base.OnMouseLeave(e);
            HandlePointerLeave();
            Cursor = Cursors.Default;
        }

        private void HandlePointerLeave()
        {
            if (_hoverIndex != -1)
            {
                _hoverIndex = -1;
                Invalidate();
            }
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            if (e.Button != MouseButtons.Left) { return; }
            HandlePointerUp(e.Location);
        }

        private void HandlePointerUp(Point location)
        {
            int index = HitMenu(location);
            if (index >= 0)
            {
                ShowMenu(index);
                return;
            }
            RightItem item = HitRight(location);
            if (item != null)
            {
                if (item.Kind == RK_TIME || item.Kind == RK_DATE) { ToggleCalendar(); }
                else if (item.Kind == RK_BATTERY || item.Kind == RK_WIFI || item.Kind == RK_BLUETOOTH || item.Kind == RK_CONTROL) { ToggleControlCenter(); }
            }
        }

        private bool IsPointerInteractive(Point location)
        {
            return HitMenu(location) >= 0 || HitRight(location) != null;
        }

        private int HitMenu(Point point)
        {
            if (!_showMenus) { return -1; }
            for (int i = 0; i < _menuHits.Count; i++)
            {
                if (_menuHits[i].Rect.Contains(point)) { return i; }
            }
            return -1;
        }

        private RightItem HitRight(Point point)
        {
            PointF p = new PointF(point.X, point.Y);
            for (int i = 0; i < _rightHits.Count; i++)
            {
                if (_rightHits[i].Rect.Contains(p)) { return _rightHits[i]; }
            }
            return null;
        }

        private MenuEntry Entry(string text, Action action, string shortcut, bool enabled)
        {
            MenuEntry entry = new MenuEntry();
            entry.Text = text;
            entry.Action = action;
            entry.Shortcut = shortcut;
            entry.Enabled = enabled;
            return entry;
        }

        private MenuEntry SeparatorEntry()
        {
            MenuEntry entry = new MenuEntry();
            entry.IsSeparator = true;
            return entry;
        }

        private void CloseOpenMenu()
        {
            try { if (_openMenu != null) { _openMenu.Close(); _openMenu = null; } } catch { }
        }

        private void ShowMenu(int index)
        {
            if (index < 0 || index >= _menuHits.Count) { return; }
            MenuHit hit = _menuHits[index];
            CloseOpenMenu();
            CloseCalendar();
            CloseControlCenter();
            CaptureTargetWindow();
            bool hasTarget = _targetWindow != IntPtr.Zero;

            List<MenuEntry> entries = new List<MenuEntry>();
            if (hit.Key == "avatar")
            {
                entries.Add(Entry("\u66f4\u6362\u5934\u50cf\u2026", delegate { PickAvatar(); }, null, true));
                entries.Add(Entry("\u4f7f\u7528\u9ed8\u8ba4\u5934\u50cf", delegate { SetDefaultAvatar(); }, null, true));
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u5207\u6362\u5934\u50cf\u5f62\u72b6\uff08\u5f53\u524d\uff1a" + (_avatarShape == "rounded" ? "\u5706\u89d2\u65b9\u5f62" : "\u5706\u5f62") + "\uff09",
                    delegate { CycleAvatarShape(); }, null, true));
            }
            else if (hit.Key == "file")
            {
                entries.Add(Entry("\u65b0\u5efa\u6587\u4ef6\u7a97\u53e3", delegate { RunDelayed(delegate { NewFileWindow(); }); }, null, true));
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u5173\u95ed\u7a97\u53e3", delegate { RunDelayed(delegate { CloseTargetWindow(); }); }, null, hasTarget));
                entries.Add(Entry("\u5173\u95ed\u6240\u6709\u7a97\u53e3", delegate { RunDelayed(delegate { CloseAllTargetWindows(); }); }, null, hasTarget));
            }
            else if (hit.Key == "edit")
            {
                entries.Add(Entry("\u64a4\u9500", delegate { RunDelayed(delegate { SendEditKey(0x5A); }); }, "Ctrl+Z", hasTarget));
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u526a\u5207", delegate { RunDelayed(delegate { SendEditKey(0x58); }); }, "Ctrl+X", hasTarget));
                entries.Add(Entry("\u62f7\u8d1d", delegate { RunDelayed(delegate { SendEditKey(0x43); }); }, "Ctrl+C", hasTarget));
                entries.Add(Entry("\u7c98\u8d34", delegate { RunDelayed(delegate { SendEditKey(0x56); }); }, "Ctrl+V", hasTarget));
            }
            else if (hit.Key == "view")
            {
                entries.Add(Entry("\u5207\u6362\u83dc\u5355\u680f\u4e3b\u9898\uff08\u5f53\u524d\uff1a" + StyleLabel(_barStyle) + "\uff09",
                    delegate { CycleBarStyle(); }, null, true));
                entries.Add(Entry("\u9009\u62e9\u58c1\u7eb8\u6587\u4ef6\u5939\u2026", delegate { PickWallpaperFolder(); }, null, true));
                entries.Add(Entry("\u4e0b\u4e00\u5f20\u58c1\u7eb8", delegate { NextWallpaper(); }, null, true));
            }
            else if (hit.Key == "go")
            {
                int count = Math.Min(_quickNames.Length, _quickPaths.Length);
                int added = 0;
                for (int i = 0; i < count; i++)
                {
                    string label = _quickNames[i];
                    string path = _quickPaths[i];
                    if (string.IsNullOrWhiteSpace(path)) { continue; }
                    if (string.IsNullOrWhiteSpace(label)) { label = path; }
                    string captured = path;
                    entries.Add(Entry(label, delegate { RunDelayed(delegate { OpenFolder(captured); }); }, null, true));
                    added++;
                }
                if (added == 0)
                {
                    entries.Add(Entry("\uff08\u8fd8\u6ca1\u6709\u5feb\u901f\u8bbf\u95ee\u6587\u4ef6\u5939\uff0c\u53ef\u5728\u4e0b\u65b9\u6dfb\u52a0\uff09", null, null, false));
                }
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u6dfb\u52a0\u5feb\u901f\u8bbf\u95ee\u6587\u4ef6\u5939\u2026", delegate { AddQuickFolder(); }, null, true));
                if (added > 0)
                {
                    entries.Add(Entry("\u6e05\u7a7a\u5feb\u901f\u8bbf\u95ee\u6587\u4ef6\u5939", delegate { ClearQuickFolders(); }, null, true));
                }
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u56de\u6536\u7ad9", delegate { RunDelayed(delegate { OpenRecycleBin(); }); }, null, true));
            }
            else if (hit.Key == "window")
            {
                entries.Add(Entry("\u7f29\u653e\uff08\u6700\u5927\u5316/\u8fd8\u539f\uff09", delegate { RunDelayed(delegate { ToggleMaximize(); }); }, null, hasTarget));
                entries.Add(Entry("\u6700\u5c0f\u5316", delegate { RunDelayed(delegate { MinimizeTarget(); }); }, null, hasTarget));
                entries.Add(Entry("\u5173\u95ed", delegate { RunDelayed(delegate { CloseTargetWindow(); }); }, null, hasTarget));
            }
            else if (hit.Key == "help")
            {
                entries.Add(Entry("\u9690\u85cf\u9876\u90e8\u83dc\u5355\u680f", delegate { RequestHide(); }, null, true));
                entries.Add(SeparatorEntry());
                entries.Add(Entry("\u5173\u4e8e\u9876\u90e8\u83dc\u5355\u680f", delegate { ShowAbout(); }, null, true));
                entries.Add(Entry("\u6253\u5f00\u4f7f\u7528\u8bf4\u660e", delegate { OpenHelp(); }, null, true));
            }
            MenuPopupForm menu = new MenuPopupForm(entries, GetScale(), Math.Max(12f, _height * 0.38f), _monitor, new Point(_barRect.Left + hit.Rect.Left, _barRect.Top + _height + 2));
            menu.FormClosed += delegate
            {
                if (object.ReferenceEquals(_openMenu, menu)) { _openMenu = null; }
            };
            _openMenu = menu;
            menu.Show();
        }

        private static string StyleLabel(string style)
        {
            if (style == "translucent") { return "\u534a\u900f\u660e"; }
            if (style == "glass_dark") { return "\u6bdb\u73bb\u7483 \u00b7 \u6df1"; }
            if (style == "glass_light") { return "\u6bdb\u73bb\u7483 \u00b7 \u6d45"; }
            return "\u9ed8\u8ba4";
        }

        private void CycleBarStyle()
        {
            string next;
            if (_barStyle == "default") { next = "translucent"; }
            else if (_barStyle == "translucent") { next = "glass_dark"; }
            else if (_barStyle == "glass_dark") { next = "glass_light"; }
            else { next = "default"; }
            RequestBarStyle(next);
        }

        private void CycleAvatarShape()
        {
            string next = _avatarShape == "rounded" ? "circle" : "rounded";
            _avatarShape = next;
            Invalidate();
            RequestAvatarShape(next);
        }

        private void PickAvatar()
        {
            using (OpenFileDialog dialog = new OpenFileDialog())
            {
                dialog.Title = "\u9009\u62e9\u83dc\u5355\u680f\u5934\u50cf";
                dialog.Filter = "\u56fe\u7247\u6587\u4ef6|*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff|所有文件|*.*";
                try
                {
                    if (dialog.ShowDialog(this) == DialogResult.OK)
                    {
                        _avatarPath = dialog.FileName;
                        LoadAvatar();
                        Invalidate();
                        RequestAvatarPath(dialog.FileName);
                    }
                }
                catch { }
            }
        }

        private void SetDefaultAvatar()
        {
            _avatarPath = "";
            LoadAvatar();
            Invalidate();
            RequestAvatarPath("\u9ed8\u8ba4");
        }

        private void NextWallpaper()
        {
            string folder = Environment.ExpandEnvironmentVariables(_wallpaperFolder == null ? "" : _wallpaperFolder);
            if (string.IsNullOrWhiteSpace(folder) || !Directory.Exists(folder))
            {
                MessageBox.Show("\u8bf7\u5148\u901a\u8fc7\u300c\u663e\u793a \u2192 \u9009\u62e9\u58c1\u7eb8\u6587\u4ef6\u5939\u2026\u300d\u9009\u62e9\u4e00\u4e2a\u5305\u542b\u56fe\u7247\u7684\u6587\u4ef6\u5939\u3002", "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            bool hasImage = false;
            try
            {
                foreach (string file in Directory.GetFiles(folder))
                {
                    string ext = Path.GetExtension(file).ToLowerInvariant();
                    if (ext == ".jpg" || ext == ".jpeg" || ext == ".png" || ext == ".bmp" || ext == ".gif") { hasImage = true; break; }
                }
            }
            catch { }
            if (!hasImage)
            {
                MessageBox.Show("\u8f6e\u6362\u58c1\u7eb8\u6587\u4ef6\u5939\u4e2d\u6ca1\u6709\u56fe\u7247\u3002", "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            RequestWallpaperNext();
        }

        private void PickWallpaperFolder()
        {
            using (FolderBrowserDialog dialog = new FolderBrowserDialog())
            {
                dialog.Description = "\u9009\u62e9\u8f6e\u6362\u58c1\u7eb8\u6587\u4ef6\u5939";
                dialog.ShowNewFolderButton = true;
                try
                {
                    if (!string.IsNullOrWhiteSpace(_wallpaperFolder) && Directory.Exists(_wallpaperFolder))
                    {
                        dialog.SelectedPath = _wallpaperFolder;
                    }
                    if (dialog.ShowDialog(this) == DialogResult.OK)
                    {
                        _wallpaperFolder = dialog.SelectedPath;
                        Invalidate();
                        RequestWallpaperFolder(dialog.SelectedPath);
                    }
                }
                catch { }
            }
        }

        private void AddQuickFolder()
        {
            if (_quickPaths.Length >= 5)
            {
                MessageBox.Show("\u6700\u591a\u6dfb\u52a0 5 \u4e2a\u5feb\u901f\u8bbf\u95ee\u6587\u4ef6\u5939\u3002", "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            using (FolderBrowserDialog dialog = new FolderBrowserDialog())
            {
                dialog.Description = "\u9009\u62e9\u8981\u6dfb\u52a0\u5230\u300c\u524d\u5f80\u300d\u83dc\u5355\u7684\u6587\u4ef6\u5939";
                dialog.ShowNewFolderButton = true;
                try
                {
                    if (dialog.ShowDialog(this) == DialogResult.OK)
                    {
                        RequestQuickFolder(dialog.SelectedPath);
                    }
                }
                catch { }
            }
        }

        private void ClearQuickFolders()
        {
            RequestQuickFoldersClear();
        }

        private static void RunDelayed(MethodInvoker action)
        {
            System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer();
            timer.Interval = 90;
            timer.Tick += delegate
            {
                timer.Stop();
                timer.Dispose();
                try { action(); } catch { }
            };
            timer.Start();
        }

        private void CaptureTargetWindow()
        {
            IntPtr foreground = GetForegroundWindow();
            if (IsUsableTarget(foreground)) { _targetWindow = foreground; return; }
            if (IsUsableTarget(_lastExternalWindow)) { _targetWindow = _lastExternalWindow; return; }
            _targetWindow = IntPtr.Zero;
        }

        private IntPtr ResolveTargetWindow()
        {
            if (IsUsableTarget(_targetWindow)) { return _targetWindow; }
            if (IsUsableTarget(_lastExternalWindow)) { return _lastExternalWindow; }
            return IntPtr.Zero;
        }

        private bool IsUsableTarget(IntPtr hwnd)
        {
            if (hwnd == IntPtr.Zero || !IsWindow(hwnd) || !IsWindowVisible(hwnd)) { return false; }
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid == 0 || pid == GetCurrentProcessId()) { return false; }
            string title = TitleOf(hwnd);
            if (string.IsNullOrEmpty(title)) { return false; }
            string cls = ClassOf(hwnd);
            if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd") { return false; }
            return true;
        }

        private void NewFileWindow()
        {
            try
            {
                Process.Start(new ProcessStartInfo("explorer.exe", "shell:MyComputerFolder") { UseShellExecute = true });
            }
            catch (Exception error)
            {
                MessageBox.Show("\u65e0\u6cd5\u6253\u5f00\u6587\u4ef6\u7ba1\u7406\u5668\uff1a" + error.Message, "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        private void CloseTargetWindow()
        {
            IntPtr target = ResolveTargetWindow();
            if (target == IntPtr.Zero) { return; }
            try { PostMessage(target, WM_CLOSE, IntPtr.Zero, IntPtr.Zero); } catch { }
        }

        private void CloseAllTargetWindows()
        {
            IntPtr target = ResolveTargetWindow();
            if (target == IntPtr.Zero) { return; }
            uint pid;
            GetWindowThreadProcessId(target, out pid);
            if (pid == 0 || pid == GetCurrentProcessId()) { return; }
            EnumWindows(delegate(IntPtr hwnd, IntPtr lParam)
            {
                if (!IsWindowVisible(hwnd)) { return true; }
                uint current;
                GetWindowThreadProcessId(hwnd, out current);
                if (current != pid) { return true; }
                if (string.IsNullOrEmpty(TitleOf(hwnd))) { return true; }
                string cls = ClassOf(hwnd);
                if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd") { return true; }
                PostMessage(hwnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
                return true;
            }, IntPtr.Zero);
        }

        private void ToggleMaximize()
        {
            IntPtr target = ResolveTargetWindow();
            if (target == IntPtr.Zero) { return; }
            try { ShowWindowAsync(target, IsZoomed(target) ? SW_RESTORE : SW_MAXIMIZE); } catch { }
        }

        private void MinimizeTarget()
        {
            IntPtr target = ResolveTargetWindow();
            if (target == IntPtr.Zero) { return; }
            try { ShowWindowAsync(target, SW_MINIMIZE); } catch { }
        }

        private void SendEditKey(byte key)
        {
            IntPtr target = ResolveTargetWindow();
            if (target == IntPtr.Zero) { return; }
            try
            {
                SetForegroundWindow(target);
                Thread.Sleep(50);
                keybd_event(0x11, 0, 0, UIntPtr.Zero);
                keybd_event(key, 0, 0, UIntPtr.Zero);
                keybd_event(key, 0, 2, UIntPtr.Zero);
                keybd_event(0x11, 0, 2, UIntPtr.Zero);
            }
            catch { }
        }

        private void OpenFolder(string path)
        {
            string expanded = Environment.ExpandEnvironmentVariables(path == null ? "" : path);
            if (string.IsNullOrWhiteSpace(expanded) || !Directory.Exists(expanded))
            {
                MessageBox.Show("\u627e\u4e0d\u5230\u6587\u4ef6\u5939\uff1a" + path, "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }
            try { Process.Start(new ProcessStartInfo(expanded) { UseShellExecute = true }); } catch { }
        }

        private void OpenRecycleBin()
        {
            try { Process.Start(new ProcessStartInfo("explorer.exe", "shell:RecycleBinFolder") { UseShellExecute = true }); } catch { }
        }

        private void OpenHelp()
        {
            try
            {
                if (!string.IsNullOrEmpty(_helpPath) && File.Exists(_helpPath))
                {
                    Process.Start(new ProcessStartInfo(_helpPath) { UseShellExecute = true });
                }
                else
                {
                    MessageBox.Show("\u6ca1\u6709\u627e\u5230\u4f7f\u7528\u8bf4\u660e\u6587\u4ef6\u3002", "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
                }
            }
            catch (Exception error)
            {
                MessageBox.Show("\u65e0\u6cd5\u6253\u5f00\u4f7f\u7528\u8bf4\u660e\uff1a" + error.Message, "\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Error);
            }
        }

        private void ShowAbout()
        {
            MessageBox.Show("\u5c9b\u4ed4\u9876\u90e8\u83dc\u5355\u680f\n\n\u53c2\u8003 macOS \u83dc\u5355\u680f\u505a\u7684 Windows \u9876\u90e8\u4fbf\u6377\u5de5\u5177\u3002", "\u5173\u4e8e\u9876\u90e8\u83dc\u5355\u680f", MessageBoxButtons.OK, MessageBoxIcon.Information);
        }

        private void CloseCalendar()
        {
            CalendarPopup popup = _calendarForm;
            _calendarForm = null;
            if (popup != null)
            {
                try { popup.Close(); } catch { }
                try { popup.Dispose(); } catch { }
            }
        }

        private void CloseControlCenter()
        {
            ControlCenterPopup popup = _controlCenterForm;
            _controlCenterForm = null;
            if (popup != null)
            {
                try { popup.Close(); } catch { }
                try { popup.Dispose(); } catch { }
            }
        }

        private void ToggleCalendar()
        {
            if (_calendarForm != null)
            {
                CloseCalendar();
                return;
            }
            CloseControlCenter();
            CloseOpenMenu();
            try
            {
                CalendarPopup popup = new CalendarPopup(GetScale(), _monitor, _height);
                _calendarForm = popup;
                popup.FormClosed += delegate
                {
                    if (object.ReferenceEquals(_calendarForm, popup)) { _calendarForm = null; }
                };
                popup.Show();
                popup.Activate();
            }
            catch { _calendarForm = null; }
        }

        private void OpenCalendarFromControlCenter()
        {
            CloseControlCenter();
            if (_calendarForm != null) { return; }
            CloseOpenMenu();
            try
            {
                CalendarPopup popup = new CalendarPopup(GetScale(), _monitor, _height);
                _calendarForm = popup;
                popup.FormClosed += delegate
                {
                    if (object.ReferenceEquals(_calendarForm, popup)) { _calendarForm = null; }
                };
                popup.Show();
                popup.Activate();
            }
            catch { _calendarForm = null; }
        }

        private void ToggleControlCenter()
        {
            if (_controlCenterForm != null)
            {
                CloseControlCenter();
                return;
            }
            CloseCalendar();
            CloseOpenMenu();
            try
            {
                ControlCenterPopup popup = new ControlCenterPopup(GetScale(), _monitor, _height, delegate { OpenCalendarFromControlCenter(); });
                _controlCenterForm = popup;
                popup.FormClosed += delegate
                {
                    if (object.ReferenceEquals(_controlCenterForm, popup)) { _controlCenterForm = null; }
                };
                popup.Show();
                popup.Activate();
            }
            catch { _controlCenterForm = null; }
        }

        private class BarVeilForm : Form
        {
            public BarVeilForm()
            {
                FormBorderStyle = FormBorderStyle.None;
                StartPosition = FormStartPosition.Manual;
                ShowInTaskbar = false;
                TopMost = true;
                AutoScaleMode = AutoScaleMode.None;
                BackColor = Color.White;
                Opacity = 0.01;
            }

            protected override bool ShowWithoutActivation { get { return true; } }

            protected override CreateParams CreateParams
            {
                get
                {
                    CreateParams parameters = base.CreateParams;
                    parameters.ExStyle |= 0x00000080;
                    parameters.ExStyle |= 0x08000000;
                    parameters.ExStyle |= 0x00000020;
                    return parameters;
                }
            }
        }

        private class BarHitForm : Form
        {
            private readonly BarForm _bar;

            public BarHitForm(BarForm bar)
            {
                _bar = bar;
                FormBorderStyle = FormBorderStyle.None;
                StartPosition = FormStartPosition.Manual;
                ShowInTaskbar = false;
                TopMost = true;
                AutoScaleMode = AutoScaleMode.None;
                BackColor = Color.Black;
                Opacity = 0.01;
            }

            protected override bool ShowWithoutActivation { get { return true; } }

            protected override CreateParams CreateParams
            {
                get
                {
                    CreateParams parameters = base.CreateParams;
                    parameters.ExStyle |= 0x00000080;
                    parameters.ExStyle |= 0x08000000;
                    return parameters;
                }
            }

            protected override void WndProc(ref Message message)
            {
                if (message.Msg == 0x0021)
                {
                    message.Result = new IntPtr(3);
                    return;
                }
                base.WndProc(ref message);
            }

            protected override void OnMouseMove(MouseEventArgs e)
            {
                base.OnMouseMove(e);
                _bar.HandlePointerMove(e.Location);
                Cursor = _bar.IsPointerInteractive(e.Location) ? Cursors.Hand : Cursors.Default;
            }

            protected override void OnMouseLeave(EventArgs e)
            {
                base.OnMouseLeave(e);
                _bar.HandlePointerLeave();
                Cursor = Cursors.Default;
            }

            protected override void OnMouseUp(MouseEventArgs e)
            {
                base.OnMouseUp(e);
                if (e.Button == MouseButtons.Left) { _bar.HandlePointerUp(e.Location); }
            }
        }

        private class MenuHit
        {
            public string Key;
            public Rectangle Rect;
        }

        private class RightItem
        {
            public int Kind;
            public string Text;
            public float Width;
            public Color Color;
            public bool Glyph;
            public int BatteryLevel;
            public bool Charging;
            public RectangleF Rect;
        }
    }

}
