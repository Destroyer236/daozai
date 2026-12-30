using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.Management;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

internal static class PopupDraw
{
    public static GraphicsPath RoundedRect(RectangleF rect, float radius)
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
}

internal class TopBarPopupForm : Form
{
    protected bool Ready;
    private System.Windows.Forms.Timer _animationTimer;
    private DateTime _animationStart;
    private Point _finalLocation;
    private float _finalOpacity = 1f;
    private bool _animationEnabled = true;

    [DllImport("dwmapi.dll")] private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);

    public TopBarPopupForm()
    {
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        ShowInTaskbar = false;
        TopMost = true;
        AutoScaleMode = AutoScaleMode.None;
        DoubleBuffered = true;
        KeyPreview = true;
        BackColor = Color.FromArgb(30, 32, 36);
        SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer, true);
    }

    protected override CreateParams CreateParams
    {
        get
        {
            CreateParams parameters = base.CreateParams;
            parameters.ExStyle |= 0x00000080;
            parameters.ClassStyle |= 0x00020000;
            return parameters;
        }
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        try
        {
            int preference = 2;
            DwmSetWindowAttribute(Handle, 33, ref preference, sizeof(int));
        }
        catch { }
    }

    protected override void OnShown(EventArgs e)
    {
        base.OnShown(e);
        Ready = true;
        Activate();
        Invalidate();
        StartPopupAnimation();
    }

    protected void SetFinalOpacity(float opacity)
    {
        _finalOpacity = Math.Max(0.01f, Math.Min(1f, opacity));
    }

    private void StartPopupAnimation()
    {
        if (!_animationEnabled)
        {
            Opacity = _finalOpacity;
            return;
        }
        _finalLocation = Location;
        _animationStart = DateTime.UtcNow;
        Opacity = 0.01;
        Location = new Point(_finalLocation.X, _finalLocation.Y - 4);
        _animationTimer = new System.Windows.Forms.Timer();
        _animationTimer.Interval = 15;
        _animationTimer.Tick += delegate { AnimatePopup(); };
        _animationTimer.Start();
    }

    private void AnimatePopup()
    {
        double elapsed = (DateTime.UtcNow - _animationStart).TotalMilliseconds;
        double t = Math.Min(1.0, elapsed / 120.0);
        double eased = 1.0 - Math.Pow(1.0 - t, 3.0);
        try
        {
            Opacity = Math.Max(0.01, _finalOpacity * eased);
            Location = new Point(_finalLocation.X, _finalLocation.Y - (int)Math.Round(4.0 * (1.0 - eased)));
        }
        catch { }
        if (t >= 1.0)
        {
            try { _animationTimer.Stop(); _animationTimer.Dispose(); } catch { }
            _animationTimer = null;
            try { Opacity = _finalOpacity; Location = _finalLocation; } catch { }
            Invalidate();
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            try { if (_animationTimer != null) { _animationTimer.Stop(); _animationTimer.Dispose(); _animationTimer = null; } } catch { }
        }
        base.Dispose(disposing);
    }

    protected override void OnDeactivate(EventArgs e)
    {
        base.OnDeactivate(e);
        if (!Ready || IsDisposed) { return; }
        try
        {
            BeginInvoke(new MethodInvoker(delegate
            {
                if (!IsDisposed) { Close(); }
            }));
        }
        catch { }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.KeyCode == Keys.Escape) { Close(); }
    }
}

internal class MenuEntry
{
    public string Text = "";
    public string Shortcut = "";
    public bool Enabled = true;
    public bool IsSeparator;
    public Action Action;
}

internal class MenuPopupForm : TopBarPopupForm
{
    private readonly List<MenuEntry> _entries;
    private readonly float _scale;
    private readonly Font _font;
    private readonly Font _shortcutFont;
    private readonly List<MenuRow> _rows = new List<MenuRow>();
    private readonly float _padX;
    private readonly float _padY;
    private Bitmap _backdrop;
    private int _hoverIndex = -1;

    private float P(float value) { return value * _scale; }

    public MenuPopupForm(List<MenuEntry> entries, float scale, float textPixelSize, Rectangle monitor, Point anchor)
    {
        _entries = entries == null ? new List<MenuEntry>() : entries;
        _scale = scale;
        textPixelSize = Math.Max(9f, textPixelSize);
        _font = new Font("Microsoft YaHei UI", textPixelSize, FontStyle.Bold, GraphicsUnit.Pixel);
        _shortcutFont = new Font("Microsoft YaHei UI", Math.Max(8f, textPixelSize * 0.82f), FontStyle.Regular, GraphicsUnit.Pixel);
        _padX = P(16f);
        _padY = P(8f);
        float rowHeight = Math.Max(textPixelSize + P(18f), P(28f));
        float sepHeight = P(10f);
        float shortcutGap = P(28f);
        float minWidth = P(240f);
        float maxContent = 0f;
        using (Bitmap measureBitmap = new Bitmap(1, 1))
        using (Graphics measure = Graphics.FromImage(measureBitmap))
        using (StringFormat format = new StringFormat(StringFormat.GenericTypographic))
        {
            format.FormatFlags |= StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces;
            foreach (MenuEntry entry in _entries)
            {
                if (entry.IsSeparator) { continue; }
                float textWidth = measure.MeasureString(entry.Text, _font, 10000, format).Width;
                if (!string.IsNullOrEmpty(entry.Shortcut))
                {
                    float shortcutWidth = measure.MeasureString(entry.Shortcut, _shortcutFont, 10000, format).Width;
                    textWidth += shortcutGap + shortcutWidth;
                }
                if (textWidth > maxContent) { maxContent = textWidth; }
            }
        }
        int width = (int)Math.Round(Math.Max(minWidth, maxContent + _padX * 2f));
        float totalHeight = _padY * 2f;
        foreach (MenuEntry entry in _entries) { totalHeight += entry.IsSeparator ? sepHeight : rowHeight; }
        int height = (int)Math.Round(totalHeight);
        int x = anchor.X;
        int y = anchor.Y;
        int margin = (int)Math.Round(P(8f));
        if (x + width > monitor.Right - margin) { x = monitor.Right - width - margin; }
        if (x < monitor.Left + margin) { x = monitor.Left + margin; }
        if (y + height > monitor.Bottom - margin) { y = monitor.Bottom - height - margin; }
        if (y < monitor.Top + margin) { y = monitor.Top + margin; }
        Bounds = new Rectangle(x, y, width, height);
        float cursor = _padY;
        foreach (MenuEntry entry in _entries)
        {
            float itemHeight = entry.IsSeparator ? sepHeight : rowHeight;
            MenuRow row = new MenuRow();
            row.Entry = entry;
            row.Rect = new RectangleF(0, cursor, width, itemHeight);
            row.IsSeparator = entry.IsSeparator;
            _rows.Add(row);
            cursor += itemHeight;
        }
        CaptureBackdrop();
    }

