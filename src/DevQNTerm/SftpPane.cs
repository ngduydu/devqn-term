using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using DevQNTerm.Core;
using Renci.SshNet;
using Renci.SshNet.Sftp;

namespace DevQNTerm;

/// <summary>Khung file: duyệt, kéo thả để tải lên, tải xuống, sửa file ngay trên server.</summary>
public sealed class SftpPane : DockPanel, IDisposable
{
    private sealed record Row(string Icon, string Name, string Size, string Time, ISftpFile File);
    private sealed class Watched(string local, string remote, DateTime stamp) { public string Local = local, Remote = remote; public DateTime Stamp = stamp; public bool Busy; }

    private readonly Func<SshConnection?> _ssh;
    private readonly TextBox _path = new();
    private readonly ListView _list = new() { BorderThickness = new(0), Background = Brushes.Transparent, AllowDrop = true, SelectionMode = SelectionMode.Extended };
    private readonly TextBlock _status = new() { FontSize = 12, Margin = new(8, 4, 8, 4), TextTrimming = TextTrimming.CharacterEllipsis };
    private readonly Button _cancel = new() { Content = "Dừng", FontSize = 12, Padding = new(8, 2, 8, 2), Margin = new(4), Visibility = Visibility.Collapsed };
    private readonly SemaphoreSlim _gate = new(1, 1);
    private readonly CancellationTokenSource _life = new();
    private readonly List<Watched> _watched = [];
    private readonly DispatcherTimer _timer;
    private readonly string _temp = Path.Combine(Path.GetTempPath(), "DevQNTerm", Guid.NewGuid().ToString("N"));
    private CancellationTokenSource? _job;
    private string _dir = "/";

