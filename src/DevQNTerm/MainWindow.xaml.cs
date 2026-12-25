using System.Collections.ObjectModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using DevQNTerm.Core;

namespace DevQNTerm;

public partial class MainWindow : Window
{
    private readonly ObservableCollection<TabPage> _tabs = [];
    private Point _dragStart;
    private SessionNode? _dragNode;

    public MainWindow()
    {
        InitializeComponent();
        Tabs.ItemsSource = _tabs;
        Tree.ItemsSource = App.Store.Roots;
        CommandBindings.Add(new(ApplicationCommands.New, (_, _) => NewSession(NodeKind.Ssh)));
        CommandBindings.Add(new(ApplicationCommands.Find, (_, _) => { Filter.Focus(); Filter.SelectAll(); }));
        ShowCount();
        Closing += (_, e) =>
        {
            int live = _tabs.Count(t => t.State == TabState.Connected);
            if (live > 0 && !Dialogs.Ask(this, $"Còn {live} phiên đang kết nối. Thoát luôn?")) { e.Cancel = true; return; }
            Save();
            foreach (var t in _tabs.ToList()) t.Dispose();
        };
    }

    private void ShowCount() => Status.Text = $"{App.Store.All().Count(n => !n.IsFolder)} phiên đã lưu";

    private void Save()
    {
        try { App.Store.Save(); ShowCount(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        { MessageBox.Show(this, "Không lưu được danh sách phiên: " + e.Message, "DevQN Term"); }
    }

    // ---- Cây phiên ----
    private SessionNode? Selected => Tree.SelectedItem as SessionNode;

    private ObservableCollection<SessionNode> TargetList() =>
        Selected is not { } s ? App.Store.Roots : s.IsFolder ? s.Children : App.Store.OwnerOf(s) ?? App.Store.Roots;

    private void NewSession(NodeKind kind)
    {
        var list = TargetList();
        var n = new SessionNode { Kind = kind, Port = SessionNode.DefaultPort(kind) };
        if (new SessionDialog(n) { Owner = this }.ShowDialog() != true) return;
        list.Add(n);
        AfterChange();
    }

    private void AfterChange() { Save(); ApplyFilter(); }

    private void New_Click(object s, RoutedEventArgs e) => NewSession(NodeKind.Ssh);

    private void NewFolder_Click(object s, RoutedEventArgs e)
    {
        var list = TargetList();
        if (Dialogs.Input(this, "Tên thư mục", "") is not { Length: > 0 } name) return;
        list.Add(new() { Kind = NodeKind.Folder, Name = name });
        AfterChange();
    }

    private void Edit_Click(object s, RoutedEventArgs e)
    {
        if (Selected is not { } n) return;
        if (n.IsFolder)
        {
            if (Dialogs.Input(this, "Tên thư mục", n.Name) is not { Length: > 0 } name) return;
            n.Name = name;
        }
        else if (new SessionDialog(n) { Owner = this }.ShowDialog() != true) return;
        AfterChange();
    }

    private void Duplicate_Click(object s, RoutedEventArgs e)
    {
        if (Selected is not { } n || App.Store.OwnerOf(n) is not { } list) return;
        list.Insert(list.IndexOf(n) + 1, n.Clone(n.Name + " (2)"));
        AfterChange();
    }

    private void Delete_Click(object s, RoutedEventArgs e)
    {
        if (Selected is not { } n || App.Store.OwnerOf(n) is not { } list) return;
        int inside = n.Walk().Count(x => !x.IsFolder);
        if (!Dialogs.Ask(this, n.IsFolder ? $"Xóa thư mục \"{n.Name}\" cùng {inside} phiên bên trong?" : $"Xóa phiên \"{n.Name}\"?")) return;
        list.Remove(n);
        AfterChange();
    }

    private void Open_Click(object s, RoutedEventArgs e)
    {
        if (Selected is not { } n) return;
        foreach (var x in n.Walk().Where(x => !x.IsFolder).ToList()) Open(x);
    }

    private void Menu_Opened(object s, RoutedEventArgs e)
    {
        MOpen.IsEnabled = MEdit.IsEnabled = MDup.IsEnabled = MDel.IsEnabled = Selected is not null;
        MOpen.Header = Selected?.IsFolder == true ? "Mở tất cả bên trong" : "Mở";
        MEdit.Header = Selected?.IsFolder == true ? "Đổi tên" : "Sửa";
    }

    private static TreeViewItem? ItemAt(object source)
    {
        var d = source as DependencyObject;
        while (d is not null and not TreeViewItem) d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d);
        return d as TreeViewItem;
    }

    private void Tree_RightDown(object s, MouseButtonEventArgs e)
    {
        if (ItemAt(e.OriginalSource) is { } i) i.IsSelected = true;
        else if (Tree.ItemContainerGenerator is not null && Selected is not null) ClearSelection(Tree);
    }

    private static void ClearSelection(ItemsControl c)
    {
        foreach (var item in c.Items)
            if (c.ItemContainerGenerator.ContainerFromItem(item) is TreeViewItem t) { t.IsSelected = false; ClearSelection(t); }
    }

    private void Tree_DoubleClick(object s, MouseButtonEventArgs e)
    {
        if (e.ChangedButton == MouseButton.Left && ItemAt(e.OriginalSource)?.DataContext is SessionNode { IsFolder: false } n) { Open(n); e.Handled = true; }
    }

    private void Tree_KeyDown(object s, KeyEventArgs e)
    {
        if (e.Key == Key.Enter && Selected is { IsFolder: false } n) Open(n);
        else if (e.Key == Key.Delete) Delete_Click(s, e);
        else if (e.Key == Key.F2) Edit_Click(s, e);
        else return;
        e.Handled = true;
    }

    private void Tree_LeftDown(object s, MouseButtonEventArgs e)
    {
        _dragStart = e.GetPosition(this);
        _dragNode = ItemAt(e.OriginalSource)?.DataContext as SessionNode;
    }

    private void Tree_MouseMove(object s, MouseEventArgs e)
    {
        if (e.LeftButton != MouseButtonState.Pressed || _dragNode is not { } n || Filter.Text.Trim() != "") return;
        var d = e.GetPosition(this) - _dragStart;
        if (Math.Abs(d.X) < 6 && Math.Abs(d.Y) < 6) return;
        _dragNode = null;
        DragDrop.DoDragDrop(Tree, new DataObject(typeof(SessionNode), n), DragDropEffects.Move);
    }

    private void Tree_DragOver(object s, DragEventArgs e)
    {
        e.Effects = e.Data.GetDataPresent(typeof(SessionNode)) ? DragDropEffects.Move : DragDropEffects.None;
        e.Handled = true;
    }

    private void Tree_Drop(object s, DragEventArgs e)
    {
        if (e.Data.GetData(typeof(SessionNode)) is not SessionNode n) return;
        var over = ItemAt(e.OriginalSource)?.DataContext as SessionNode;
        var folder = over is null || over.IsFolder ? over : App.Store.All().FirstOrDefault(f => f.Children.Contains(over));
        if (App.Store.Move(n, folder)) AfterChange();
    }

    private void Filter_TextChanged(object s, TextChangedEventArgs e) => ApplyFilter();

    private void ApplyFilter()
    {
        var q = Filter.Text.Trim();
        if (q == "") { Tree.ItemsSource = App.Store.Roots; return; }
        Tree.ItemsSource = App.Store.All().Where(n => !n.IsFolder &&
            (n.Name + "\n" + n.Host + "\n" + n.User + "\n" + n.Note).Contains(q, StringComparison.CurrentCultureIgnoreCase)).ToList();
    }

    private void Import_Click(object s, RoutedEventArgs e)
    {
        string? file = null;
        var found = MobaImporter.Find(
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MobaXterm"),
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "MobaXterm")).FirstOrDefault();
        if (found is not null)
        {
            var a = MessageBox.Show(this, $"Tìm thấy file Moba đang dùng:\n{found.Path}\n\nSửa lần cuối {found.Modified:HH:mm dd-MM-yyyy}, có {found.Sessions} phiên SSH/RDP.\n\nYes: nhập file này\nNo: chọn file khác",
                "DevQN Term", MessageBoxButton.YesNoCancel, MessageBoxImage.Question);
            if (a == MessageBoxResult.Cancel) return;
            if (a == MessageBoxResult.Yes) file = found.Path;
        }
        if (file is null)
        {
            var d = new Microsoft.Win32.OpenFileDialog { Title = "Chọn file phiên", Filter = "File phiên (*.ini;*.mxtsessions)|*.ini;*.mxtsessions" };
            if (d.ShowDialog(this) != true) return;
            file = d.FileName;
        }
        var r = MobaImporter.ImportFile(file);
        if (r.Imported == 0) { MessageBox.Show(this, "Không tìm thấy phiên SSH hay RDP nào trong file này.", "DevQN Term"); return; }
        var (added, existing) = App.Store.Merge(r.Roots);
        AfterChange();
        MessageBox.Show(this, $"Đã nhập {added} phiên."
            + (existing > 0 ? $"\n{existing} phiên đã có sẵn nên bỏ qua." : "")
            + (r.Skipped > 0 ? $"\nBỏ qua {r.Skipped} phiên không phải SSH/RDP." : "") + "\nMật khẩu không được nhập, app sẽ hỏi khi kết nối.", "DevQN Term");
    }

