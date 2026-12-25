using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using DevQNTerm.Core;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.Wpf;
using Renci.SshNet.Common;

namespace DevQNTerm;

/// <summary>Tab SSH: terminal xterm.js trong WebView2, kèm khung SFTP bên trái.</summary>
public sealed class SshTab : TabPage, ISshPrompts
{
    private const int MaxPending = 2 * 1024 * 1024;
    private static readonly Lazy<string> Page = new(BuildPage);
    private static Task<CoreWebView2Environment>? _env;

    private readonly Grid _view = new();
    private readonly WebView2 _web = new() { DefaultBackgroundColor = System.Drawing.Color.FromArgb(0x12, 0x18, 0x1B) };
    private readonly SftpPane _files;
    private readonly Action<SshTab, string> _input;
    private readonly object _flow = new();
    private long _pending;
    private SshConnection? _ssh;
    private string? _password;
    private uint _cols = 80, _rows = 24;
    private bool _started, _ready, _disposed;

    public SshTab(SessionNode s, Action<SshTab, string> input) : base(s)
    {
        _input = input;
        _files = new SftpPane(() => _ssh);
        _view.ColumnDefinitions.Add(new() { Width = new(290), MinWidth = 0 });
        _view.ColumnDefinitions.Add(new() { Width = new(4) });
        _view.ColumnDefinitions.Add(new() { Width = new(1, GridUnitType.Star), MinWidth = 200 });
        var split = new GridSplitter { HorizontalAlignment = HorizontalAlignment.Stretch, Background = (System.Windows.Media.Brush)Application.Current.Resources["Line"] };
        Grid.SetColumn(split, 1); Grid.SetColumn(_web, 2);
        _view.Children.Add(_files); _view.Children.Add(split); _view.Children.Add(_web);
    }

    public override FrameworkElement View => _view;

    private static string Asset(string name)
    {
        using var s = typeof(SshTab).Assembly.GetManifestResourceStream(name) ?? throw new InvalidOperationException("Thiếu tài nguyên " + name);
        using var r = new StreamReader(s);
        return r.ReadToEnd();
    }

    private static string BuildPage() => Asset("terminal.html")
        .Replace("/*CSS*/", Asset("xterm.css")).Replace("/*XTERM*/", Asset("xterm.js"))
        .Replace("/*FIT*/", Asset("addon-fit.js")).Replace("/*SEARCH*/", Asset("addon-search.js"));

