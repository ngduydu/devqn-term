# DevQN Term

One window for every server: SSH, RDP, SFTP, FTP, VNC, Telnet, serial and local terminals.
Free, open source (MIT), with no session limit. For Windows, macOS and Linux.

[Tiếng Việt](README.vi.md)

![DevQN Term with an SSH session, its files and the server's load](docs/screenshot.png)

![The file manager with this computer on the left, a server on the right and the transfer queue below](docs/files.png)

## Features

**Sessions**
- Unlimited sessions in folders, with drag and drop, colors (mark production in red) and notes
- Quick connect: type `root@10.0.0.5`, `rdp:admin@10.0.0.6`, `vnc:10.0.0.7:5901`
- `Ctrl+Shift+P` finds sessions, open tabs and commands, also without typing accents
- Home page with the sessions used last; rename, color and drag tabs
- Colors errors, warnings and addresses in the terminal output
- Split the window into 2 or 4 panes; tabs from last time come back

**SSH**
- Passwords, private keys (OpenSSH, PEM, PPK), an SSH agent, jump hosts, automatic reconnect
- File panel next to the terminal that can follow the terminal's folder
- CPU, memory, disk and network bar, with nothing installed on the server
- Tunnels: local, remote and SOCKS5
- Type into every SSH tab at once, or run one command on many servers and compare the output
- Snippets with `{{questions}}`, and recording of what you type
- X11 forwarding, session logs, key generation and installation on a server

**File manager** (SFTP, FTP, FTPS, and every SSH session)
- Two panels like FileZilla: this computer and the server, or **two servers side by side** with direct copies between them
- Drag and drop, also from the desktop; background queue with speed, time left, pause, parallel files and a speed limit
- Interrupted transfers continue where they stopped, also after the connection was lost
- Existing files: ask, replace, replace if newer, resume, keep both or skip
- Show differences, synchronize folders with a preview, compare two text files and merge changes
- Edit in the built-in editor with syntax colors, or in your own program with upload on every save
- Auto upload: save a file here and it is on the server, folders included
- Search in folders, permissions for whole trees, bookmarks, filter, hidden files, synchronized browsing

**Remote desktops**
- Windows: RDP uses the control built into Windows, the same one as Remote Desktop, with drives, printers and sound.
  If it shows no picture, the app changes to its own engine
- macOS and Linux: RDP uses [IronRDP](https://github.com/Devolutions/IronRDP) with a shared clipboard. It can also be chosen on Windows
- VNC through [noVNC](https://github.com/novnc/noVNC)

**Tools**: port scan, DNS lookup, ping, traceroute, Wake-on-LAN, and HTTP, FTP and TFTP servers for a folder of this computer

## Import

DevQN Term finds the sessions of other tools on your computer, or reads the file you pick:

MobaXterm · PuTTY · KiTTY · WinSCP · mRemoteNG · RDCMan · FileZilla · Xshell · SecureCRT · Remmina · electerm · OpenSSH `~/.ssh/config` · `.rdp` · CSV

Only names, folders, hosts, ports, user names and key paths are read. **Saved passwords are never read.**

## Shortcuts

| Keys | Action |
| --- | --- |
| `Ctrl+Shift+P` | Search everything |
| `Ctrl+Shift+N` | New session |
| `Ctrl+Tab` | Next tab |
| `Ctrl+Shift+C` / `V` | Copy / paste |
| `Ctrl+Shift+F` | Find in the terminal |
| `Ctrl+,` | Settings |
| `F11` | Full screen |
| `Ctrl`+right click | Terminal menu |
| `F2` `F4` `F5` `F7` `Del` | Files: rename, edit, refresh, new folder, delete |

While a remote desktop has the keyboard, keys go to the remote computer.

## Security

- Passwords are kept in the keychain of your operating system, and only if you ask for it. They are never written to the session file.
- An optional master password also encrypts them (Argon2id, AES-256-GCM) and is asked when the app starts.
- The file servers are off until you start one, share one folder, and are read only unless you allow uploads.
- The first time you connect, you are shown the key or certificate of the server. If it changes later, you are warned.
- No telemetry, no account, no cloud. The app only connects to the servers you open.
- Telnet, FTP without TLS and VNC are not encrypted. Use them through a tunnel or on a network you trust.

Please report security problems privately, as described in [SECURITY.md](SECURITY.md).

## Your data

Sessions and settings are JSON files in the `DevQNTerm` folder of your user profile; *Settings* shows the exact path.
Portable use: create a folder named `data` next to the program and everything stays there. Passwords still go to the keychain of the computer.

## Build

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 or newer, and the [Tauri requirements](https://tauri.app/start/prerequisites/) of your system. Windows also needs [NASM](https://www.nasm.us).

```sh
npm ci
npx tauri dev      # run while developing
npx tauri build    # make the installer
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the code layout, the tests and how to add a language or an importer.

## License

[MIT](LICENSE). Libraries used are listed in [THIRD_PARTY.md](THIRD_PARTY.md).

DevQN Term is not affiliated with MobaXterm, PuTTY, Microsoft or the other products named here.
