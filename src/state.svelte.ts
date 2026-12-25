import { invoke } from '@tauri-apps/api/core';
import { t } from './i18n.svelte';
import { ports, type Kind, type Node, type Options, type Settings, type Tab } from './types';

export const defaults: Settings = {
  language: '',
  theme: 'dark',
  termTheme: 'devqn',
  font: '',
  fontSize: 14,
  scrollback: 20000,
  copyOnSelect: true,
  rightClickPaste: true,
  confirmPaste: true,
  remoteKeys: true,
  restoreTabs: true,
  followFolder: false,
  snippets: [],
  openTabs: [],
  sidebar: 265,
  showHidden: true,
  transferMax: 3,
  transferLimit: 0,
  keepTime: true,
  transferRule: 'ask',
  editor: '',
  bookmarks: [],
  lastLocal: '',
  folders: {},
  queueHeight: 190,
  filePanel: true,
  filePanelWidth: 300,
  highlight: true,
  toolbarText: true,
  history: true,
  historyDays: 30,
  historyMax: 2048,
  recent: []
};

export const app = $state({
  sessions: [] as Node[],
  tabs: [] as Tab[],
  /** The tab with the focus. */
  active: '',
  /** Tabs on screen, one per pane. */
  panes: [''],
  /** Open dialogs. The active session gets the keyboard back when this returns to 0. */
  overlays: 0,
  /** The node with the focus. It is also where a selection with Shift starts. */
  selected: '',
  /** Every selected node of the session tree. */
  picked: [] as string[],
  broadcast: false,
  /** Snippet being recorded, or null. */
  recording: null as string | null,
  loaded: false
});
export const settings = $state<Settings>({ ...defaults });

let settingsTimer = 0;
export function saveSettings() {
  clearTimeout(settingsTimer);
  settingsTimer = window.setTimeout(() => invoke('save_settings', { settings: $state.snapshot(settings) }), 300);
}

// ---- Sessions ----
const emptyOptions = (): Options => ({
  jump: '',
  startup: '',
  x11: false,
  log: false,
  noMonitor: false,
  auto: false,
  color: '',
  tunnels: [],
  admin: false,
  mute: false,
  tls: false,
  baud: 0,
  cmd: [],
  localDir: '',
  remoteDir: ''
});
export function newNode(kind: Kind, over: Partial<Node> = {}): Node {
  return {
    Id: crypto.randomUUID(),
    Kind: kind,
    Name: '',
    Host: '',
    Port: ports[kind] ?? 0,
    User: '',
    KeyPath: '',
    Note: '',
    IsExpanded: true,
    Children: [],
    Opt: emptyOptions(),
    ...over
  };
}
export function* walk(list: Node[]): Generator<Node> {
  for (const n of list) {
    yield n;
    yield* walk(n.Children);
  }
}
export const isSession = (n: Node) => n.Kind !== 'Folder';
export function byId(id: string): Node | null {
  for (const n of walk(app.sessions)) if (n.Id === id) return n;
  return null;
}
/** The selected nodes. What is inside a selected folder is left out, because it goes along with the folder. */
export function chosen(): Node[] {
  const ids = new Set(app.picked);
  const out: Node[] = [];
  const go = (list: Node[]) => {
    for (const n of list)
      if (ids.has(n.Id)) out.push(n);
      else go(n.Children);
  };
  go(app.sessions);
  return out;
}
/** Ids of the visible rows of the session tree, from top to bottom. */
export const rows = () => [...document.querySelectorAll<HTMLElement>('.tree [data-node]')].map(e => e.dataset.node!);
export function pickOne(id: string) {
  app.selected = id;
  app.picked = id ? [id] : [];
}
/** Selects every row from the start of the selection to `id`. */
export function pickTo(id: string) {
  const all = rows(),
    a = Math.max(0, all.indexOf(app.selected)),
    b = all.indexOf(id);
  app.picked = all.slice(Math.min(a, b), Math.max(a, b) + 1);
}
/** The list that directly contains a node. */
export function ownerOf(id: string, list = app.sessions): Node[] | null {
  if (list.some(n => n.Id === id)) return list;
  for (const n of list) {
    const found = ownerOf(id, n.Children);
    if (found) return found;
  }
  return null;
}
/** The jump hosts in front of a session, outermost first. */
export function chain(node: Node): Node[] {
  const via: Node[] = [];
  const seen = new Set([node.Id]);
  for (let id = node.Opt.jump; id && !seen.has(id);) {
    seen.add(id);
    const n = byId(id);
    if (!n) break;
    via.unshift($state.snapshot(n) as Node);
    id = n.Opt.jump;
  }
  return via;
}
export const address = (n: Node) =>
  n.Kind === 'Shell' ? n.Opt.cmd.join(' ') : `${n.User ? n.User + '@' : ''}${n.Host}${n.Port ? ':' + n.Port : ''}`;