    public override async void Activate()
    {
        if (_started) { Focus(); return; }
        _started = true;
        try
        {
            _env ??= CoreWebView2Environment.CreateAsync(null, Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DevQNTerm", "WebView2"));
            await _web.EnsureCoreWebView2Async(await _env);
            if (_disposed) return;
            var c = _web.CoreWebView2;
            c.Settings.AreDefaultContextMenusEnabled = false;
            c.Settings.AreBrowserAcceleratorKeysEnabled = false;
            c.Settings.IsStatusBarEnabled = false;
            c.Settings.IsZoomControlEnabled = false;
            c.Settings.AreDevToolsEnabled = false;
            c.NewWindowRequested += (_, e) => e.Handled = true;
            c.WebMessageReceived += OnMessage;
            c.NavigateToString(Page.Value);
        }
        catch (Exception e)
        {
            if (_disposed) return;
            _env = null;
            App.Log(e);
            State = TabState.Closed;
            _view.Children.Clear();
            var t = new TextBlock
            {
                TextWrapping = TextWrapping.Wrap, MaxWidth = 520, VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center,
                Text = "Không mở được terminal vì máy chưa có WebView2 Runtime, hoặc bản đang có bị lỗi. Cài từ trang của Microsoft (developer.microsoft.com/microsoft-edge/webview2), rồi mở lại phiên.\n\n" + e.Message
            };
            Grid.SetColumnSpan(t, 3);
            _view.Children.Add(t);
        }
    }

    private void Focus() { if (!_ready) return; _web.Focus(); Post("f"); }

    private void Post(string m) { if (!_disposed && _web.CoreWebView2 is { } c) c.PostWebMessageAsString(m); }

    private void Print(string text) => Post("m" + text);

    private void OnMessage(object? s, CoreWebView2WebMessageReceivedEventArgs e)
    {
        using var doc = JsonDocument.Parse(e.TryGetWebMessageAsString());
        var m = doc.RootElement;
        switch (m.GetProperty("t").GetString())
        {
            case "ready":
                _ready = true;
                SetSize(m);
                Focus();
                Connect();
                break;
            case "size":
                SetSize(m);
                _ssh?.Resize(_cols, _rows);
                break;
            case "in":
                var d = m.GetProperty("d").GetString() ?? "";
                if (State == TabState.Closed) { if (d is "r" or "R") Connect(); }
                else _input(this, d);
                break;
            case "ack":
                lock (_flow) { _pending -= m.GetProperty("n").GetInt64(); Monitor.PulseAll(_flow); }
                break;
            case "copy":
                var sel = m.GetProperty("d").GetString();
                if (!string.IsNullOrEmpty(sel)) try { Clipboard.SetDataObject(sel, true); } catch (System.Runtime.InteropServices.ExternalException) { }
                break;
            case "paste":
                Paste();
                break;
            case "tab":
                RaiseSwitch(m.GetProperty("d").GetInt32());
                break;
        }
    }

    private void SetSize(JsonElement m)
    {
        _cols = Math.Max(2, m.GetProperty("c").GetUInt32());
        _rows = Math.Max(1, m.GetProperty("r").GetUInt32());
    }

    private void Paste()
    {
        if (State != TabState.Connected) return;
        string text;
        try { text = Clipboard.GetText(); } catch (System.Runtime.InteropServices.ExternalException) { return; }
        if (text == "") return;
        int lines = text.TrimEnd('\r', '\n').Split('\n').Length;
        if (lines > 1 && !Dialogs.Ask(Window.GetWindow(_view), $"Dán {lines} dòng vào terminal? Server có thể chạy ngay từng dòng.")) return;
        Post("p" + text);
    }

    /// <summary>Gửi phím tới server, bỏ qua nếu chưa kết nối.</summary>
    public void Send(string text)
    {
        if (State != TabState.Connected || _ssh is not { } c) return;
        try { c.Send(text); }
        catch (Exception e) when (e is ObjectDisposedException or SshException or IOException) { }
    }

    private async void Connect()
    {
        if (State == TabState.Connecting && _ssh is not null) return;
        _ssh?.Dispose();
        _ssh = null;
        State = TabState.Connecting;
        var win = Window.GetWindow(_view);

        var user = Session.User;
        if (user == "" && (user = Dialogs.Input(win, $"User đăng nhập {Session.Host}", "root") ?? "") == "") { Stop("Đã hủy."); return; }

        bool saveNow = false;
        var pass = _password ?? Secret.Reveal(Session.Secret);
        if (pass is null && Session.KeyPath == "")
        {
            bool stored = App.Store.All().Contains(Session);
            if (Dialogs.Password(win, $"Mật khẩu của {user}@{Session.Host}", stored) is not { } p) { Stop("Đã hủy."); return; }
            (pass, saveNow) = p;
        }

        Print($"\x1b[90mĐang kết nối {user}@{Session.Host}:{Session.Port}...\x1b[0m\r\n");
        SshConnection Make(string? pw) => new(new(Session.Host, Session.Port, user, pw, Session.KeyPath), App.Hosts, this);
        var ssh = _ssh = Make(pass);
        Hook(ssh);
        try
        {
            try { await Task.Run(() => ssh.Connect(_cols, _rows)); }
            catch (SshPassPhraseNullOrEmptyException)
            {
                ssh.Dispose();
                if (Dialogs.Password(win, "Passphrase của private key", false) is not { } p) { Stop("Đã hủy."); return; }
                pass = p.Text;
                ssh = _ssh = Make(pass);
                Hook(ssh);
                await Task.Run(() => ssh.Connect(_cols, _rows));
            }
        }
        catch (Exception e)
        {
            ssh.Dispose();
            if (_disposed || _ssh != ssh) return;
            _password = null;
            Stop(Explain(e));
            return;
        }
        if (_disposed || _ssh != ssh) { ssh.Dispose(); return; }
        _password = pass; // giữ trong bộ nhớ để kết nối lại, không ghi ra đĩa
        if (saveNow) { Session.Secret = Secret.Protect(pass); App.Store.Save(); }
        if (ssh.IsConnected) State = TabState.Connected;
        ssh.Resize(_cols, _rows);
        await _files.Reset();
    }

    private void Hook(SshConnection ssh)
    {
        ssh.Data += bytes =>
        {
            // Terminal vẽ không kịp thì dừng đọc, để lệnh in quá nhiều không làm đầy bộ nhớ
            lock (_flow)
            {
                while (_pending > MaxPending && !_disposed && _ssh == ssh) Monitor.Wait(_flow, 500);
                _pending += bytes.Length;
            }
            var m = "o" + Convert.ToBase64String(bytes);
            _view.Dispatcher.BeginInvoke(() => Post(m));
        };
        ssh.Closed += err => _view.Dispatcher.BeginInvoke(() =>
        {
            if (!_disposed && _ssh == ssh) Stop(err is null ? "Phiên đã kết thúc." : "Mất kết nối: " + err);
        });
    }

    private void Stop(string why)
    {
        _ssh?.Dispose();
        State = TabState.Closed;
        Print($"\r\n\x1b[33m{why}\x1b[0m\r\n\x1b[90mNhấn R để kết nối lại.\x1b[0m\r\n");
    }

    private static string Explain(Exception e) => e switch
    {
        SshAuthenticationException => "Đăng nhập bị từ chối: sai user, mật khẩu hoặc private key.",
        SshOperationTimeoutException => "Hết thời gian chờ. Kiểm tra IP, port và VPN.",
        System.Net.Sockets.SocketException { SocketErrorCode: System.Net.Sockets.SocketError.ConnectionRefused } => "Server từ chối kết nối. Kiểm tra port và dịch vụ SSH.",
        System.Net.Sockets.SocketException { SocketErrorCode: System.Net.Sockets.SocketError.HostNotFound } => "Không tìm thấy host này.",
        FileNotFoundException or DirectoryNotFoundException => "Không tìm thấy file private key.",
        SshConnectionException { DisconnectReason: Renci.SshNet.Messages.Transport.DisconnectReason.HostKeyNotVerifiable } => "Đã dừng vì khóa của server chưa được tin cậy.",
        _ => "Không kết nối được: " + e.Message
    };

    // Hai hàm dưới được gọi từ luồng nền
    public bool ConfirmHostKey(HostKeyState state, string host, string type, string sha) => _view.Dispatcher.Invoke(() =>
        !_disposed && Dialogs.Ask(Window.GetWindow(_view), state == HostKeyState.Changed
            ? $"CẢNH BÁO: khóa của {host} đã khác lần trước.\n\nServer có thể vừa được cài lại, nhưng cũng có thể có kẻ đứng giữa để lấy mật khẩu. Chỉ chọn Yes nếu bạn biết chắc server mới đổi.\n\n{type}\nSHA256:{sha}\n\nTin khóa mới?"
            : $"Lần đầu kết nối {host}. Khóa của server:\n\n{type}\nSHA256:{sha}\n\nTin server này và ghi nhớ?"));

    public string? Answer(string question, bool echo) => _view.Dispatcher.Invoke(() =>
        _disposed ? null : echo ? Dialogs.Input(Window.GetWindow(_view), question, "") : Dialogs.Password(Window.GetWindow(_view), question, false)?.Text);

    public override void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        lock (_flow) Monitor.PulseAll(_flow);
        _files.Dispose();
        var c = _ssh;
        Task.Run(() => c?.Dispose());
        _web.Dispose();
    }
}
