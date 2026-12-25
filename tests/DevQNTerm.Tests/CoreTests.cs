using System.Text;
using DevQNTerm.Core;
using Xunit;

namespace DevQNTerm.Tests;

public class CoreTests
{
    private static string Tmp() => Directory.CreateTempSubdirectory("dqt").FullName;

    [Fact]
    public void Store_keeps_more_than_12_sessions_and_nested_folders()
    {
        var dir = Tmp();
        var s = new SessionStore(dir);
        var folder = new SessionNode { Kind = NodeKind.Folder, Name = "Server" };
        s.Roots.Add(folder);
        for (int i = 0; i < 500; i++) folder.Children.Add(new() { Kind = NodeKind.Ssh, Name = $"may {i}", Host = "h", Port = 22 });
        s.Save(); s.Save();
        var t = new SessionStore(dir);
        Assert.False(t.Load());
        Assert.Equal(501, t.All().Count());
    }

    [Fact]
    public void Store_falls_back_to_backup_when_file_is_broken()
    {
        var dir = Tmp();
        var s = new SessionStore(dir);
        s.Roots.Add(new() { Kind = NodeKind.Ssh, Name = "a" });
        s.Save(); s.Save();
        File.WriteAllText(s.FilePath, "{hỏng");
        var t = new SessionStore(dir);
        Assert.True(t.Load());
        Assert.Single(t.Roots);
    }

    [Fact]
    public void Move_refuses_folder_into_itself()
    {
        var s = new SessionStore(Tmp());
        var a = new SessionNode { Kind = NodeKind.Folder, Name = "a" };
        var b = new SessionNode { Kind = NodeKind.Folder, Name = "b" };
        a.Children.Add(b); s.Roots.Add(a);
        Assert.False(s.Move(a, b));
        Assert.True(s.Move(b, null));
        Assert.Equal(2, s.Roots.Count);
    }

    [Fact]
    public void Import_reads_ssh_and_rdp_skips_others_and_never_reads_passwords()
    {
        var r = MobaImporter.Import("""
            [Bookmarks]
            SubRep=
            ImgNum=42
            web 01=#109#0%10.0.0.1%2222%root%%-1%-1#MobaFont%10#0#
            [Bookmarks_1]
            SubRep=Cong ty\DB
            ImgNum=41
            sql= #91#4%10.0.0.2%3389%admin%0#MobaFont%10#0#
            ftp=#130#6%10.0.0.3%21%x%0#MobaFont#0#
            [Passwords]
            root@10.0.0.1=#109#0%secret%22%secret%
            """);
        Assert.Equal(2, r.Imported);
        Assert.Equal(1, r.Skipped);
        Assert.Equal(("10.0.0.1", 2222, "root"), (r.Roots[0].Host, r.Roots[0].Port, r.Roots[0].User));
        Assert.Equal(NodeKind.Rdp, r.Roots[1].Children[0].Children[0].Kind);
    }

    [Fact]
    public void Find_prefers_newest_file_and_merge_does_not_duplicate()
    {
        string old = Tmp(), live = Tmp();
        File.WriteAllText(Path.Combine(old, "MobaXterm.ini"), "[Bookmarks]\na=#109#0%1.1.1.1%22%u%");
        File.WriteAllBytes(Path.Combine(live, "MobaXterm.ini"), Encoding.Latin1.GetBytes(
            "[Bookmarks]\r\nSubRep=\r\n[Bookmarks_1]\r\nSubRep=work\r\n[Bookmarks_2]\r\nSubRep=work\\win\r\n12 - Phòng= #91#4%2.2.2.2%3389%u%\r\n40= #91#4%2.2.2.3%3399%u%\r\n"));
        File.SetLastWriteTime(Path.Combine(old, "MobaXterm.ini"), DateTime.Now.AddYears(-1));
        var c = MobaImporter.Find(old, live, "/khong/co");
        Assert.Equal([2, 1], c.Select(x => x.Sessions));
        var s = new SessionStore(Tmp());
        Assert.Equal((2, 0), s.Merge(MobaImporter.ImportFile(c[0].Path).Roots));
        Assert.Equal((0, 2), s.Merge(MobaImporter.ImportFile(c[0].Path).Roots));
        Assert.Equal("12 - Phòng", s.Roots.Single().Children.Single().Children[0].Name);
    }