    private void CaptureBackdrop()
    {
        try
        {
            using (Bitmap raw = new Bitmap(Width, Height))
            {
                using (Graphics graphics = Graphics.FromImage(raw))
                {
                    graphics.CopyFromScreen(Left, Top, 0, 0, Size);
                }
                int divisor = Math.Max(6, (int)Math.Round(14f * _scale));
                int smallWidth = Math.Max(1, Width / divisor);
                int smallHeight = Math.Max(1, Height / divisor);
                using (Bitmap small = new Bitmap(raw, smallWidth, smallHeight))
                {
                    _backdrop = new Bitmap(Width, Height);
                    using (Graphics graphics = Graphics.FromImage(_backdrop))
                    {
                        graphics.InterpolationMode = InterpolationMode.HighQualityBilinear;
                        graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
                        graphics.DrawImage(small, new Rectangle(0, 0, Width, Height));
                        using (SolidBrush tint = new SolidBrush(Color.FromArgb(185, 23, 25, 29)))
                        {
                            graphics.FillRectangle(tint, 0, 0, Width, Height);
                        }
                    }
                }
            }
        }
        catch
        {
            _backdrop = new Bitmap(Width, Height);
            using (Graphics graphics = Graphics.FromImage(_backdrop))
            using (LinearGradientBrush brush = new LinearGradientBrush(new Rectangle(0, 0, Width, Height), Color.FromArgb(36, 39, 44), Color.FromArgb(23, 25, 29), LinearGradientMode.Vertical))
            {
                graphics.FillRectangle(brush, 0, 0, Width, Height);
            }
        }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics graphics = e.Graphics;
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
        graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        if (_backdrop != null)
        {
            graphics.DrawImageUnscaled(_backdrop, 0, 0);
        }
        else
        {
            graphics.Clear(Color.FromArgb(28, 30, 34));
        }
        using (StringFormat leftFormat = new StringFormat(StringFormat.GenericTypographic))
        using (StringFormat rightFormat = new StringFormat(StringFormat.GenericTypographic))
        using (SolidBrush hoverBrush = new SolidBrush(Color.FromArgb(255, 10, 132, 255)))
        using (SolidBrush separatorBrush = new SolidBrush(Color.FromArgb(56, 255, 255, 255)))
        {
            leftFormat.FormatFlags |= StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces;
            leftFormat.LineAlignment = StringAlignment.Center;
            leftFormat.Alignment = StringAlignment.Near;
            rightFormat.FormatFlags |= StringFormatFlags.NoWrap | StringFormatFlags.MeasureTrailingSpaces;
            rightFormat.LineAlignment = StringAlignment.Center;
            rightFormat.Alignment = StringAlignment.Far;
            for (int i = 0; i < _rows.Count; i++)
            {
                MenuRow row = _rows[i];
                if (row.IsSeparator)
                {
                    float lineY = row.Rect.Top + row.Rect.Height / 2f;
                    graphics.FillRectangle(separatorBrush, P(16f), lineY, Width - P(32f), Math.Max(1f, P(0.8f)));
                    continue;
                }
                bool hover = i == _hoverIndex && row.Entry.Enabled;
                if (hover)
                {
                    RectangleF hoverRect = new RectangleF(P(8f), row.Rect.Top + P(2f), Width - P(16f), row.Rect.Height - P(4f));
                    using (GraphicsPath hoverPath = PopupDraw.RoundedRect(hoverRect, P(9f)))
                    {
                        graphics.FillPath(hoverBrush, hoverPath);
                    }
                }
                Color textColor = !row.Entry.Enabled
                    ? Color.FromArgb(140, 144, 151)
                    : (hover ? Color.White : Color.FromArgb(244, 245, 247));
                Color shortcutColor = !row.Entry.Enabled
                    ? Color.FromArgb(126, 130, 137)
                    : (hover ? Color.FromArgb(240, 246, 255) : Color.FromArgb(178, 184, 192));
                using (SolidBrush textBrush = new SolidBrush(textColor))
                {
                    graphics.DrawString(row.Entry.Text, _font, textBrush, new RectangleF(_padX, row.Rect.Top, Width - _padX * 2f, row.Rect.Height), leftFormat);
                }
                if (!string.IsNullOrEmpty(row.Entry.Shortcut))
                {
                    using (SolidBrush shortcutBrush = new SolidBrush(shortcutColor))
                    {
                        graphics.DrawString(row.Entry.Shortcut, _shortcutFont, shortcutBrush, new RectangleF(_padX, row.Rect.Top, Width - _padX * 2f, row.Rect.Height), rightFormat);
                    }
                }
            }
        }
    }

    private int HitRow(int x, int y)
    {
        PointF point = new PointF(x, y);
        for (int i = 0; i < _rows.Count; i++)
        {
            MenuRow row = _rows[i];
            if (!row.IsSeparator && row.Entry.Enabled && row.Rect.Contains(point)) { return i; }
        }
        return -1;
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        int index = HitRow(e.X, e.Y);
        if (index != _hoverIndex)
        {
            _hoverIndex = index;
            Cursor = index >= 0 ? Cursors.Hand : Cursors.Default;
            Invalidate();
        }
        else
        {
            Cursor = index >= 0 ? Cursors.Hand : Cursors.Default;
        }
    }

    protected override void OnMouseLeave(EventArgs e)
    {
        base.OnMouseLeave(e);
        if (_hoverIndex != -1)
        {
            _hoverIndex = -1;
            Cursor = Cursors.Default;
            Invalidate();
        }
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        if (e.Button != MouseButtons.Left) { return; }
        int index = HitRow(e.X, e.Y);
        if (index < 0) { return; }
        Action action = _rows[index].Entry.Action;
        Close();
        if (action != null)
        {
            try { action(); } catch { }
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            try { _font.Dispose(); } catch { }
            try { _shortcutFont.Dispose(); } catch { }
            try { if (_backdrop != null) { _backdrop.Dispose(); _backdrop = null; } } catch { }
        }
        base.Dispose(disposing);
    }