    public SftpPane(Func<SshConnection?> ssh)
    {
        _ssh = ssh;
        var res = Application.Current.Resources;
        Background = (Brush)res["Side"];
        _status.Foreground = (Brush)res["Dim"];

        var bar = new WrapPanel { Margin = new(6, 6, 6, 0) };
        void Tool(string glyph, string tip, Action run)
        {
            var b = new Button { Content = glyph, FontFamily = (FontFamily)res["Icons"], ToolTip = tip, Padding = new(8, 5, 8, 5), Margin = new(0, 0, 4, 4) };
            b.Click += (_, _) => run();
            bar.Children.Add(b);
        }
        Tool("\uE74A", "Lên một cấp", () => Go(SftpTransfer.Parent(_dir)));
        Tool("\uE72C", "Làm mới", () => Go(_dir));
        Tool("\uE898", "Tải file lên", PickUpload);
        Tool("\uE896", "Tải xuống", Download);
        Tool("\uE8F4", "Thư mục mới", MakeDir);
        Tool("\uE70F", "Sửa file", Edit);
        Tool("\uE74D", "Xóa", Delete);

        _path.Margin = new(6, 0, 6, 6);
        _path.KeyDown += (_, e) => { if (e.Key == Key.Enter) { Go(_path.Text.Trim() is { Length: > 0 } p ? p : "/"); e.Handled = true; } };

        var foot = new DockPanel();
        SetDock(_cancel, Dock.Right);
        _cancel.Click += (_, _) => _job?.Cancel();
        foot.Children.Add(_cancel); foot.Children.Add(_status);

        var grid = new GridView();
        var name = new FrameworkElementFactory(typeof(StackPanel));
        name.SetValue(StackPanel.OrientationProperty, Orientation.Horizontal);
        var ico = new FrameworkElementFactory(typeof(TextBlock));
        ico.SetBinding(TextBlock.TextProperty, new Binding("Icon"));
        ico.SetValue(TextBlock.FontFamilyProperty, res["Icons"]);
        ico.SetValue(MarginProperty, new Thickness(0, 0, 7, 0));
        ico.SetValue(VerticalAlignmentProperty, VerticalAlignment.Center);
        var txt = new FrameworkElementFactory(typeof(TextBlock));
        txt.SetBinding(TextBlock.TextProperty, new Binding("Name"));
        name.AppendChild(ico); name.AppendChild(txt);
        grid.Columns.Add(new() { Header = "Tên", Width = 160, CellTemplate = new DataTemplate { VisualTree = name } });
        grid.Columns.Add(new() { Header = "Cỡ", Width = 70, DisplayMemberBinding = new Binding("Size") });
        grid.Columns.Add(new() { Header = "Sửa lúc", Width = 125, DisplayMemberBinding = new Binding("Time") });
        _list.View = grid;
        _list.MouseDoubleClick += (_, e) => { if (e.ChangedButton == MouseButton.Left && (e.OriginalSource as FrameworkElement)?.DataContext is Row) OpenSelected(); };
        _list.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter) OpenSelected();
            else if (e.Key == Key.Back) Go(SftpTransfer.Parent(_dir));
            else if (e.Key == Key.Delete) Delete();
            else if (e.Key == Key.F2) Rename();
            else if (e.Key == Key.F5) Go(_dir);
            else return;
            e.Handled = true;
        };
        _list.DragOver += (_, e) => { e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None; e.Handled = true; };
        _list.Drop += (_, e) => { if (e.Data.GetData(DataFormats.FileDrop) is string[] f) Upload(f); };
        var menu = new ContextMenu();
        foreach (var (h, a) in new (string, Action)[] { ("Mở / sửa", OpenSelected), ("Tải xuống", Download), ("Đổi tên", Rename), ("Xóa", Delete), ("Copy đường dẫn", CopyPath) })
        {
            var i = new MenuItem { Header = h };
            i.Click += (_, _) => a();
            menu.Items.Add(i);
        }
        _list.ContextMenu = menu;

        SetDock(bar, Dock.Top); SetDock(_path, Dock.Top); SetDock(foot, Dock.Bottom);
        Children.Add(bar); Children.Add(_path); Children.Add(foot); Children.Add(_list);

        _timer = new() { Interval = TimeSpan.FromSeconds(1) };
        _timer.Tick += (_, _) => CheckEdited();
    }

    private Window? Win => Window.GetWindow(this);
    private List<ISftpFile> Picked => [.. _list.SelectedItems.Cast<Row>().Select(r => r.File)];
    private void Status(string s) => Dispatcher.BeginInvoke(() => _status.Text = s);

    /// <summary>Mở thư mục nhà sau khi vừa kết nối.</summary>
    public Task Reset() => Run("Đang mở SFTP...", (c, _) => { var d = c.WorkingDirectory; var l = SftpTransfer.List(c, d); Show(d, l); });

    private async void Go(string dir) => await Run("Đang đọc...", (c, _) => { var l = SftpTransfer.List(c, dir); Show(dir, l); });

    private void Refresh(SftpClient c, string dir) { var l = SftpTransfer.List(c, dir); Show(dir, l); }

    private void Show(string dir, List<ISftpFile> files) => Dispatcher.BeginInvoke(() =>
    {
        _dir = dir; _path.Text = dir;
        _list.ItemsSource = files.Select(f => new Row(f.IsDirectory ? "\uE8B7" : f.IsSymbolicLink ? "\uE71B" : "\uE8A5", f.Name,
            f.IsDirectory ? "" : SftpTransfer.Size(f.Length), f.LastWriteTime.ToString("dd-MM-yyyy HH:mm"), f)).ToList();
        _status.Text = $"{files.Count} mục";
    });

    /// <summary>Chạy lần lượt từng việc ở luồng nền. Trả về true nếu xong.</summary>
    private async Task<bool> Run(string label, Action<SftpClient, CancellationToken> work)
    {
        if (_ssh() is not { } ssh) return false;
        try { await _gate.WaitAsync(_life.Token); } catch (OperationCanceledException) { return false; }
        using var job = CancellationTokenSource.CreateLinkedTokenSource(_life.Token);
        _job = job;
        _status.Text = label;
        _cancel.Visibility = Visibility.Visible;
        try { await Task.Run(() => work(ssh.Sftp(), job.Token)); return true; }
        catch (OperationCanceledException) { Status("Đã dừng."); return false; }
        catch (Exception) when (_life.IsCancellationRequested) { return false; }
        catch (Exception e) { Status("Lỗi: " + e.Message); _status.ToolTip = e.Message; return false; }
        finally { _job = null; _cancel.Visibility = Visibility.Collapsed; _gate.Release(); }
    }

    private void OpenSelected()
    {
        if (_list.SelectedItem is not Row r) return;
        if (r.File.IsDirectory) { Go(r.File.FullName); return; }
        if (r.File.IsSymbolicLink) { OpenLink(r.File); return; }
        Edit();
    }

    private async void OpenLink(ISftpFile f)
    {
        bool dir = false;
        if (await Run("Đang mở...", (c, _) => dir = c.GetAttributes(f.FullName).IsDirectory))
        {
            if (dir) Go(f.FullName); else Edit();
        }
    }

    private void PickUpload()
    {
        var d = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Title = "Chọn file tải lên" };
        if (d.ShowDialog(Win) == true) Upload(d.FileNames);
    }

    private async void Upload(string[] files)
    {
        var dir = _dir;
        var have = _list.Items.Cast<Row>().Select(r => r.Name).ToHashSet();
        var same = files.Select(f => Path.GetFileName(f.TrimEnd('\\'))).Where(have.Contains).ToList();
        if (same.Count > 0 && !Dialogs.Ask(Win, $"Trên server đã có: {string.Join(", ", same.Take(5))}{(same.Count > 5 ? "..." : "")}\nGhi đè?")) return;
        await Run("Đang tải lên...", (c, ct) => { foreach (var f in files) SftpTransfer.Upload(c, f, dir, Status, ct); Refresh(c, dir); });
    }

    private async void Download()
    {
        var files = Picked;
        if (files.Count == 0) { _status.Text = "Chọn file cần tải trước."; return; }
        var d = new Microsoft.Win32.OpenFolderDialog { Title = "Lưu vào thư mục" };
        if (d.ShowDialog(Win) != true) return;
        var plan = files.Select(f => (File: f, Local: Path.Combine(d.FolderName, SftpTransfer.SafeName(f.Name)))).ToList();
        int exist = plan.Count(p => File.Exists(p.Local) || Directory.Exists(p.Local));
        if (exist > 0 && !Dialogs.Ask(Win, $"{exist} mục đã có trong thư mục này. Ghi đè?")) return;
        await Run("Đang tải xuống...", (c, ct) =>
        {
            foreach (var p in plan) SftpTransfer.Download(c, p.File.FullName, p.File.IsDirectory, p.Local, Status, ct);
            Status($"Đã tải {plan.Count} mục.");
        });
    }

    private async void MakeDir()
    {
        if (Dialogs.Input(Win, "Tên thư mục mới", "") is not { Length: > 0 } n) return;
        var dir = _dir;
        await Run("Đang tạo...", (c, _) => { c.CreateDirectory(SftpTransfer.Join(dir, n)); Refresh(c, dir); });
    }

    private async void Rename()
    {
        if (_list.SelectedItem is not Row r || Dialogs.Input(Win, "Tên mới", r.Name) is not { Length: > 0 } n || n == r.Name) return;
        var dir = _dir;
        await Run("Đang đổi tên...", (c, _) => { c.RenameFile(r.File.FullName, SftpTransfer.Join(dir, n)); Refresh(c, dir); });
    }

    private async void Delete()
    {
        var files = Picked;
        if (files.Count == 0) return;
        if (!Dialogs.Ask(Win, $"Xóa hẳn khỏi server, không lấy lại được:\n{string.Join("\n", files.Take(8).Select(f => f.FullName))}{(files.Count > 8 ? $"\nvà {files.Count - 8} mục nữa" : "")}")) return;
        var dir = _dir;
        await Run("Đang xóa...", (c, ct) => { foreach (var f in files) SftpTransfer.Delete(c, f.FullName, f.IsDirectory && !f.IsSymbolicLink, ct); Refresh(c, dir); });
    }

    private void CopyPath()
    {
        if (Picked is { Count: > 0 } p) try { Clipboard.SetDataObject(string.Join("\n", p.Select(f => f.FullName)), true); } catch (System.Runtime.InteropServices.ExternalException) { }
    }

    // ---- Sửa file trên server ----
    private async void Edit()
    {
        if (_list.SelectedItem is not Row { File.IsDirectory: false } r) return;
        if (r.File.Length > 20 * 1024 * 1024) { _status.Text = "File trên 20 MB, hãy tải xuống rồi mở."; return; }
        var remote = r.File.FullName;
        var local = Path.Combine(_temp, Guid.NewGuid().ToString("N")[..8], SftpTransfer.SafeName(r.Name));
        Directory.CreateDirectory(Path.GetDirectoryName(local)!);
        if (!await Run("Đang mở file...", (c, ct) => SftpTransfer.Download(c, remote, false, local, Status, ct))) return;
        _watched.Add(new(local, remote, File.GetLastWriteTimeUtc(local)));
        _timer.Start();
        // Luôn dùng Notepad: mở bằng ứng dụng mặc định sẽ chạy luôn file .exe hay .bat tải từ server
        Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "notepad.exe")) { ArgumentList = { local } });
        _status.Text = "Lưu trong Notepad để đẩy lên server.";
    }

    private async void CheckEdited()
    {
        foreach (var w in _watched.ToList())
        {
            if (w.Busy || !File.Exists(w.Local)) continue;
            var t = File.GetLastWriteTimeUtc(w.Local);
            if (t == w.Stamp) continue;
            w.Stamp = t; w.Busy = true;
            if (Dialogs.Ask(Win, $"File vừa được lưu. Ghi đè lên server?\n{w.Remote}")
                && await Run("Đang đẩy lên...", (c, ct) => SftpTransfer.UploadFile(c, w.Local, w.Remote, Status, ct)))
                _status.Text = "Đã lưu lên server " + DateTime.Now.ToString("HH:mm:ss");
            w.Busy = false;
        }
    }

    public void Dispose()
    {
        _timer.Stop();
        _life.Cancel();
        try { if (Directory.Exists(_temp)) Directory.Delete(_temp, true); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