    private void Quick_KeyDown(object s, KeyEventArgs e)
    {
        if (e.Key != Key.Enter || Quick.Text.Trim() is not { Length: > 0 } t) return;
        var kind = t.StartsWith("rdp:", StringComparison.OrdinalIgnoreCase) ? NodeKind.Rdp : NodeKind.Ssh;
        if (kind == NodeKind.Rdp) t = t[4..].TrimStart('/');
        else if (t.StartsWith("ssh ", StringComparison.OrdinalIgnoreCase)) t = t[4..].Trim();
        int at = t.LastIndexOf('@');
        var user = at > 0 ? t[..at] : "";
        var host = t[(at + 1)..];
        int port = SessionNode.DefaultPort(kind), colon = host.LastIndexOf(':');
        if (colon > 0 && host.IndexOf(':') == colon)
        {
            if (!int.TryParse(host[(colon + 1)..], out port) || port is < 1 or > 65535)
            { MessageBox.Show(this, "Port phải là số từ 1 đến 65535.", "DevQN Term"); return; }
            host = host[..colon];
        }
        if (host == "") return;
        Quick.Clear();
        Open(new() { Kind = kind, Name = host, Host = host, Port = port, User = user });
    }

    // ---- Tab ----
    private void Open(SessionNode n)
    {
        TabPage t = n.Kind == NodeKind.Rdp ? new RdpTab(n) : new SshTab(n, Broadcast);
        t.SwitchTab += Cycle;
        _tabs.Add(t);
        Host.Children.Add(t.View);
        Tabs.SelectedItem = t;
    }

