using System.Text;

namespace DevQNTerm.Core;

/// <summary>
/// Đọc danh sách phiên do người dùng tự lưu/export (.ini, .mxtsessions).
/// Chỉ đọc các mục [Bookmarks*]; không đụng tới mục mật khẩu.
/// </summary>
public static class MobaImporter
{
    public sealed record Result(List<SessionNode> Roots, int Imported, int Skipped);

    public sealed record Candidate(string Path, DateTime Modified, int Sessions);

    /// <summary>
    /// File cấu hình Moba trong các thư mục cho trước, mới sửa nhất đứng đầu.
    /// Bản portable vẫn có thể ghi vào %APPDATA%, còn file cạnh exe là bản cũ.
    /// </summary>
    public static List<Candidate> Find(params string[] directories)
    {
        List<Candidate> found = [];
        foreach (var dir in directories)
        {
            var path = System.IO.Path.Combine(dir, "MobaXterm.ini");
            try { if (File.Exists(path)) found.Add(new(path, File.GetLastWriteTime(path), ImportFile(path).Imported)); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
        return [.. found.Where(c => c.Sessions > 0).OrderByDescending(c => c.Modified)];
    }

    public static Result ImportFile(string path)
    {
        var bytes = File.ReadAllBytes(path);
        string text;
        try { text = new UTF8Encoding(false, true).GetString(bytes); }
        catch (DecoderFallbackException) { text = Encoding.Latin1.GetString(bytes); }
        return Import(text.TrimStart('\uFEFF'));
    }

    public static Result Import(string text)
    {
        List<SessionNode> roots = [];
        int ok = 0, skipped = 0;
        bool inBookmarks = false;
        IList<SessionNode> target = roots;

        foreach (var raw in text.Split('\n'))
        {
            var line = raw.Trim('\r', ' ');
            if (line.StartsWith('['))
            {
                inBookmarks = line.StartsWith("[Bookmarks", StringComparison.OrdinalIgnoreCase);
                target = roots;
                continue;
            }
            if (!inBookmarks) continue;
            if (line.StartsWith("SubRep=", StringComparison.OrdinalIgnoreCase))
            {
                target = Folder(roots, line[7..]);
                continue;
            }
            if (line.StartsWith("ImgNum=", StringComparison.OrdinalIgnoreCase)) continue;

            // Dạng: Tên=#109#0%host%22%user%...
            int at = line.IndexOf("=#", StringComparison.Ordinal);
            if (at <= 0) { at = line.IndexOf("= #", StringComparison.Ordinal); if (at <= 0) continue; }
            var name = line[..at].Trim();
            var parts = line[(at + 1)..].Trim().Split('#', 4);
            var f = parts.Length >= 3 ? parts[2].Split('%') : [];
            NodeKind? kind = f.Length >= 4 ? f[0] switch { "0" => NodeKind.Ssh, "4" => NodeKind.Rdp, _ => null } : null;
            if (kind is null || f[1].Trim() == "") { skipped++; continue; }

            var user = f[3].Trim();
            if (user.StartsWith('<') || user.StartsWith('[')) user = "";
            target.Add(new SessionNode
            {
                Kind = kind.Value, Name = name, Host = f[1].Trim(), User = user,
                Port = int.TryParse(f[2], out var p) && p is > 0 and < 65536 ? p : SessionNode.DefaultPort(kind.Value)
            });
            ok++;
        }
        return new(roots, ok, skipped);
    }

    private static IList<SessionNode> Folder(IList<SessionNode> roots, string path)
    {
        var level = roots;
        foreach (var part in path.Split('\\', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var f = level.FirstOrDefault(n => n.IsFolder && n.Name == part);
            if (f is null) level.Add(f = new SessionNode { Kind = NodeKind.Folder, Name = part });
            level = f.Children;
        }
        return level;
    }
}
