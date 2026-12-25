using System.Collections.ObjectModel;
using System.Text.Json;

namespace DevQNTerm.Core;

/// <summary>Lưu cây phiên vào sessions.json. Không giới hạn số phiên.</summary>
public sealed class SessionStore(string directory)
{
    private static readonly JsonSerializerOptions Json = new() { WriteIndented = true };
    private sealed record Document(int Version, ObservableCollection<SessionNode> Sessions);

    public string FilePath { get; } = Path.Combine(directory, "sessions.json");
    public ObservableCollection<SessionNode> Roots { get; private set; } = [];

    /// <summary>Đọc file; nếu file chính hỏng thì dùng bản .bak. Trả về true nếu đã phải dùng .bak.</summary>
    public bool Load()
    {
        if (!File.Exists(FilePath) && !File.Exists(FilePath + ".bak")) return false;
        try { Roots = Read(FilePath); return false; }
        catch (Exception e) when (e is JsonException or IOException && File.Exists(FilePath + ".bak"))
        {
            Roots = Read(FilePath + ".bak");
            if (File.Exists(FilePath)) File.Copy(FilePath, FilePath + ".hong", true);
            return true;
        }
    }

    private static ObservableCollection<SessionNode> Read(string path) =>
        JsonSerializer.Deserialize<Document>(File.ReadAllText(path), Json)?.Sessions
        ?? throw new JsonException("File phiên rỗng.");

    public void Save()
    {
        Directory.CreateDirectory(directory);
        var tmp = FilePath + ".tmp";
        File.WriteAllText(tmp, JsonSerializer.Serialize(new Document(1, Roots), Json));
        if (File.Exists(FilePath)) File.Replace(tmp, FilePath, FilePath + ".bak");
        else File.Move(tmp, FilePath);
    }

    public IEnumerable<SessionNode> All() => Roots.SelectMany(r => r.Walk());

    /// <summary>Danh sách chứa trực tiếp nút này.</summary>
    public ObservableCollection<SessionNode>? OwnerOf(SessionNode node)
    {
        if (Roots.Contains(node)) return Roots;
        return All().FirstOrDefault(n => n.Children.Contains(node))?.Children;
    }

    /// <summary>Gộp cây phiên vào danh sách: thư mục trùng tên thì dùng chung, phiên đã có thì bỏ qua.</summary>
    public (int Added, int Existing) Merge(IEnumerable<SessionNode> nodes)
    {
        static (NodeKind, string, string, int, string) Key(SessionNode n) => (n.Kind, n.Name, n.Host.ToLowerInvariant(), n.Port, n.User);
        var have = All().Where(n => !n.IsFolder).Select(Key).ToHashSet();
        int added = 0, existing = 0;
        void Into(ObservableCollection<SessionNode> list, IEnumerable<SessionNode> source)
        {
            foreach (var n in source)
            {
                if (!n.IsFolder)
                {
                    if (have.Add(Key(n))) { list.Add(n); added++; } else existing++;
                    continue;
                }
                if (!n.Walk().Any(x => !x.IsFolder)) continue;
                var f = list.FirstOrDefault(x => x.IsFolder && x.Name == n.Name);
                bool isNew = f is null;
                f ??= new() { Kind = NodeKind.Folder, Name = n.Name };
                Into(f.Children, n.Children);
                if (isNew && f.Children.Count > 0) list.Add(f);
            }
        }
        Into(Roots, nodes);
        return (added, existing);
    }

    /// <summary>Chuyển nút vào thư mục (null = gốc). Không cho chuyển thư mục vào chính nó.</summary>
    public bool Move(SessionNode node, SessionNode? folder)
    {
        if (folder is not null && (!folder.IsFolder || node.Walk().Contains(folder))) return false;
        var from = OwnerOf(node);
        var to = folder?.Children ?? Roots;
        if (from is null || ReferenceEquals(from, to)) return false;
        from.Remove(node);
        to.Add(node);
        return true;
    }
}
