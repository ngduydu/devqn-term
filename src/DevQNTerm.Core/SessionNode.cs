using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Text.Json.Serialization;

namespace DevQNTerm.Core;

[JsonConverter(typeof(JsonStringEnumConverter<NodeKind>))]
public enum NodeKind { Folder, Ssh, Rdp }

/// <summary>Một nút trong cây phiên: thư mục hoặc phiên kết nối.</summary>
public sealed class SessionNode : INotifyPropertyChanged
{
    private string _name = "";
    private string _host = "";
    private bool _isExpanded = true;

    public Guid Id { get; set; } = Guid.NewGuid();
    public NodeKind Kind { get; set; }
    public string Name { get => _name; set { _name = value; Changed(); } }
    public string Host { get => _host; set { _host = value; Changed(); Changed(nameof(Tip)); } }
    public int Port { get; set; }
    public string User { get; set; } = "";
    /// <summary>Mật khẩu đã mã hóa, hoặc null nếu không lưu.</summary>
    public string? Secret { get; set; }
    public string KeyPath { get; set; } = "";
    public string Note { get; set; } = "";
    public bool IsExpanded { get => _isExpanded; set { _isExpanded = value; Changed(); } }
    public ObservableCollection<SessionNode> Children { get; set; } = [];

    [JsonIgnore] public string Tip => Kind == NodeKind.Folder ? Name : $"{User}{(User == "" ? "" : "@")}{Host}:{Port}";
    [JsonIgnore] public bool IsFolder => Kind == NodeKind.Folder;

    public static int DefaultPort(NodeKind k) => k == NodeKind.Rdp ? 3389 : 22;

    public SessionNode Clone(string name)
    {
        var c = new SessionNode
        {
            Kind = Kind, Name = name, Host = Host, Port = Port, User = User,
            Secret = Secret, KeyPath = KeyPath, Note = Note, IsExpanded = IsExpanded
        };
        foreach (var child in Children) c.Children.Add(child.Clone(child.Name));
        return c;
    }

    /// <summary>Nút này và mọi nút con cháu.</summary>
    public IEnumerable<SessionNode> Walk()
    {
        yield return this;
        foreach (var c in Children)
            foreach (var n in c.Walk()) yield return n;
    }

    public event PropertyChangedEventHandler? PropertyChanged;
    private void Changed([CallerMemberName] string? p = null) => PropertyChanged?.Invoke(this, new(p));
}
