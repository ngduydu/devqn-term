# Changelog

## 1.10.0

- Undo for servers: what you replace, edit, rename or delete over SFTP or FTP is kept, and a whole upload goes back with
  one click. You see what will happen first, files that someone changed since are left alone, and an undo can be undone.
  Nothing is installed on the server
- Earlier versions of a file: compare them with the present one, or save them
- The kept copies are encrypted with a key in the keychain of your system
- FTP sessions without encryption say so
- VNC gets what you copied only when you paste, not whenever its window has the focus
- The page of the app can only ask for the passwords of VNC sessions, which it needs. All others stay in the backend
- On macOS and Linux, only you can open the data folder

## 1.9.0

- Tunnels work without opening a session: one window lists the tunnels of every server, and each one starts with a
  click on a connection of its own
- The form shows the way the traffic takes, from this computer through the SSH server to the service, and the address to
  type into other programs
- Tunnels have names, connect again on their own after the connection drops, and can start together with the app
- F5, Ctrl+R and other browser keys no longer reload the whole app and drop its connections. Connections left behind by
  a page that is gone are closed
- The bar under a terminal says that its numbers are about the server, and explains them

## 1.8.0

- The path box has an arrow that lists the folders opened recently
- Saving in the built-in editor keeps the byte order mark of a file. PowerShell scripts and other Windows files with
  accents broke without it
- VNC: copy and paste text in both directions, full screen, and servers that ask for a user name. Cancelling the
  password closes the connection
- Telnet shows what you type when the server does not, and Enter works with services that are not Telnet
- Tunnels can be edited. An empty port on this computer means the same port as the target, and a second tab of a session
  no longer complains that its tunnels are already open
- New sessions can be saved and connected with one click
- Settings: browse for the editor, and open the data folder
- Run on many servers: filter the list, start with the selected sessions, stop, and choose the user name
- SSH keys: install a key you already have, and use it for the session right away
- Wake-on-LAN goes out through every network card
- "Always start in these folders" also works in tabs opened with "Open files only"
- The app remembers the size of the terminal text and of the files next to it

## 1.7.1

- F4 on a file of this computer opens the editor chosen in Settings too, as on a server

## 1.7.0

- The path box remembers the last 20 folders of this computer and of each server. Clear it to pick one, type to search
  them, or press the down arrow

## 1.6.1

- F4 on a server file opens the editor chosen in Settings. Without one it opens the built-in editor, as before

## 1.6.0

- FTP works on networks with several internet lines, where every connection may leave with another address. Refused or
  cut data connections are tried again on their own, and transfers continue where they stopped
- FTP sessions really use the jump host that is set for them. Everything then goes through one SSH connection
- Long FTP transfers and idle sessions are less likely to be dropped by routers
- Opening folders over FTP and SFTP takes about half the requests, and folders seen before show at once
- File lists have a ".." row that goes to the parent folder
- Many tabs: scroll the tab bar with the wheel or its arrows, or pick a tab from the list at the end of the bar
- Close all tabs, with one question instead of one for each tab
- RDP logs: one file per day, deleted after 7 days

## 1.5.0

- RDP on Windows: every shortcut goes to the server while its screen has the focus, also the Windows key, Alt+Tab,
  Alt+F4, Ctrl+Esc and Print Screen. A button above the screen gives them back to this computer
- RDP: Vietnamese keyboards such as UniKey and EVKey work, and so does every program that types characters
- RDP on Windows: copy and paste files and folders in both directions, or drop them from Explorer on the screen
- RDP: text copied in a terminal of the app can be pasted on the server
- RDP: holding Alt or the Windows key no longer counts as pressing it again and again
- RDP: Ctrl+Alt+End sends Ctrl+Alt+Del, and Num Lock and Caps Lock match this computer

## 1.4.0

- RDP pictures are put together in memory and shown as whole frames. Before, every small piece was drawn on its own and
  waited for the window, which looked like constant refreshing
- RDP uses the modern graphics channel, skips areas that did not really change, and never waits for the window
- RDP: data of the sound, clipboard and graphics channels that arrives while the screen size changes is no longer lost.
  Losing it could leave a black screen when sound was on
- One RDP engine, the one built into the app. The Remote Desktop control of Windows and its buttons are gone

## 1.3.1

- Built-in RDP engine: changing the window size or going full screen no longer ends the connection, and compressed messages of the server no longer break sign-in or the picture
- RDP: a server that stops answering during sign-in no longer leaves a black tab. After 25 seconds the app tries another way, and the log names the step
- The window title shows the version

## 1.3.0

- RDP uses the engine built into the app by default, now with sound and the mouse pointers of the server. The control of Windows is optional, and is tried automatically if the built-in engine cannot connect or shows no picture
- Windows: checking for a black screen no longer freezes the app for ten seconds, and signing in no longer changes the resolution again
- Select several sessions with Ctrl, Shift or Ctrl+A, then connect, move, group or delete them together. Arrow keys work in the list
- Auto upload: files saved in a local folder go to the server right away, over SFTP or FTP
- A release build opens a real Remote Desktop session on Windows Server and fails if there is no picture

## 1.2.1

- FTP works with servers behind NAT, servers that require TLS, implicit TLS on port 990, active mode only, and servers that want data connections to resume the TLS session
- FTP finds a working way to transfer when it connects, shows the answer of the server, and no longer calls every refusal a wrong password
- A refused FTP password is asked again instead of failing with the saved one forever
- FTP transfers work with servers that allow a single connection; idle connections that a router dropped are noticed quickly

## 1.2.0

- Windows: new container for the RDP control, which must now have its own window inside the tab
- Windows: if the RDP control still shows no picture, the app notices and goes on with the built-in engine. A button changes the engine by hand
- Built-in RDP engine: sign-in no longer fails with "RSA public key modulus is shorter than 512 bits"
- RDP: the resolution is no longer changed during sign-in; a small log without addresses or names helps with bug reports
- SSH: the welcome text of the server is always shown. The file panel could swallow it
- File servers for HTTP, FTP and TFTP that share a folder of this computer, without a time limit
- Master password that encrypts the saved passwords

## 1.1.0

- File manager with two panels for SFTP, FTP and SSH sessions, also between two servers
- Transfer queue: parallel files, pause, resume after a lost connection, speed limit, choices for existing files
- Show differences, synchronize folders, compare and merge text files, search, bookmarks, permissions for whole trees
- Edit server files in another program with automatic upload; syntax colors in the built-in editor
- Home page, toolbar names, terminal menu, colored errors and addresses, tabs can be renamed, colored and dragged
- Windows: RDP no longer opens a separate window and leaves the tab black. Full screen now stays inside the app
- Reconnecting from the tab menu works again

## 1.0.0

- RDP uses the control built into Windows; IronRDP on macOS and Linux
- New session types: FTP/FTPS, VNC, Telnet, serial, local shells
- Tunnels, jump hosts, X11 forwarding, session logs, automatic reconnect
- Server load bar, split panes, command palette, snippets, one command on many servers
- Import from 14 tools and formats
- English and Vietnamese, light and dark appearance

## 0.2.0

- Rewritten with Rust, Tauri and Svelte for Windows, macOS and Linux

## 0.1.0

- First version, for Windows only