    private class MenuRow
    {
        public MenuEntry Entry;
        public RectangleF Rect;
        public bool IsSeparator;
    }
}

internal class CalendarPopup : TopBarPopupForm
{
    private readonly float _scale;
    private DateTime _month;
    private DateTime _selected;
    private DateTime _today;
    private readonly List<CalendarCell> _cells = new List<CalendarCell>();
    private RectangleF _prevRect;
    private RectangleF _nextRect;
    private RectangleF _todayRect;

    private float P(float value) { return value * _scale; }

    public CalendarPopup(float scale, Rectangle monitor, int barHeight)
    {
        _scale = scale;
        _today = DateTime.Today;
        _selected = _today;
        _month = new DateTime(_today.Year, _today.Month, 1);
        Text = "Calendar";
        int width = (int)Math.Round(P(340f));
        int height = (int)Math.Round(P(370f));
        int margin = (int)Math.Round(P(14f));
        int x = monitor.Right - width - margin;
        int y = monitor.Top + barHeight + (int)Math.Round(P(8f));
        x = Math.Max(monitor.Left + (int)Math.Round(P(4f)), x);
        if (x + width > monitor.Right) { x = Math.Max(monitor.Left, monitor.Right - width); }
        if (y + height > monitor.Bottom) { y = Math.Max(monitor.Top, monitor.Bottom - height); }
        Bounds = new Rectangle(x, y, width, height);
    }

    private void BuildLayout()
    {
        _prevRect = new RectangleF(P(10f), P(12f), P(34f), P(34f));
        _nextRect = new RectangleF(Width - P(44f), P(12f), P(34f), P(34f));
        _todayRect = new RectangleF((Width - P(90f)) / 2f, Height - P(36f), P(90f), P(27f));
        _cells.Clear();
        float gridTop = P(84f);
        float gridBottom = Height - P(42f);
        float cellWidth = (Width - P(32f)) / 7f;
        float cellHeight = (gridBottom - gridTop) / 6f;
        DateTime first = new DateTime(_month.Year, _month.Month, 1);
        int offset = ((int)first.DayOfWeek + 6) % 7;
        DateTime start = first.AddDays(-offset);
        for (int i = 0; i < 42; i++)
        {
            int row = i / 7;
            int col = i % 7;
            CalendarCell cell = new CalendarCell();
            cell.Date = start.AddDays(i);
            cell.Rect = new RectangleF(P(16f) + col * cellWidth, gridTop + row * cellHeight, cellWidth, cellHeight);
            _cells.Add(cell);
        }
    }

    private void DrawCentered(Graphics graphics, string text, Font font, Color color, RectangleF rect)
    {
        using (StringFormat format = new StringFormat())
        using (SolidBrush brush = new SolidBrush(color))
        {
            format.Alignment = StringAlignment.Center;
            format.LineAlignment = StringAlignment.Center;
            graphics.DrawString(text, font, brush, rect, format);
        }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics graphics = e.Graphics;
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
        graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        graphics.Clear(Color.FromArgb(30, 32, 36));
        BuildLayout();
        Color primary = Color.FromArgb(243, 244, 246);
        Color secondary = Color.FromArgb(138, 145, 154);
        Color accent = Color.FromArgb(59, 130, 246);

        using (Font titleFont = new Font("Microsoft YaHei UI", Math.Max(10f, P(18f)), FontStyle.Bold, GraphicsUnit.Pixel))
        using (Font weekdayFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(11.5f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font dayFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(12.5f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font todayFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(12f)), FontStyle.Bold, GraphicsUnit.Pixel))
        using (SolidBrush primaryBrush = new SolidBrush(primary))
        using (SolidBrush secondaryBrush = new SolidBrush(secondary))
        using (SolidBrush accentBrush = new SolidBrush(accent))
        using (Pen arrowPen = new Pen(primary, Math.Max(1.4f, P(1.7f))))
        {
            arrowPen.StartCap = LineCap.Round;
            arrowPen.EndCap = LineCap.Round;
            string title = _month.Year + "\u5e74" + _month.Month + "\u6708";
            DrawCentered(graphics, title, titleFont, primary, new RectangleF(P(44f), P(8f), Width - P(88f), P(42f)));
            float leftX = _prevRect.X + P(20f);
            float rightX = _nextRect.X + P(14f);
            float arrowY = P(29f);
            graphics.DrawLines(arrowPen, new PointF[] { new PointF(leftX, arrowY - P(6f)), new PointF(leftX - P(6f), arrowY), new PointF(leftX, arrowY + P(6f)) });
            graphics.DrawLines(arrowPen, new PointF[] { new PointF(rightX, arrowY - P(6f)), new PointF(rightX + P(6f), arrowY), new PointF(rightX, arrowY + P(6f)) });

            string[] weekdays = { "\u4e00", "\u4e8c", "\u4e09", "\u56db", "\u4e94", "\u516d", "\u65e5" };
            float cellWidth = (Width - P(32f)) / 7f;
            for (int i = 0; i < 7; i++)
            {
                RectangleF rect = new RectangleF(P(16f) + i * cellWidth, P(54f), cellWidth, P(28f));
                DrawCentered(graphics, weekdays[i], weekdayFont, secondary, rect);
            }
            using (SolidBrush darkBrush = new SolidBrush(Color.FromArgb(22, 24, 28)))
            {
                foreach (CalendarCell cell in _cells)
                {
                    float diameter = Math.Min(cell.Rect.Width, cell.Rect.Height) * 0.72f;
                    RectangleF circle = new RectangleF(
                        cell.Rect.X + (cell.Rect.Width - diameter) / 2f,
                        cell.Rect.Y + (cell.Rect.Height - diameter) / 2f,
                        diameter, diameter);
                    bool inMonth = cell.Date.Month == _month.Month && cell.Date.Year == _month.Year;
                    bool today = cell.Date.Date == _today.Date;
                    bool selected = cell.Date.Date == _selected.Date;
                    if (today)
                    {
                        graphics.FillEllipse(accentBrush, circle);
                    }
                    else if (selected)
                    {
                        using (Pen outline = new Pen(accent, Math.Max(1f, P(1.4f))))
                        {
                            graphics.DrawEllipse(outline, circle);
                        }
                    }
                    Color color = today ? Color.White : (inMonth ? primary : secondary);
                    if (!today && selected) { color = accent; }
                    DrawCentered(graphics, cell.Date.Day.ToString(), dayFont, color, cell.Rect);
                }
            }
            using (GraphicsPath todayPath = PopupDraw.RoundedRect(_todayRect, _todayRect.Height / 2f))
            {
                using (SolidBrush fill = new SolidBrush(Color.FromArgb(45, 48, 54)))
                {
                    graphics.FillPath(fill, todayPath);
                }
            }
            DrawCentered(graphics, "\u4eca\u5929", todayFont, accent, _todayRect);
        }
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        if (e.Button != MouseButtons.Left) { return; }
        BuildLayout();
        PointF point = new PointF(e.X, e.Y);
        if (_prevRect.Contains(point))
        {
            _month = _month.AddMonths(-1);
            Invalidate();
            return;
        }
        if (_nextRect.Contains(point))
        {
            _month = _month.AddMonths(1);
            Invalidate();
            return;
        }
        if (_todayRect.Contains(point))
        {
            _today = DateTime.Today;
            _selected = _today;
            _month = new DateTime(_today.Year, _today.Month, 1);
            Invalidate();
            return;
        }
        foreach (CalendarCell cell in _cells)
        {
            if (cell.Rect.Contains(point))
            {
                _selected = cell.Date;
                if (cell.Date.Month != _month.Month || cell.Date.Year != _month.Year)
                {
                    _month = new DateTime(cell.Date.Year, cell.Date.Month, 1);
                }
                Invalidate();
                return;
            }
        }
    }

