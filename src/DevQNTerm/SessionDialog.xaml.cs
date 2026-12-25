using System.Windows;
using DevQNTerm.Core;

namespace DevQNTerm;

public partial class SessionDialog : Window
{
    private readonly SessionNode _node;
    private bool _ready;

    public SessionDialog(SessionNode node)
    {
        _node = node;
        InitializeComponent();
        Title = node.Host == "" ? "Phiên mới" : "Sửa phiên";
        NameBox.Text = node.Name; HostBox.Text = node.Host; PortBox.Text = node.Port.ToString();
        UserBox.Text = node.User; KeyBox.Text = node.KeyPath; NoteBox.Text = node.Note;
        bool saved = node.Secret is not null;
        Forget.Visibility = saved ? Visibility.Visible : Visibility.Collapsed;
        PassHint.Text = saved ? "Đã lưu mật khẩu. Để trống nếu không đổi." : "Để trống thì app hỏi mỗi lần kết nối.";
        (node.Kind == NodeKind.Rdp ? Rdp : Ssh).IsChecked = true;
        _ready = true;
        ShowKind();
        Loaded += (_, _) => HostBox.Focus();
    }

    private NodeKind Kind => Rdp.IsChecked == true ? NodeKind.Rdp : NodeKind.Ssh;

    private void Kind_Checked(object s, RoutedEventArgs e)
    {
        if (!_ready) return;
        var other = Kind == NodeKind.Rdp ? NodeKind.Ssh : NodeKind.Rdp;
        if (PortBox.Text.Trim() == SessionNode.DefaultPort(other).ToString()) PortBox.Text = SessionNode.DefaultPort(Kind).ToString();
        ShowKind();
    }

    private void ShowKind()
    {
        KeyPanel.Visibility = Kind == NodeKind.Ssh ? Visibility.Visible : Visibility.Collapsed;
        PassLabel.Text = Kind == NodeKind.Ssh ? "Mật khẩu (hoặc passphrase của private key)" : "Mật khẩu";
    }

    private void Browse_Click(object s, RoutedEventArgs e)
    {
        var d = new Microsoft.Win32.OpenFileDialog { Title = "Chọn private key" };
        if (d.ShowDialog(this) == true) KeyBox.Text = d.FileName;
    }

    private void Save_Click(object s, RoutedEventArgs e)
    {
        var host = HostBox.Text.Trim();
        if (host == "") { Error.Text = "Chưa nhập host."; HostBox.Focus(); return; }
        if (!int.TryParse(PortBox.Text.Trim(), out var port) || port is < 1 or > 65535) { Error.Text = "Port phải là số từ 1 đến 65535."; PortBox.Focus(); return; }
        _node.Kind = Kind;
        _node.Host = host; _node.Port = port; _node.User = UserBox.Text.Trim();
        _node.Name = NameBox.Text.Trim() is { Length: > 0 } n ? n : host;
        _node.KeyPath = Kind == NodeKind.Ssh ? KeyBox.Text.Trim().Trim('"') : "";
        _node.Note = NoteBox.Text.Trim();
        if (PassBox.Password != "") _node.Secret = Secret.Protect(PassBox.Password);
        else if (Forget.IsChecked == true) _node.Secret = null;
        DialogResult = true;
    }
}
