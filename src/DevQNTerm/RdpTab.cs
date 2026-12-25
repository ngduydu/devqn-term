using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Forms.Integration;
using System.Windows.Threading;
using DevQNTerm.Core;
using Forms = System.Windows.Forms;

namespace DevQNTerm;

/// <summary>Tab RDP: nhúng control Remote Desktop có sẵn của Windows (mstscax.dll).</summary>
public sealed class RdpTab : TabPage
{
    private sealed class RdpControl(string clsid) : Forms.AxHost(clsid) { public dynamic Ocx => GetOcx()!; }

    // MsRdpClient NotSafeForScripting, bản mới trước
    private static readonly string[] Classes = ["8B918B82-7985-4C24-89DF-C33AD2BBFBCD", "A3BC03A0-041D-42E3-AD22-882B7865C9C5"];

    private readonly DockPanel _view = new();
    private readonly WindowsFormsHost _host = new();
    private readonly TextBlock _text = new() { VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
    private readonly DispatcherTimer _poll = new() { Interval = TimeSpan.FromMilliseconds(500) };
    private readonly DispatcherTimer _resize = new() { Interval = TimeSpan.FromMilliseconds(700) };
    private RdpControl? _rdp;
    private bool _started, _disposed;

    public RdpTab(SessionNode s) : base(s)
    {
        var bar = new DockPanel { Margin = new(8, 5, 8, 5) };
        void Tool(string label, Action run)
        {
            var b = new Button { Content = label, Margin = new(6, 0, 0, 0), Padding = new(10, 3, 10, 3) };
            b.Click += (_, _) => run();
            DockPanel.SetDock(b, Dock.Right);
            bar.Children.Add(b);
        }
        Tool("Kết nối lại", Connect);
        Tool("Toàn màn hình", () => { if (State == TabState.Connected) Try(() => _rdp!.Ocx.FullScreen = true); });
        Tool("Mở bằng mstsc", External);
        bar.Children.Add(_text);
        DockPanel.SetDock(bar, Dock.Top);
        _view.Children.Add(bar);
        _view.Children.Add(_host);
        _poll.Tick += (_, _) => Poll();
        _resize.Tick += (_, _) => { _resize.Stop(); Fit(); };
        _host.SizeChanged += (_, _) => { _resize.Stop(); _resize.Start(); };
    }

    public override FrameworkElement View => _view;

    public override void Activate()
    {
        if (!_started) { _started = true; Connect(); }
        else { _host.Focus(); _rdp?.Focus(); }
    }

    private static void Try(Action a) { try { a(); } catch (Exception e) { App.Log(e); } }

    private void Connect()
    {
        Drop();
        State = TabState.Connecting;
        _text.Text = $"Đang kết nối {Session.Host}:{Session.Port}";
        try
        {
            using var hk = Microsoft.Win32.Registry.ClassesRoot;
            var id = Classes.FirstOrDefault(c => { using var k = hk.OpenSubKey($@"CLSID\{{{c}}}"); return k is not null; })
                ?? throw new InvalidOperationException("Windows này không có control Remote Desktop.");
            _rdp = new RdpControl(id) { Dock = Forms.DockStyle.Fill };
            ((System.ComponentModel.ISupportInitialize)_rdp).BeginInit();
            _host.Child = new Forms.Panel { Controls = { _rdp } };
            ((System.ComponentModel.ISupportInitialize)_rdp).EndInit();
            _ = _rdp.Handle;

            dynamic o = _rdp.Ocx;
            var (w, h) = Pixels();
            o.Server = Session.Host;
            int slash = Session.User.IndexOf('\\');
            if (slash > 0) o.Domain = Session.User[..slash];
            if (Session.User != "") o.UserName = Session.User[(slash + 1)..];
            o.DesktopWidth = w; o.DesktopHeight = h; o.ColorDepth = 32;
            dynamic a = o.AdvancedSettings9;
            a.RDPPort = Session.Port;
            a.EnableCredSspSupport = true;
            a.AuthenticationLevel = 2; // cảnh báo khi không xác minh được server
            a.SmartSizing = true;
            a.RedirectClipboard = true;
            if (Secret.Reveal(Session.Secret) is { } p) a.ClearTextPassword = p;
            o.Connect();
            _poll.Start();
        }
        catch (Exception e)
        {
            App.Log(e);
            Drop();
            State = TabState.Closed;
            _text.Text = "Không nhúng được RDP: " + e.Message + " Thử nút Mở bằng mstsc.";
        }
    }

    private (int W, int H) Pixels()
    {
        var dpi = System.Windows.Media.VisualTreeHelper.GetDpi(_host);
        int w = Math.Clamp((int)(_host.ActualWidth * dpi.DpiScaleX), 640, 8192), h = Math.Clamp((int)(_host.ActualHeight * dpi.DpiScaleY), 480, 8192);
        return (w & ~1, h & ~1);
    }

    private void Fit()
    {
        if (State != TabState.Connected || _rdp is null || !_host.IsVisible) return;
        var (w, h) = Pixels();
        // Server cũ không hỗ trợ đổi độ phân giải: SmartSizing vẫn co giãn hình
        try { _rdp.Ocx.UpdateSessionDisplaySettings((uint)w, (uint)h, (uint)w, (uint)h, 0u, 100u, 100u); } catch (Exception) { }
    }

    private void Poll()
    {
        if (_rdp is null) return;
        int c;
        try { c = (int)_rdp.Ocx.Connected; } catch (Exception e) { App.Log(e); c = 0; }
        if (c == 1 && State != TabState.Connected) { State = TabState.Connected; _text.Text = $"{Session.User}{(Session.User == "" ? "" : "@")}{Session.Host}"; }
        else if (c == 0)
        {
            _poll.Stop();
            string why = "";
            try { why = (string)_rdp.Ocx.GetErrorDescription(0u, (uint)(int)_rdp.Ocx.ExtendedDisconnectReason); } catch (Exception) { }
            State = TabState.Closed;
            _text.Text = "Đã ngắt kết nối. " + why;
        }
    }

    private void External()
    {
        // Không đưa mật khẩu vào dòng lệnh, mstsc sẽ tự hỏi
        Try(() => Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "mstsc.exe")) { ArgumentList = { $"/v:{Session.Host}:{Session.Port}" } }));
    }

    private void Drop()
    {
        _poll.Stop();
        if (_rdp is null) return;
        var old = _rdp;
        _rdp = null;
        try { if ((int)old.Ocx.Connected != 0) old.Ocx.Disconnect(); } catch (Exception) { }
        var panel = _host.Child;
        _host.Child = null;
        Try(() => { old.Dispose(); panel?.Dispose(); });
    }

    public override void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _resize.Stop();
        Drop();
        _host.Dispose();
    }
}
