export type Kind = 'Folder' | 'Ssh' | 'Rdp' | 'Sftp' | 'Ftp' | 'Vnc' | 'Telnet' | 'Serial' | 'Shell';

export interface Tunnel {
  id: string;
  name: string;
  /** L: local, R: remote, D: SOCKS5 proxy. */
  kind: 'L' | 'R' | 'D';
  bind: string;
  port: number;
  host: string;
  hostPort: number;
  /** Starts together with the session. */
  auto: boolean;
  /** Starts together with the app. */
  launch: boolean;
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
  admin: boolean;
  mute: boolean;
  tls: boolean;
  baud: number;
  cmd: string[];
  /** Folders to open first in the file manager. */
  localDir: string;
  remoteDir: string;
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
  /** An SSH tab can show the file manager instead of its terminal. */
  files?: boolean;
  /** Name and color given to this tab only. */
  title?: string;
  color?: string;
}

export interface Entry {
  name: string;
  path: string;
  dir: boolean;
  link: boolean;
  hidden: boolean;
  size: number;
  modified: number;
  mode: number | null;
}

export interface Listing {
  path: string;
  parent: string | null;
  entries: Entry[];
}

/** What to do when the target of a transfer exists. */
export type Rule = 'ask' | 'replace' | 'newer' | 'resume' | 'rename' | 'skip';

export interface Transfer {
  id: number;
  batch: number;
  /** Tab ids. Empty means this computer. */
  from: string;
  to: string;
  name: string;
  source: string;
  target: string;
  size: number;
  modified: number;
  old: { size: number; modified: number } | null;
  done: number;
  state: 'waiting' | 'asking' | 'active' | 'done' | 'skipped' | 'stopped' | 'failed';
  error: string;
}

export interface Change {
  kind: 'new' | 'changed' | 'extra';
  name: string;
  source: string;
  target_dir: string;
  target: string;
  dir: boolean;
  size: number;
  modified: number;
  old_modified: number;
}

export interface Bookmark {
  id: string;
  /** Session the bookmark belongs to. */
  session: string;
  name: string;
  local: string;
  remote: string;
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
  /** All keys go to the remote screen, also Alt+Tab and the Windows key. */
  remoteKeys: boolean;
  restoreTabs: boolean;
  followFolder: boolean;
  snippets: Snippet[];
  openTabs: string[];
  sidebar: number;
  showHidden: boolean;
  /** Files transferred at the same time. */
  transferMax: number;
  /** KB per second, 0 for no limit. */
  transferLimit: number;
  keepTime: boolean;
  transferRule: Rule;
  /** Program for "Edit in another program". Empty uses the default of the system. */
  editor: string;
  bookmarks: Bookmark[];
  lastLocal: string;
  /** Folders used last, newest first, by session id. This computer has the empty id. */
  folders: Record<string, string[]>;
  queueHeight: number;
  /** The files next to an SSH terminal. */
  filePanel: boolean;
  filePanelWidth: number;
  highlight: boolean;
  toolbarText: boolean;
  /** Keep what is replaced or deleted on servers, so it can be undone. */
  history: boolean;
  historyDays: number;
  /** Megabytes. */
  historyMax: number;
  /** Ids of the sessions used last, newest first. */
  recent: string[];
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
