using System.Text.Json;

namespace DevQNTerm.Core;

public enum HostKeyState { Known, New, Changed }

/// <summary>Ghi nhớ khóa của từng server để phát hiện server bị giả mạo.</summary>
public sealed class KnownHosts(string directory)
{
    private readonly string _path = Path.Combine(directory, "known_hosts.json");
    private readonly Lock _lock = new();

    private Dictionary<string, string> Read() =>
        File.Exists(_path) ? JsonSerializer.Deserialize<Dictionary<string, string>>(File.ReadAllText(_path)) ?? [] : [];

    private static string Key(string host, int port) => $"{host.ToLowerInvariant()}:{port}";

    public HostKeyState Check(string host, int port, string keyType, string sha256)
    {
        lock (_lock)
            return Read().TryGetValue(Key(host, port), out var v)
                ? v == $"{keyType} {sha256}" ? HostKeyState.Known : HostKeyState.Changed
                : HostKeyState.New;
    }

    public void Trust(string host, int port, string keyType, string sha256)
    {
        lock (_lock)
        {
            var all = Read();
            all[Key(host, port)] = $"{keyType} {sha256}";
            Directory.CreateDirectory(directory);
            File.WriteAllText(_path + ".tmp", JsonSerializer.Serialize(all, new JsonSerializerOptions { WriteIndented = true }));
            File.Move(_path + ".tmp", _path, true);
        }
    }
}