let saving: Promise<unknown> = Promise.resolve();
export function save() {
  const sessions = $state.snapshot(app.sessions);
  saving = saving
    .then(() => invoke('save_sessions', { sessions }))
    .catch(e => ui.alert(t('Could not save the session list'), String(e)));
  return saving;
}

// ---- Dialogs ----
export interface Answer {
  text: string;
  save: boolean;
}
export interface Ask {
  title: string;
  text: string;
  kind: 'confirm' | 'danger' | 'text' | 'password' | 'alert';
  ok?: string;
  value?: string;
  save?: boolean;
  tab?: string;
  done: (r: Answer | null) => void;
}
export const asks = $state<Ask[]>([]);
export const ui = {
  push: (a: Omit<Ask, 'done'>) => new Promise<Answer | null>(done => asks.push({ ...a, done })),
  alert: (title: string, text: string) => ui.push({ title, text, kind: 'alert' }),
  confirm: async (title: string, text: string, ok: string, danger = false) =>
    (await ui.push({ title, text, ok, kind: danger ? 'danger' : 'confirm' })) !== null,
  prompt: async (title: string, value = '') =>
    (await ui.push({ title, text: '', value, kind: 'text' }))?.text.trim() || null
};
/** What the built-in file servers did, newest first. */
export const served = $state<string[]>([]);

/** Asks for the master password until it is right. False if the person gives up. */
export async function unlock(): Promise<boolean> {
  for (let wrong = false; ; wrong = true) {
    const r = await ui.push({
      title: wrong ? t('Wrong master password, try again') : t('Enter the master password'),
      text: t('It unlocks the saved passwords. Without it you can still connect and type them.'),
      kind: 'password'
    });
    if (!r) return false;
    if (await invoke<boolean>('master_unlock', { password: r.text })) return true;
  }
}
/** Fills in a missing user name, or returns null if the person cancels. */
export async function withUser(node: Node, tab: string, suggestion: string): Promise<Node | null> {
  const n = $state.snapshot(node) as Node;
  if (n.User) return n;
  const r = await ui.push({ title: t('Which user name?'), text: n.Host, value: suggestion, kind: 'text', tab });
  n.User = r?.text.trim() ?? '';
  return n.User ? n : null;
}

// ---- Tabs ----
export function openTab(node: Node, stored = true, state: Tab['state'] = 'connecting') {
  const id = crypto.randomUUID();
  app.tabs.push({ id, node, stored, state, restart: 0 });
  if (state !== 'idle') {
    show(id);
    if (stored) settings.recent = [node.Id, ...settings.recent.filter(x => x !== node.Id)].slice(0, 12);
  }
  rememberTabs();
  return id;
}
export const openShell = (name: string, cmd: string[]) =>
  openTab(newNode('Shell', { Name: name, Opt: { ...emptyOptions(), cmd } }), false);

