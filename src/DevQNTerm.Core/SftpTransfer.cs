using Renci.SshNet;
using Renci.SshNet.Sftp;

namespace DevQNTerm.Core;

/// <summary>Tải lên, tải xuống và xóa, kể cả thư mục. Không đi theo symlink khi duyệt thư mục.</summary>
public static class SftpTransfer
{
    private static readonly HashSet<string> Reserved = new(StringComparer.OrdinalIgnoreCase)
    {
        "CON","PRN","AUX","NUL","COM1","COM2","COM3","COM4","COM5","COM6","COM7","COM8","COM9",
        "LPT1","LPT2","LPT3","LPT4","LPT5","LPT6","LPT7","LPT8","LPT9"
    };

    /// <summary>Tên do server gửi về không đáng tin: đổi thành tên file Windows hợp lệ, không thoát khỏi thư mục đích.</summary>
    public static string SafeName(string remote)
    {
        var s = new string([.. remote.Select(c => c < 32 || "<>:\"/\\|?*".Contains(c) ? '_' : c)]).TrimEnd('.', ' ');
        if (s == "") s = "_";
        return Reserved.Contains(s.Split('.')[0]) ? "_" + s : s;
    }

    private sealed class Reporter<T>(Action<T> run) : IProgress<T> { public void Report(T value) => run(value); }

    public static string Join(string dir, string name) => dir.TrimEnd('/') + "/" + name;

    public static string Parent(string path)
    {
        var p = path.TrimEnd('/');
        int i = p.LastIndexOf('/');
        return i <= 0 ? "/" : p[..i];
    }

    public static void Download(SftpClient c, string remote, bool isDir, string local, Action<string> status, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (isDir)
        {
            Directory.CreateDirectory(local);
            foreach (var f in List(c, remote).Where(f => !f.IsSymbolicLink))
                Download(c, f.FullName, f.IsDirectory, Path.Combine(local, SafeName(f.Name)), status, ct);
            return;
        }
        var part = local + ".part";
        try
        {
            using (var s = File.Create(part))
                c.DownloadFileAsync(remote, s, new Reporter<DownloadFileProgressReport>(r => status($"↓ {Path.GetFileName(local)}  {Size((long)r.TotalBytesDownloaded)}")), ct).GetAwaiter().GetResult();
            File.Move(part, local, true);
        }
        finally { if (File.Exists(part)) File.Delete(part); }
    }

    public static void Upload(SftpClient c, string local, string remoteDir, Action<string> status, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var target = Join(remoteDir, Path.GetFileName(local.TrimEnd('\\', '/')));
        if (Directory.Exists(local))
        {
            if (!c.Exists(target)) c.CreateDirectory(target);
            foreach (var e in Directory.EnumerateFileSystemEntries(local)) Upload(c, e, target, status, ct);
            return;
        }
        UploadFile(c, local, target, status, ct);
    }

    public static void UploadFile(SftpClient c, string local, string target, Action<string> status, CancellationToken ct)
    {
        using var s = new FileStream(local, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
        // Tiến độ có thể báo muộn, sau khi file đã đóng: lấy cỡ file trước, không đụng tới stream trong hàm báo
        var total = Size(s.Length);
        c.UploadFileAsync(s, target, true, new Reporter<UploadFileProgressReport>(r => status($"↑ {Path.GetFileName(local)}  {Size((long)r.TotalBytesUploaded)} / {total}")), ct).GetAwaiter().GetResult();
    }

    public static void Delete(SftpClient c, string path, bool isDir, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (!isDir) { c.DeleteFile(path); return; }
        foreach (var f in List(c, path)) Delete(c, f.FullName, f.IsDirectory && !f.IsSymbolicLink, ct);
        c.DeleteDirectory(path);
    }

    public static List<ISftpFile> List(SftpClient c, string dir) =>
        [.. c.ListDirectory(dir).Where(f => f.Name is not "." and not "..")
            .OrderByDescending(f => f.IsDirectory).ThenBy(f => f.Name, StringComparer.OrdinalIgnoreCase)];

    public static string Size(long n) => n switch
    {
        < 1024 => $"{n} B",
        < 1024 * 1024 => $"{n / 1024.0:0.#} KB",
        < 1024L * 1024 * 1024 => $"{n / 1048576.0:0.#} MB",
        _ => $"{n / 1073741824.0:0.##} GB"
    };
}