    private class CalendarCell
    {
        public DateTime Date;
        public RectangleF Rect;
    }
}

internal class ControlCenterPopup : TopBarPopupForm
{
    private readonly float _scale;
    private readonly Action _openCalendar;
    private readonly List<ControlHit> _hits = new List<ControlHit>();
    private readonly System.Windows.Forms.Timer _refreshTimer;
    private RectangleF _brightnessTrack;
    private RectangleF _volumeTrack;
    private float _volume;
    private float _brightness;
    private bool _volumeAvailable;
    private bool _brightnessAvailable;
    private bool _dark;
    private bool _musicPlaying;
    private int _drag;

    private float P(float value) { return value * _scale; }

    public ControlCenterPopup(float scale, Rectangle monitor, int barHeight, Action openCalendar)
    {
        _scale = scale;
        _openCalendar = openCalendar;
        _dark = IsSystemDark();
        Text = "ControlCenter";
        int width = (int)Math.Round(P(340f));
        int height = (int)Math.Round(P(450f));
        int margin = (int)Math.Round(P(12f));
        int x = monitor.Right - width - margin;
        int y = monitor.Top + barHeight + (int)Math.Round(P(8f));
        x = Math.Max(monitor.Left + (int)Math.Round(P(4f)), x);
        if (x + width > monitor.Right) { x = Math.Max(monitor.Left, monitor.Right - width); }
        if (y + height > monitor.Bottom) { y = Math.Max(monitor.Top, monitor.Bottom - height); }
        Bounds = new Rectangle(x, y, width, height);
        _refreshTimer = new System.Windows.Forms.Timer();
        _refreshTimer.Interval = 350;
        _refreshTimer.Tick += delegate { Invalidate(); };
    }

