using System.Text;
using Renci.SshNet;
using Renci.SshNet.Common;

namespace DevQNTerm.Core;

public sealed record SshOptions(string Host, int Port, string User, string? Password, string? KeyPath);

/// <summary>Câu hỏi cho người dùng, luôn được gọi từ luồng nền.</summary>
public interface ISshPrompts
{
    bool ConfirmHostKey(HostKeyState state, string host, string keyType, string sha256);
    /// <summary>Trả lời câu hỏi của server (OTP...). Trả null để hủy.</summary>
    string? Answer(string question, bool echo);
}

/// <summary>Một kết nối SSH có terminal và SFTP.</summary>
public sealed class SshConnection(SshOptions options, KnownHosts hosts, ISshPrompts prompts) : IDisposable
{
    private SshClient? _ssh;
    private SftpClient? _sftp;
    private ShellStream? _shell;
    private readonly Lock _writeLock = new();
    private readonly Lock _sftpLock = new();
    private volatile bool _disposed;

    /// <summary>Dữ liệu từ server. Handler chặn lại thì việc đọc cũng dừng theo.</summary>
    public event Action<byte[]>? Data;
    public event Action<string?>? Closed;

    private ConnectionInfo BuildInfo()
    {
        List<AuthenticationMethod> auth = [];
        if (!string.IsNullOrWhiteSpace(options.KeyPath))
        {
            var key = string.IsNullOrEmpty(options.Password)
                ? new PrivateKeyFile(options.KeyPath)
                : new PrivateKeyFile(options.KeyPath, options.Password);
            auth.Add(new PrivateKeyAuthenticationMethod(options.User, key));
        }
        else
        {
            auth.Add(new PasswordAuthenticationMethod(options.User, options.Password ?? ""));
        }

        var kb = new KeyboardInteractiveAuthenticationMethod(options.User);
        bool passwordUsed = false;
        kb.AuthenticationPrompt += (_, e) =>
        {
            foreach (var p in e.Prompts)
            {
                if (!passwordUsed && string.IsNullOrWhiteSpace(options.KeyPath) && options.Password is { Length: > 0 }
                    && p.Request.Contains("password", StringComparison.OrdinalIgnoreCase))
                {
                    passwordUsed = true;
                    p.Response = options.Password;
                }
                else p.Response = prompts.Answer(p.Request, p.IsEchoed) ?? "";
            }
        };
        auth.Add(kb);
        return new ConnectionInfo(options.Host, options.Port, options.User, [.. auth]) { Timeout = TimeSpan.FromSeconds(20) };
    }

    private void CheckKey(object? sender, HostKeyEventArgs e)
    {
        var state = hosts.Check(options.Host, options.Port, e.HostKeyName, e.FingerPrintSHA256);
        if (state == HostKeyState.Known) { e.CanTrust = true; return; }
        e.CanTrust = prompts.ConfirmHostKey(state, $"{options.Host}:{options.Port}", e.HostKeyName, e.FingerPrintSHA256);
        if (e.CanTrust) hosts.Trust(options.Host, options.Port, e.HostKeyName, e.FingerPrintSHA256);
    }

    public void Connect(uint cols, uint rows)
    {
        _ssh = new SshClient(BuildInfo()) { KeepAliveInterval = TimeSpan.FromSeconds(30) };
        _ssh.HostKeyReceived += CheckKey;
        _ssh.Connect();
        _shell = _ssh.CreateShellStream("xterm-256color", cols, rows, 0, 0, 65536);
        new Thread(ReadLoop) { IsBackground = true, Name = "ssh-read" }.Start();
    }

    private void ReadLoop()
    {
        string? error = null;
        string? sshError = null;
        _ssh!.ErrorOccurred += (_, e) => sshError = e.Exception.Message;
        try
        {
            var buf = new byte[32768];
            int n;
            while ((n = _shell!.Read(buf, 0, buf.Length)) > 0) Data?.Invoke(buf[..n]);
        }
        catch (ObjectDisposedException) { }
        catch (Exception e) { error = e.Message; }
        if (!_disposed) Closed?.Invoke(error ?? sshError);
    }

    public bool IsConnected => !_disposed && _ssh?.IsConnected == true;

    public void Send(byte[] data)
    {
        lock (_writeLock)
        {
            if (_disposed || _shell is null) return;
            _shell.Write(data, 0, data.Length);
            _shell.Flush();
        }
    }

    public void Send(string text) => Send(Encoding.UTF8.GetBytes(text));

    public void Resize(uint cols, uint rows)
    {
        if (_disposed || _shell is null || cols == 0 || rows == 0) return;
        try { _shell.ChangeWindowSize(cols, rows, 0, 0); }
        catch (Exception e) when (e is ObjectDisposedException or SshException) { }
    }

    /// <summary>Kết nối SFTP riêng, mở khi cần và tự mở lại nếu bị rớt.</summary>
    public SftpClient Sftp()
    {
        lock (_sftpLock)
        {
            ObjectDisposedException.ThrowIf(_disposed, this);
            if (_sftp?.IsConnected == true) return _sftp;
            _sftp?.Dispose();
            var c = new SftpClient(BuildInfo()) { KeepAliveInterval = TimeSpan.FromSeconds(30) };
            c.HostKeyReceived += CheckKey;
            try { c.Connect(); } catch { c.Dispose(); throw; }
            return _sftp = c;
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        try { _shell?.Dispose(); } catch { }
        try { _ssh?.Dispose(); } catch { }
        try { _sftp?.Dispose(); } catch { }
    }
}