    [Theory]
    [InlineData("..", "_")]
    [InlineData("..\\..\\evil.exe", ".._.._evil.exe")]
    [InlineData("nul.txt", "_nul.txt")]
    [InlineData("ổ cứng.log", "ổ cứng.log")]
    public void SafeName_cannot_escape_folder(string input, string expected) => Assert.Equal(expected, SftpTransfer.SafeName(input));

    [Fact]
    public void KnownHosts_detects_changed_key()
    {
        var k = new KnownHosts(Tmp());
        Assert.Equal(HostKeyState.New, k.Check("H", 22, "ed", "x"));
        k.Trust("H", 22, "ed", "x");
        Assert.Equal(HostKeyState.Known, k.Check("h", 22, "ed", "x"));
        Assert.Equal(HostKeyState.Changed, k.Check("h", 22, "ed", "y"));
    }
}

/// <summary>Chạy với server SSH thật. Bỏ qua nếu không đặt DQT_SSH=user@host:port và DQT_KEY.</summary>
public class LiveSshTests
{
    private sealed class Yes(bool trust = true) : ISshPrompts
    {
        public bool ConfirmHostKey(HostKeyState s, string h, string t, string f) => trust;
        public string? Answer(string q, bool e) => null;
    }

    private static SshOptions? Options()
    {
        var t = Environment.GetEnvironmentVariable("DQT_SSH");
        if (t is null) return null;
        var u = new Uri("ssh://" + t);
        return new(u.Host, u.Port, u.UserInfo, null, Environment.GetEnvironmentVariable("DQT_KEY"));
    }

    [Fact]
    public void Shell_resize_and_close()
    {
        if (Options() is not { } o) return;
        using var c = new SshConnection(o, new KnownHosts(Directory.CreateTempSubdirectory().FullName), new Yes());
        var sb = new StringBuilder();
        var closed = new ManualResetEventSlim();
        c.Data += d => { lock (sb) sb.Append(Encoding.UTF8.GetString(d)); };
        c.Closed += _ => closed.Set();
        c.Connect(80, 24);
        c.Resize(133, 41);
        Thread.Sleep(500);
        c.Send("stty size; echo tiếng-Việt; seq 1 20000 | tail -1; exit\n");
        Assert.True(closed.Wait(10000));
        lock (sb) { Assert.Contains("41 133", sb.ToString()); Assert.Contains("tiếng-Việt", sb.ToString()); Assert.Contains("20000", sb.ToString()); }
    }

    [Fact]
    public void Rejected_host_key_blocks_connection()
    {
        if (Options() is not { } o) return;
        using var c = new SshConnection(o, new KnownHosts(Directory.CreateTempSubdirectory().FullName), new Yes(false));
        Assert.ThrowsAny<Exception>(() => c.Connect(80, 24));
    }

    [Fact]
    public void Sftp_folder_round_trip()
    {
        if (Options() is not { } o) return;
        using var c = new SshConnection(o, new KnownHosts(Directory.CreateTempSubdirectory().FullName), new Yes());
        var src = Directory.CreateTempSubdirectory("dqtsrc").FullName;
        Directory.CreateDirectory(Path.Combine(src, "tep"));
        var data = new byte[3_000_000]; Random.Shared.NextBytes(data);
        File.WriteAllBytes(Path.Combine(src, "tep", "ảnh.bin"), data);
        var remote = Directory.CreateTempSubdirectory("dqtremote").FullName;
        var s = c.Sftp();
        SftpTransfer.Upload(s, src, remote, _ => { }, default);
        var up = SftpTransfer.Join(remote, Path.GetFileName(src));
        var back = Path.Combine(Directory.CreateTempSubdirectory().FullName, "ve");
        SftpTransfer.Download(s, up, true, back, _ => { }, default);
        Assert.Equal(data, File.ReadAllBytes(Path.Combine(back, "tep", "ảnh.bin")));
        using var stop = new CancellationTokenSource();
        Assert.ThrowsAny<OperationCanceledException>(() => SftpTransfer.UploadFile(s, Path.Combine(src, "tep", "ảnh.bin"), up + "/dung.bin", _ => stop.Cancel(), stop.Token));
        Thread.Sleep(500);
        Assert.Single(SftpTransfer.List(c.Sftp(), up + "/tep"));
        SftpTransfer.Delete(s, up, true, default);
        Assert.False(s.Exists(up));
    }
}
