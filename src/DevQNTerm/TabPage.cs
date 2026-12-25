using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Windows;
using System.Windows.Media;
using DevQNTerm.Core;

namespace DevQNTerm;

public enum TabState { Connecting, Connected, Closed }

/// <summary>Phần chung của tab SSH và tab RDP.</summary>
public abstract class TabPage(SessionNode session) : INotifyPropertyChanged, IDisposable
{
    private TabState _state;
    public SessionNode Session { get; } = session;
    public string Title => Session.Name;
    public abstract FrameworkElement View { get; }

    public TabState State { get => _state; protected set { _state = value; Changed(); Changed(nameof(Dot)); } }
    public Brush Dot => State switch { TabState.Connected => Brushes.MediumAquamarine, TabState.Connecting => Brushes.Goldenrod, _ => Brushes.IndianRed };

    /// <summary>Gọi khi tab được chọn.</summary>
    public abstract void Activate();
    public abstract void Dispose();

    public event Action<int>? SwitchTab;
    protected void RaiseSwitch(int d) => SwitchTab?.Invoke(d);

    public event PropertyChangedEventHandler? PropertyChanged;
    protected void Changed([CallerMemberName] string? p = null) => PropertyChanged?.Invoke(this, new(p));
}