/** Focuses a tab. If it is not on screen yet, it takes an empty pane, or else the focused one. */
export function show(id: string) {
  if (!app.panes.includes(id)) {
    const empty = app.panes.indexOf('');
    app.panes[empty >= 0 ? empty : Math.max(0, app.panes.indexOf(app.active))] = id;
  }
  app.active = id;
}
export function split(count: number) {
  const on = app.panes.filter(Boolean);
  const rest = app.tabs.map(x => x.id).filter(id => !on.includes(id));
  const keep = [app.active, ...on.filter(id => id !== app.active), ...rest].filter(Boolean).slice(0, count);
  app.panes = Array.from({ length: count }, (_, i) => keep[i] ?? '');
}
export async function closeTab(tab: Tab, ask = true) {
  if (
    ask &&
    tab.state === 'on' &&
    tab.node.Kind !== 'Shell' &&
    !(await ui.confirm(t('Close "{0}"?', tab.node.Name), t('This session is connected.'), t('Close session')))
  )
    return;
  const i = app.tabs.findIndex(x => x.id === tab.id);
  if (i < 0) return;
  invoke('close_tab', { tab: tab.id, keep: false });
  app.tabs.splice(i, 1);
  const pane = app.panes.indexOf(tab.id);
  const next = app.tabs[Math.min(i, app.tabs.length - 1)]?.id ?? '';
  if (pane >= 0) app.panes[pane] = app.tabs.find(x => !app.panes.includes(x.id))?.id ?? '';
  if (app.active === tab.id) {
    const id = (pane >= 0 && app.panes[pane]) || app.panes.find(Boolean) || next;
    app.active = '';
    if (id) show(id);
  }
  rememberTabs();
}
/** Connects a tab again. Unfinished transfers continue. */
export async function reconnect(tab: Tab) {
  await invoke('close_tab', { tab: tab.id, keep: true });
  tab.restart++;
  show(tab.id);
}
export function cycle(step: number) {
  const n = app.tabs.length;
  if (n) show(app.tabs[(app.tabs.findIndex(x => x.id === app.active) + step + n) % n].id);
}
function rememberTabs() {
  settings.openTabs = app.tabs.filter(x => x.stored).map(x => x.node.Id);
  saveSettings();
}
/** Types into a tab, or into every connected terminal while broadcasting. */
export function type(tab: Tab, data: string) {
  const text = (k: Kind) => k === 'Ssh' || k === 'Telnet' || k === 'Shell' || k === 'Serial';
  const tabs =
    app.broadcast && tab.node.Kind === 'Ssh'
      ? app.tabs.filter(x => x.node.Kind === 'Ssh' && x.state === 'on').map(x => x.id)
      : text(tab.node.Kind)
        ? [tab.id]
        : [];
  if (app.recording !== null) app.recording += data;
  if (tabs.length) invoke('term_input', { tabs, data });
}

// ---- Short messages that disappear on their own ----
export const toasts = $state<{ id: number; text: string; bad: boolean }[]>([]);
let toastId = 0;
export function toast(text: string, bad = false) {
  const id = ++toastId;
  toasts.push({ id, text, bad });
  setTimeout(
    () => {
      const i = toasts.findIndex(x => x.id === id);
      if (i >= 0) toasts.splice(i, 1);
    },
    bad ? 9000 : 3500
  );
}

// ---- Text helpers ----
/** Text of a file, and how to turn an edited copy back into the same kind of file: line ends and byte order mark. */
export function decode(b: ArrayBuffer) {
  let raw: string;
  try {
    raw = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true }).decode(b);
  } catch {
    throw t('This is not a UTF-8 text file. Download it to open it.');
  }
  const mark = raw.startsWith('\uFEFF') ? '\uFEFF' : '',
    crlf = raw.includes('\r\n');
  return {
    text: raw.slice(mark.length),
    encode: (s: string) => mark + (crlf ? s.replace(/\r?\n/g, '\r\n') : s)
  };
}
/** Lower case without accents, so "tai chinh" finds "Tài chính". */
export const fold = (s: string) => s.toLowerCase().normalize('NFD').replace(/\p{M}/gu, '').replace(/đ/g, 'd');
export const size = (n: number) =>
  n < 1024
    ? `${n} B`
    : n < 1048576
      ? `${(n / 1024).toFixed(1)} KB`
      : n < 1073741824
        ? `${(n / 1048576).toFixed(1)} MB`
        : `${(n / 1073741824).toFixed(2)} GB`;
export const when = (s: number) =>
  s
    ? new Date(s * 1000).toLocaleString(settings.language || undefined, { dateStyle: 'short', timeStyle: 'short' })
    : '';
/** Counts a component as an open dialog for as long as it is on screen. */
export const asOverlay = () => {
  app.overlays++;
  return () => void app.overlays--;
};
/** Moves the focus into a dialog after it has opened. */
export const focused = (e: HTMLElement) => {
  queueMicrotask(() => {
    e.focus();
    if (e instanceof HTMLInputElement) e.select();
  });
};
/** Lets a separator resize something: `apply` gets the distance moved. */
export function drag(e: PointerEvent, apply: (dx: number, dy: number) => void) {
  const el = e.currentTarget as HTMLElement;
  const x = e.clientX,
    y = e.clientY;
  el.setPointerCapture(e.pointerId);
  el.onpointermove = m => apply(m.clientX - x, m.clientY - y);
  el.onpointerup = () => (el.onpointermove = null);
}
