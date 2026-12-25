using System.Windows;
using System.Windows.Controls;

namespace DevQNTerm;

public static class Dialogs
{
    public static bool Ask(Window? owner, string text) =>
        (owner is null ? MessageBox.Show(text, "DevQN Term", MessageBoxButton.YesNo, MessageBoxImage.Question)
                       : MessageBox.Show(owner, text, "DevQN Term", MessageBoxButton.YesNo, MessageBoxImage.Question)) == MessageBoxResult.Yes;

    public static string? Input(Window? owner, string label, string value)
    {
        var box = new TextBox { Text = value };
        var w = Build(owner, label, box, null);
        w.Loaded += (_, _) => { box.Focus(); box.SelectAll(); };
        return w.ShowDialog() == true ? box.Text.Trim() : null;
    }

    public static (string Text, bool Save)? Password(Window? owner, string label, bool offerSave)
    {
        var box = new PasswordBox();
        var save = offerSave ? new CheckBox { Content = "Lưu mật khẩu (mã hóa theo tài khoản Windows này)", Margin = new(0, 10, 0, 0) } : null;
        var w = Build(owner, label, box, save);
        w.Loaded += (_, _) => box.Focus();
        return w.ShowDialog() == true ? (box.Password, save?.IsChecked == true) : null;
    }

    private static Window Build(Window? owner, string label, Control input, Control? extra)
    {
        var ok = new Button { Content = "OK", IsDefault = true, MinWidth = 88, Margin = new(0, 0, 8, 0) };
        var cancel = new Button { Content = "Hủy", IsCancel = true, MinWidth = 88 };
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new(0, 18, 0, 0) };
        buttons.Children.Add(ok); buttons.Children.Add(cancel);
        var p = new StackPanel { Margin = new(20) };
        p.Children.Add(new TextBlock { Text = label, TextWrapping = TextWrapping.Wrap, Margin = new(0, 0, 0, 8) });
        p.Children.Add(input);
        if (extra is not null) p.Children.Add(extra);
        p.Children.Add(buttons);
        var w = new Window
        {
            Title = "DevQN Term", Content = p, Width = 420, SizeToContent = SizeToContent.Height, ResizeMode = ResizeMode.NoResize,
            Owner = owner, ShowInTaskbar = false,
            WindowStartupLocation = owner is null ? WindowStartupLocation.CenterScreen : WindowStartupLocation.CenterOwner
        };
        ok.Click += (_, _) => w.DialogResult = true;
        return w;
    }
}