    protected override void OnShown(EventArgs e)
    {
        base.OnShown(e);
        LoadVolume();
        _refreshTimer.Start();
        Thread brightnessThread = new Thread(delegate()
        {
            int value;
            bool available = Brightness.TryGet(out value);
            try
            {
                BeginInvoke(new MethodInvoker(delegate
                {
                    _brightnessAvailable = available;
                    if (available) { _brightness = value / 100f; }
                    Invalidate();
                }));
            }
            catch { }
        });
        brightnessThread.IsBackground = true;
        brightnessThread.Start();
        Invalidate();
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            try { _refreshTimer.Stop(); _refreshTimer.Dispose(); } catch { }
        }
        base.Dispose(disposing);
    }

    private void LoadVolume()
    {
        float value;
        _volumeAvailable = AudioVolume.TryGet(out value);
        if (_volumeAvailable) { _volume = value; }
    }

    private void AddHit(string action, RectangleF rect)
    {
        ControlHit hit = new ControlHit();
        hit.Action = action;
        hit.Rect = rect;
        _hits.Add(hit);
    }

    private void FillPanel(Graphics graphics, RectangleF rect, Color color)
    {
        using (GraphicsPath path = PopupDraw.RoundedRect(rect, P(16f)))
        using (SolidBrush brush = new SolidBrush(color))
        {
            graphics.FillPath(brush, path);
        }
    }

    private void DrawCentered(Graphics graphics, string text, Font font, Color color, RectangleF rect)
    {
        using (StringFormat format = new StringFormat())
        using (SolidBrush brush = new SolidBrush(color))
        {
            format.Alignment = StringAlignment.Center;
            format.LineAlignment = StringAlignment.Center;
            graphics.DrawString(text, font, brush, rect, format);
        }
    }

    private void DrawGlyph(Graphics graphics, string glyph, Font font, Color color, RectangleF rect)
    {
        DrawCentered(graphics, glyph, font, color, rect);
    }

    private void DrawCircularGlyph(Graphics graphics, float cx, float cy, float radius, Color background, string glyph, Font font)
    {
        using (SolidBrush fill = new SolidBrush(background))
        {
            graphics.FillEllipse(fill, cx - radius, cy - radius, radius * 2f, radius * 2f);
        }
        DrawGlyph(graphics, glyph, font, Color.FromArgb(250, 250, 250), new RectangleF(cx - radius, cy - radius, radius * 2f, radius * 2f));
    }

    private void DrawDarkGlyph(Graphics graphics, float cx, float cy, float radius, Color background)
    {
        using (SolidBrush fill = new SolidBrush(background))
        {
            graphics.FillEllipse(fill, cx - radius, cy - radius, radius * 2f, radius * 2f);
        }
        float r = radius * 0.42f;
        using (SolidBrush white = new SolidBrush(Color.FromArgb(250, 250, 250)))
        {
            graphics.FillPie(white, cx - r, cy - r, r * 2f, r * 2f, 90f, 180f);
        }
        using (Pen pen = new Pen(Color.FromArgb(250, 250, 250), Math.Max(1f, P(1.4f))))
        {
            graphics.DrawEllipse(pen, cx - r, cy - r, r * 2f, r * 2f);
        }
    }

    private void DrawPrevNextButton(Graphics graphics, float cx, float cy, bool forward, Color background)
    {
        float radius = P(17f);
        using (SolidBrush fill = new SolidBrush(background))
        {
            graphics.FillEllipse(fill, cx - radius, cy - radius, radius * 2f, radius * 2f);
        }
        float triangle = P(5f);
        PointF[] points;
        if (forward)
        {
            points = new PointF[] { new PointF(cx - triangle * 0.55f, cy - triangle), new PointF(cx + triangle * 0.8f, cy), new PointF(cx - triangle * 0.55f, cy + triangle) };
        }
        else
        {
            points = new PointF[] { new PointF(cx + triangle * 0.55f, cy - triangle), new PointF(cx - triangle * 0.8f, cy), new PointF(cx + triangle * 0.55f, cy + triangle) };
        }
        using (SolidBrush icon = new SolidBrush(Color.FromArgb(240, 242, 245)))
        {
            graphics.FillPolygon(icon, points);
        }
    }

    private void DrawPlayButton(Graphics graphics, float cx, float cy, Color background)
    {
        float radius = P(17f);
        using (SolidBrush fill = new SolidBrush(background))
        {
            graphics.FillEllipse(fill, cx - radius, cy - radius, radius * 2f, radius * 2f);
        }
        using (SolidBrush icon = new SolidBrush(Color.FromArgb(250, 250, 250)))
        {
            if (_musicPlaying)
            {
                float barWidth = P(4f);
                float barHeight = P(13f);
                graphics.FillRectangle(icon, cx - P(6f), cy - barHeight / 2f, barWidth, barHeight);
                graphics.FillRectangle(icon, cx + P(2f), cy - barHeight / 2f, barWidth, barHeight);
            }
            else
            {
                float t = P(5.5f);
                graphics.FillPolygon(icon, new PointF[] { new PointF(cx - t * 0.65f, cy - t), new PointF(cx + t * 0.9f, cy), new PointF(cx - t * 0.65f, cy + t) });
            }
        }
    }

    private void DrawQuickButton(Graphics graphics, int index, string label, string glyph, bool active, bool available, Font glyphFont, Font labelFont)
    {
        float cx = P(53f + index * 78f);
        float cy = P(62f);
        float radius = P(22f);
        Color background = (active && available) ? Color.FromArgb(59, 130, 246) : Color.FromArgb(74, 78, 84);
        if (index == 0)
        {
            using (SolidBrush fill = new SolidBrush(background))
            {
                graphics.FillEllipse(fill, cx - radius, cy - radius, radius * 2f, radius * 2f);
            }
            TopBarWindow.DrawWifiIcon(graphics, cx, cy, radius * 1.05f, Color.FromArgb(250, 250, 250), Math.Max(1.4f, P(2f)));
        }
        else if (index == 3)
        {
            DrawDarkGlyph(graphics, cx, cy, radius, background);
        }
        else
        {
            DrawCircularGlyph(graphics, cx, cy, radius, background, glyph, glyphFont);
        }
        DrawCentered(graphics, label, labelFont, Color.FromArgb(226, 230, 234), new RectangleF(P(14f + index * 78f), P(88f), P(78f), P(32f)));
        AddHit(index == 0 ? "wifi" : (index == 1 ? "bluetooth" : (index == 2 ? "focus" : "dark")),
            new RectangleF(cx - radius - P(4f), cy - radius - P(4f), radius * 2f + P(8f), radius * 2f + P(8f)));
    }

    private void DrawSun(Graphics graphics, float cx, float cy, float r, Color color)
    {
        using (Pen pen = new Pen(color, Math.Max(1.2f, P(1.6f))))
        using (SolidBrush brush = new SolidBrush(color))
        {
            graphics.FillEllipse(brush, cx - r * 0.48f, cy - r * 0.48f, r * 0.96f, r * 0.96f);
            pen.StartCap = LineCap.Round;
            pen.EndCap = LineCap.Round;
            for (int i = 0; i < 8; i++)
            {
                double angle = i * Math.PI / 4.0;
                float x1 = cx + (float)Math.Cos(angle) * r * 0.78f;
                float y1 = cy + (float)Math.Sin(angle) * r * 0.78f;
                float x2 = cx + (float)Math.Cos(angle) * r * 1.08f;
                float y2 = cy + (float)Math.Sin(angle) * r * 1.08f;
                graphics.DrawLine(pen, x1, y1, x2, y2);
            }
        }
    }

    private void DrawSpeaker(Graphics graphics, float cx, float cy, float r, Color color)
    {
        using (SolidBrush brush = new SolidBrush(color))
        using (Pen pen = new Pen(color, Math.Max(1.2f, P(1.5f))))
        {
            PointF[] body = new PointF[]
            {
                new PointF(cx - r * 0.9f, cy - r * 0.3f),
                new PointF(cx - r * 0.45f, cy - r * 0.3f),
                new PointF(cx, cy - r * 0.75f),
                new PointF(cx, cy + r * 0.75f),
                new PointF(cx - r * 0.45f, cy + r * 0.3f),
                new PointF(cx - r * 0.9f, cy + r * 0.3f)
            };
            graphics.FillPolygon(brush, body);
            graphics.DrawArc(pen, cx - r * 0.1f, cy - r * 0.55f, r * 0.8f, r * 1.1f, -55f, 110f);
            if (r > 0) { }
        }
    }

    private void DrawSlider(Graphics graphics, RectangleF panel, string title, bool available, float value, bool brightness)
    {
        Color primary = Color.FromArgb(225, 230, 235);
        Color secondary = Color.FromArgb(132, 139, 148);
        Color accent = Color.FromArgb(59, 130, 246);
        using (Font titleFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(13f)), FontStyle.Bold, GraphicsUnit.Pixel))
        using (Font smallFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(11f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (SolidBrush primaryBrush = new SolidBrush(primary))
        using (SolidBrush secondaryBrush = new SolidBrush(secondary))
        {
            graphics.DrawString(title, titleFont, primaryBrush, new PointF(panel.Left + P(13f), panel.Top + P(9f)));
            float iconCx = panel.Left + P(24f);
            float iconCy = panel.Top + P(52f);
            Color iconColor = available ? primary : secondary;
            if (brightness) { DrawSun(graphics, iconCx, iconCy, P(8f), iconColor); }
            else { DrawSpeaker(graphics, iconCx, iconCy, P(8f), iconColor); }

            RectangleF hit = new RectangleF(panel.Left + P(43f), panel.Top + P(34f), panel.Width - P(56f), P(38f));
            if (brightness) { _brightnessTrack = hit; }
            else { _volumeTrack = hit; }
            if (!available)
            {
                DrawCentered(graphics, "\u4e0d\u53ef\u7528", smallFont, secondary, new RectangleF(hit.X, hit.Y, hit.Width, hit.Height));
                return;
            }
            float trackY = panel.Top + P(52f);
            float trackLeft = hit.X;
            float trackWidth = hit.Width;
            RectangleF background = new RectangleF(trackLeft, trackY - P(2f), trackWidth, P(4f));
            using (SolidBrush trackBrush = new SolidBrush(Color.FromArgb(85, 90, 98)))
            using (GraphicsPath trackPath = PopupDraw.RoundedRect(background, P(2f)))
            {
                graphics.FillPath(trackBrush, trackPath);
            }
            float clamped = Math.Max(0f, Math.Min(1f, value));
            RectangleF filled = new RectangleF(trackLeft, trackY - P(2f), Math.Max(P(2f), trackWidth * clamped), P(4f));
            using (SolidBrush accentBrush = new SolidBrush(accent))
            using (GraphicsPath filledPath = PopupDraw.RoundedRect(filled, P(2f)))
            {
                graphics.FillPath(accentBrush, filledPath);
            }
            float knobX = trackLeft + trackWidth * clamped;
            float knobR = P(6.5f);
            using (SolidBrush knobBrush = new SolidBrush(Color.FromArgb(246, 247, 249)))
            {
                graphics.FillEllipse(knobBrush, knobX - knobR, trackY - knobR, knobR * 2f, knobR * 2f);
            }
        }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        Graphics graphics = e.Graphics;
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
        graphics.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        graphics.Clear(Color.FromArgb(30, 32, 36));
        _hits.Clear();
        Color panelColor = Color.FromArgb(43, 45, 50);
        Color accent = Color.FromArgb(59, 130, 246);
        Color primary = Color.FromArgb(225, 230, 235);
        Color secondary = Color.FromArgb(135, 142, 151);
        FillPanel(graphics, new RectangleF(P(14f), P(14f), P(312f), P(138f)), panelColor);
        FillPanel(graphics, new RectangleF(P(14f), P(162f), P(312f), P(94f)), panelColor);
        FillPanel(graphics, new RectangleF(P(14f), P(266f), P(151f), P(82f)), panelColor);
        FillPanel(graphics, new RectangleF(P(175f), P(266f), P(151f), P(82f)), panelColor);

        using (Font glyphFont = new Font("Segoe MDL2 Assets", Math.Max(10f, P(22f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font smallGlyphFont = new Font("Segoe MDL2 Assets", Math.Max(9f, P(19f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font labelFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(12.5f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font titleFont = new Font("Microsoft YaHei UI", Math.Max(9f, P(15f)), FontStyle.Bold, GraphicsUnit.Pixel))
        using (Font subtitleFont = new Font("Microsoft YaHei UI", Math.Max(8f, P(11f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font shortcutFont = new Font("Segoe MDL2 Assets", Math.Max(10f, P(18f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (Font musicFont = new Font("Segoe UI Symbol", Math.Max(14f, P(31f)), FontStyle.Regular, GraphicsUnit.Pixel))
        using (SolidBrush primaryBrush = new SolidBrush(primary))
        using (SolidBrush secondaryBrush = new SolidBrush(secondary))
        {
            DrawQuickButton(graphics, 0, "Wi-Fi", "\uE701", TopBarWindow.GetWifiOn(), TopBarWindow.GetWifiAvailable(), glyphFont, labelFont);
            DrawQuickButton(graphics, 1, "\u84dd\u7259", "\uE702", TopBarWindow.GetBluetoothOn(), TopBarWindow.GetBluetoothAvailable(), glyphFont, labelFont);
            DrawQuickButton(graphics, 2, "\u4e13\u6ce8", "\uE708", false, true, glyphFont, labelFont);
            DrawQuickButton(graphics, 3, "\u6df1\u8272", "", _dark, true, glyphFont, labelFont);

            RectangleF cover = new RectangleF(P(28f), P(176f), P(66f), P(66f));
            using (GraphicsPath coverPath = PopupDraw.RoundedRect(cover, P(14f)))
            {
                using (LinearGradientBrush coverBrush = new LinearGradientBrush(cover, Color.FromArgb(177, 92, 245), Color.FromArgb(92, 122, 245), 45f))
                {
                    graphics.FillPath(coverBrush, coverPath);
                }
            }
            DrawCentered(graphics, "\u266b", musicFont, Color.FromArgb(250, 250, 250), cover);
            graphics.DrawString("\u97f3\u4e50\u63a7\u5236", titleFont, primaryBrush, new PointF(P(108f), P(175f)));
            graphics.DrawString("\u5a92\u4f53\u952e", subtitleFont, secondaryBrush, new PointF(P(108f), P(202f)));
            float musicCy = P(209f);
            float prevCx = P(216f);
            float playCx = P(258f);
            float nextCx = P(298f);
            DrawPrevNextButton(graphics, prevCx, musicCy, false, Color.FromArgb(72, 76, 83));
            DrawPlayButton(graphics, playCx, musicCy, accent);
            DrawPrevNextButton(graphics, nextCx, musicCy, true, Color.FromArgb(72, 76, 83));
            AddHit("prev", new RectangleF(prevCx - P(18f), musicCy - P(18f), P(36f), P(36f)));
            AddHit("play", new RectangleF(playCx - P(18f), musicCy - P(18f), P(36f), P(36f)));
            AddHit("next", new RectangleF(nextCx - P(18f), musicCy - P(18f), P(36f), P(36f)));

            DrawSlider(graphics, new RectangleF(P(14f), P(266f), P(151f), P(82f)), "\u663e\u793a\u5668", _brightnessAvailable, _brightness, true);
            DrawSlider(graphics, new RectangleF(P(175f), P(266f), P(151f), P(82f)), "\u58f0\u97f3", _volumeAvailable, _volume, false);

            float[] shortcutCx = { P(53f), P(131f), P(209f), P(287f) };
            string[] shortcutGlyphs = { "\uE8EF", "\uE787", "\uE713", "\uE72E" };
            string[] shortcutLabels = { "\u8ba1\u7b97\u5668", "\u65e5\u5386", "\u8bbe\u7f6e", "\u9501\u5b9a" };
            string[] shortcutActions = { "calc", "calendar", "settings", "lock" };
            float shortcutCy = P(392f);
            for (int i = 0; i < shortcutCx.Length; i++)
            {
                using (SolidBrush circleBrush = new SolidBrush(Color.FromArgb(57, 61, 68)))
                {
                    graphics.FillEllipse(circleBrush, shortcutCx[i] - P(21f), shortcutCy - P(21f), P(42f), P(42f));
                }
                DrawGlyph(graphics, shortcutGlyphs[i], shortcutFont, primary, new RectangleF(shortcutCx[i] - P(21f), shortcutCy - P(21f), P(42f), P(42f)));
                DrawCentered(graphics, shortcutLabels[i], labelFont, secondary, new RectangleF(shortcutCx[i] - P(42f), P(418f), P(84f), P(26f)));
                AddHit(shortcutActions[i], new RectangleF(shortcutCx[i] - P(25f), shortcutCy - P(25f), P(50f), P(54f)));
            }
        }
    }

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        if (e.Button != MouseButtons.Left) { return; }
        PointF point = new PointF(e.X, e.Y);
        if (_brightnessAvailable && _brightnessTrack.Contains(point))
        {
            _drag = 1;
            Capture = true;
            SetSliderFromMouse(e.X, true);
            return;
        }
        if (_volumeAvailable && _volumeTrack.Contains(point))
        {
            _drag = 2;
            Capture = true;
            SetSliderFromMouse(e.X, false);
            return;
        }
    }

    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (_drag == 1) { SetSliderFromMouse(e.X, true); }
        else if (_drag == 2) { SetSliderFromMouse(e.X, false); }
    }

    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        if (e.Button != MouseButtons.Left) { return; }
        if (_drag == 1)
        {
            _drag = 0;
            Capture = false;
            if (_brightnessAvailable) { Brightness.TrySet((int)Math.Round(_brightness * 100f)); }
            Invalidate();
            return;
        }
        if (_drag == 2)
        {
            _drag = 0;
            Capture = false;
            if (_volumeAvailable) { AudioVolume.TrySet(_volume); }
            Invalidate();
            return;
        }
        PointF point = new PointF(e.X, e.Y);
        foreach (ControlHit hit in _hits)
        {
            if (hit.Rect.Contains(point))
            {
                ExecuteAction(hit.Action);
                return;
            }
        }
    }

    private void SetSliderFromMouse(int x, bool brightness)
    {
        RectangleF track = brightness ? _brightnessTrack : _volumeTrack;
        float value = track.Width <= 0f ? 0f : (x - track.Left) / track.Width;
        value = Math.Max(0f, Math.Min(1f, value));
        if (brightness) { _brightness = value; }
        else
        {
            _volume = value;
            if (_volumeAvailable) { AudioVolume.TrySet(_volume); }
        }
        Invalidate();
    }

    private void ExecuteAction(string action)
    {
        if (action == "wifi")
        {
            if (TopBarWindow.GetWifiAvailable()) { TopBarWindow.RequestRadioToggle("wifi"); }
            else { OpenSettings("ms-settings:network-wifi"); Close(); }
        }
        else if (action == "bluetooth")
        {
            if (TopBarWindow.GetBluetoothAvailable()) { TopBarWindow.RequestRadioToggle("bluetooth"); }
            else { OpenSettings("ms-settings:bluetooth"); Close(); }
        }
        else if (action == "focus")
        {
            OpenFocusSettings();
            Close();
        }
        else if (action == "dark")
        {
            _dark = !_dark;
            SetSystemDark(_dark);
            Invalidate();
        }
        else if (action == "prev") { SendMediaKey(0xB1); }
        else if (action == "next") { SendMediaKey(0xB0); }
        else if (action == "play")
        {
            SendMediaKey(0xB3);
            _musicPlaying = !_musicPlaying;
            Invalidate();
        }
        else if (action == "calc") { StartProcess("calc.exe"); Close(); }
        else if (action == "calendar")
        {
            if (_openCalendar != null) { _openCalendar(); }
        }
        else if (action == "settings") { OpenSettings("ms-settings:"); Close(); }
        else if (action == "lock") { LockWorkStation(); Close(); }
    }

    private static void StartProcess(string path)
    {
        try { Process.Start(new ProcessStartInfo(path) { UseShellExecute = true }); } catch { }
    }

    private static void OpenSettings(string uri)
    {
        try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); } catch { }
    }

    private static void OpenFocusSettings()
    {
        try { Process.Start(new ProcessStartInfo("ms-settings:quiethours") { UseShellExecute = true }); }
        catch
        {
            try { Process.Start(new ProcessStartInfo("ms-settings:notifications") { UseShellExecute = true }); } catch { }
        }
    }

    [DllImport("user32.dll")] private static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] private static extern bool LockWorkStation();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint message, IntPtr wParam, string lParam, uint flags, uint timeout, out IntPtr result);

    private static void SendMediaKey(byte vk)
    {
        keybd_event(vk, 0, 0, UIntPtr.Zero);
        keybd_event(vk, 0, 2, UIntPtr.Zero);
    }

    private static bool IsSystemDark()
    {
        try
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"))
            {
                if (key == null) { return false; }
                object value = key.GetValue("AppsUseLightTheme");
                if (value == null) { return false; }
                return Convert.ToInt32(value) == 0;
            }
        }
        catch { return false; }
    }

    private static void SetSystemDark(bool dark)
    {
        try
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", true))
            {
                if (key == null) { return; }
                int value = dark ? 0 : 1;
                key.SetValue("AppsUseLightTheme", value, RegistryValueKind.DWord);
                key.SetValue("SystemUsesLightTheme", value, RegistryValueKind.DWord);
            }
            IntPtr result;
            SendMessageTimeout(new IntPtr(0xFFFF), 0x001A, IntPtr.Zero, "ImmersiveColorSet", 0x0002, 1000, out result);
            SendMessageTimeout(new IntPtr(0xFFFF), 0x001A, IntPtr.Zero, "Personalize", 0x0002, 1000, out result);
        }
        catch { }
    }

    private class ControlHit
    {
        public string Action;
        public RectangleF Rect;
    }
}

internal static class Brightness
{
    public static bool TryGet(out int value)
    {
        value = 0;
        try
        {
            using (ManagementObjectSearcher searcher = new ManagementObjectSearcher("root\\WMI", "SELECT CurrentBrightness FROM WmiMonitorBrightness"))
            {
                foreach (ManagementObject item in searcher.Get())
                {
                    object current = item["CurrentBrightness"];
                    if (current != null)
                    {
                        value = Convert.ToInt32(current);
                        return true;
                    }
                }
            }
        }
        catch { }
        return false;
    }

    public static bool TrySet(int value)
    {
        if (value < 0) { value = 0; }
        if (value > 100) { value = 100; }
        try
        {
            using (ManagementObjectSearcher searcher = new ManagementObjectSearcher("root\\WMI", "SELECT * FROM WmiMonitorBrightnessMethods"))
            {
                foreach (ManagementObject item in searcher.Get())
                {
                    item.InvokeMethod("WmiSetBrightness", new object[] { 1, (byte)value });
                    return true;
                }
            }
        }
        catch { }
        return false;
    }
}

[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
internal class MMDeviceEnumeratorComObject { }

[ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
internal interface IMMDeviceEnumerator
{
    [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IntPtr devices);
    [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice endpoint);
    [PreserveSig] int GetDevice(string id, out IMMDevice device);
    [PreserveSig] int RegisterEndpointNotificationCallback(IntPtr client);
    [PreserveSig] int UnregisterEndpointNotificationCallback(IntPtr client);
}

[ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
internal interface IMMDevice
{
    [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object iface);
    [PreserveSig] int OpenPropertyStore(int access, out IntPtr properties);
    [PreserveSig] int GetId(out IntPtr id);
    [PreserveSig] int GetState(out int state);
}

[ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
internal interface IAudioEndpointVolume
{
    [PreserveSig] int RegisterControlChangeNotify(IntPtr notify);
    [PreserveSig] int UnregisterControlChangeNotify(IntPtr notify);
    [PreserveSig] int GetChannelCount(out uint count);
    [PreserveSig] int SetMasterVolumeLevel(float levelDb, ref Guid context);
    [PreserveSig] int SetMasterVolumeLevelScalar(float level, ref Guid context);
    [PreserveSig] int GetMasterVolumeLevel(out float levelDb);
    [PreserveSig] int GetMasterVolumeLevelScalar(out float level);
    [PreserveSig] int SetChannelVolumeLevel(uint channel, float levelDb, ref Guid context);
    [PreserveSig] int SetChannelVolumeLevelScalar(uint channel, float level, ref Guid context);
    [PreserveSig] int GetChannelVolumeLevel(uint channel, out float levelDb);
    [PreserveSig] int GetChannelVolumeLevelScalar(uint channel, out float level);
    [PreserveSig] int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, ref Guid context);
    [PreserveSig] int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
}

internal static class AudioVolume
{
    private static IAudioEndpointVolume _endpoint;

    [DllImport("winmm.dll")] private static extern uint waveOutGetVolume(IntPtr device, out uint volume);
    [DllImport("winmm.dll")] private static extern uint waveOutSetVolume(IntPtr device, uint volume);

    private static IAudioEndpointVolume GetEndpoint()
    {
        if (_endpoint != null) { return _endpoint; }
        IMMDeviceEnumerator enumerator = null;
        IMMDevice device = null;
        try
        {
            enumerator = (IMMDeviceEnumerator)(new MMDeviceEnumeratorComObject());
            int hr = enumerator.GetDefaultAudioEndpoint(0, 0, out device);
            if (hr != 0 || device == null) { return null; }
            Guid iid = typeof(IAudioEndpointVolume).GUID;
            object iface;
            hr = device.Activate(ref iid, 23, IntPtr.Zero, out iface);
            if (hr != 0 || iface == null) { return null; }
            _endpoint = iface as IAudioEndpointVolume;
            return _endpoint;
        }
        catch { return null; }
        finally
        {
            try { if (device != null && Marshal.IsComObject(device)) { Marshal.ReleaseComObject(device); } } catch { }
            try { if (enumerator != null && Marshal.IsComObject(enumerator)) { Marshal.ReleaseComObject(enumerator); } } catch { }
        }
    }

    public static bool TryGet(out float value)
    {
        value = 0.5f;
        IAudioEndpointVolume endpoint = GetEndpoint();
        if (endpoint != null)
        {
            try
            {
                float current;
                if (endpoint.GetMasterVolumeLevelScalar(out current) == 0)
                {
                    value = Math.Max(0f, Math.Min(1f, current));
                    return true;
                }
            }
            catch { _endpoint = null; }
        }
        try
        {
            uint raw;
            if (waveOutGetVolume(IntPtr.Zero, out raw) == 0)
            {
                int left = (int)(raw & 0xFFFF);
                int right = (int)((raw >> 16) & 0xFFFF);
                value = (left + right) / 2f / 65535f;
                return true;
            }
        }
        catch { }
        return false;
    }

    public static bool TrySet(float value)
    {
        value = Math.Max(0f, Math.Min(1f, value));
        IAudioEndpointVolume endpoint = GetEndpoint();
        if (endpoint != null)
        {
            try
            {
                Guid context = Guid.Empty;
                if (endpoint.SetMasterVolumeLevelScalar(value, ref context) == 0) { return true; }
            }
            catch { _endpoint = null; }
        }
        try
        {
            ushort level = (ushort)Math.Round(value * 65535f);
            uint raw = (uint)(level | (level << 16));
            if (waveOutSetVolume(IntPtr.Zero, raw) == 0) { return true; }
        }
        catch { }
        return false;
    }
}