    private void Tabs_SelectionChanged(object s, SelectionChangedEventArgs e)
    {
        // Giữ mọi tab trong cây giao diện, chỉ ẩn hiện, để terminal và RDP không bị nạp lại
        foreach (var t in _tabs) t.View.Visibility = t == Tabs.SelectedItem ? Visibility.Visible : Visibility.Collapsed;
        Empty.Visibility = _tabs.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        if (Tabs.SelectedItem is TabPage p) { Tabs.ScrollIntoView(p); Dispatcher.BeginInvoke(p.Activate, System.Windows.Threading.DispatcherPriority.Input); }
    }

    private void Cycle(int d)
    {
        if (_tabs.Count > 0) Tabs.SelectedIndex = (Tabs.SelectedIndex + d + _tabs.Count) % _tabs.Count;
    }

    private void CloseTab_Click(object s, RoutedEventArgs e) => Close((TabPage)((FrameworkElement)s).DataContext);

    private void Tabs_MouseDown(object s, MouseButtonEventArgs e)
    {
        if (e.ChangedButton == MouseButton.Middle && (e.OriginalSource as FrameworkElement)?.DataContext is TabPage t) { Close(t); e.Handled = true; }
    }

    private void Close(TabPage t)
    {
        if (t.State == TabState.Connected && !Dialogs.Ask(this, $"Đóng phiên \"{t.Title}\" đang kết nối?")) return;
        int i = _tabs.IndexOf(t);
        _tabs.Remove(t);
        Host.Children.Remove(t.View);
        t.Dispose();
        if (_tabs.Count == 0) Empty.Visibility = Visibility.Visible;
        else if (Tabs.SelectedItem is null) Tabs.SelectedIndex = Math.Min(i, _tabs.Count - 1);
    }

    private void Multi_Click(object s, RoutedEventArgs e) =>
        MultiBanner.Visibility = MultiButton.IsChecked == true ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Phím gõ từ một tab: gửi cho chính nó, hoặc cho mọi tab SSH khi bật "Gõ nhiều máy".</summary>
    private void Broadcast(SshTab from, string text)
    {
        if (MultiButton.IsChecked != true) { from.Send(text); return; }
        foreach (var t in _tabs.OfType<SshTab>()) t.Send(text);
    }
}
