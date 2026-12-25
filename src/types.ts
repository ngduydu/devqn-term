export type Kind = 'Folder' | 'Ssh' | 'Rdp' | 'Sftp' | 'Ftp' | 'Vnc' | 'Telnet' | 'Serial' | 'Shell';

export interface Tunnel {
  id: string;
  /** L: local, R: remote, D: SOCKS5 proxy. */
  kind: 'L' | 'R' | 'D';
  bind: string;
  port: number;
  host: string;
  hostPort: number;
  auto: boolean;
}

export interface Options {
  jump: string;
  startup: string;
  x11: boolean;
  log: boolean;
  noMonitor: boolean;
  auto: boolean;
  color: string;
  tunnels: Tunnel[];
  engine: string;
  drives: boolean;
  printers: boolean;
  admin: boolean;
  mute: boolean;
  tls: boolean;
  baud: number;
  cmd: string[];
}

/** A session or a folder. Field names match `sessions.json`. */
export interface Node {
  Id: string;
  Kind: Kind;
  Name: string;
  Host: string;
  Port: number;
  User: string;
  KeyPath: string;
  Note: string;
  IsExpanded: boolean;
  Children: Node[];
  Opt: Options;
  [other: string]: unknown;
}

export interface Tab {
  id: string;
  node: Node;
  /** Belongs to a saved session, so its password can be saved too. */
  stored: boolean;
  /** idle: restored from last time, connects when first shown. */
  state: 'idle' | 'connecting' | 'on' | 'off';
  /** Incremented to ask the tab to reconnect. */
  restart: number;
}

export interface Entry {
  name: string;
  path: string;
  dir: boolean;
  link: boolean;
  size: number;
  modified: number;
  mode: number | null;
}

export interface Snippet {
  id: string;
  name: string;
  text: string;
}

export interface Settings {
  language: string;
  theme: 'system' | 'dark' | 'light';
  termTheme: string;
  font: string;
  fontSize: number;
  scrollback: number;
  copyOnSelect: boolean;
  rightClickPaste: boolean;
  confirmPaste: boolean;
  restoreTabs: boolean;
  followFolder: boolean;
  snippets: Snippet[];
  openTabs: string[];
  sidebar: number;
}

export const ports: Partial<Record<Kind, number>> = { Ssh: 22, Sftp: 22, Rdp: 3389, Ftp: 21, Vnc: 5900, Telnet: 23 };
export const kindNames: Record<Kind, string> = {
  Folder: 'Folder',
  Ssh: 'SSH',
  Rdp: 'RDP',
  Sftp: 'SFTP',
  Ftp: 'FTP',
  Vnc: 'VNC',
  Telnet: 'Telnet',
  Serial: 'Serial',
  Shell: 'Local'
};
export const colors: Record<string, string> = {
  red: '#ef5b60',
  orange: '#f59e4b',
  green: '#4cc38a',
  blue: '#5aa9f5',
  purple: '#b085f0'
};
