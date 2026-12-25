using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Windows;
using DevQNTerm.Core;

namespace DevQNTerm;

public partial class App : Application
{
    /// <summary>Có thư mục "data" cạnh file exe thì chạy kiểu portable, không thì dùng %APPDATA%.</summary>
    public static string DataDir { get; } = Directory.Exists(Path.Combine(AppContext.BaseDirectory, "data"))
        ? Path.Combine(AppContext.BaseDirectory, "data")
        : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "DevQNTerm");

    public static SessionStore Store { get; } = new(DataDir);
    public static KnownHosts Hosts { get; } = new(DataDir);

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        DispatcherUnhandledException += (_, a) =>
        {
            a.Handled = true;
            Log(a.Exception);
            MessageBox.Show(a.Exception.Message, "DevQN Term gặp lỗi", MessageBoxButton.OK, MessageBoxImage.Error);
        };
        try
        {
            if (Store.Load())
                MessageBox.Show("File phiên bị hỏng nên đã mở bản sao lưu gần nhất. File hỏng được giữ lại với đuôi .hong.", "DevQN Term");
        }
        catch (Exception x)
        {
            // Không chạy tiếp, để không ghi đè dữ liệu người dùng bằng danh sách rỗng
            MessageBox.Show($"Không đọc được danh sách phiên:\n{Store.FilePath}\n\n{x.Message}", "DevQN Term", MessageBoxButton.OK, MessageBoxImage.Error);
            Shutdown(1);
            return;
        }
        MainWindow = new MainWindow();
        MainWindow.Show();
    }

    public static void Log(Exception x)
    {
        try { Directory.CreateDirectory(DataDir); File.AppendAllText(Path.Combine(DataDir, "loi.log"), $"{DateTime.Now:s} {x}\n\n"); }
        catch (IOException) { }
    }
}

/// <summary>Mã hóa mật khẩu bằng DPAPI: chỉ đúng tài khoản Windows này trên máy này giải mã được.</summary>
public static class Secret
{
    public static string? Protect(string? s) => string.IsNullOrEmpty(s) ? null
        : Convert.ToBase64String(ProtectedData.Protect(Encoding.UTF8.GetBytes(s), null, DataProtectionScope.CurrentUser));

    public static string? Reveal(string? s)
    {
        if (string.IsNullOrEmpty(s)) return null;
        try { return Encoding.UTF8.GetString(ProtectedData.Unprotect(Convert.FromBase64String(s), null, DataProtectionScope.CurrentUser)); }
        catch (Exception e) when (e is CryptographicException or FormatException) { return null; } // chép từ máy khác sang: hỏi lại mật khẩu
    }
}
