import { invoke } from '@tauri-apps/api/core';

export type Kind = 'Folder' | 'Ssh' | 'Rdp';
export interface Node { Id: string; Kind: Kind; Name: string; Host: string; Port: number; User: string; KeyPath: string; Note: string; IsExpanded: boolean; Children: Node[]; [other: string]: unknown }
export interface Tab { id: string; node: Node | null; title: string; kind: 'Ssh' | 'Rdp' | 'Local'; stored: boolean; state: 'connecting' | 'on' | 'off' }
export interface Entry { name: string; path: string; dir: boolean; link: boolean; size: number; modified: number }

export const app = $state({
  sessions: [] as Node[], tabs: [] as Tab[], active: '', selected: null as Node | null, multi: false, status: '', loaded: false
});
export const newNode = (Kind: Kind, over: Partial<Node> = {}): Node =>
  ({ Id: crypto.randomUUID(), Kind, Name: '', Host: '', Port: Kind === 'Rdp' ? 3389 : Kind === 'Ssh' ? 22 : 0, User: '', KeyPath: '', Note: '', IsExpanded: true, Children: [], ...over });

export function* walk(list: Node[]): Generator<Node> { for (const n of list) { yield n; yield* walk(n.Children); } }
export function ownerOf(node: Node, list = app.sessions): Node[] | null {
  if (list.some(n => n.Id === node.Id)) return list;
  for (const n of list) { const r = ownerOf(node, n.Children); if (r) return r; }
  return null;
}
export const count = () => [...walk(app.sessions)].filter(n => n.Kind !== 'Folder').length;

let saving: Promise<unknown> = Promise.resolve();
export function save() {
  const sessions = $state.snapshot(app.sessions);
  saving = saving.then(() => invoke('save_sessions', { sessions })).catch(e => ui.alert('Không lưu được danh sách phiên', String(e)));
  return saving;
}

// ---- Hộp thoại ----
export interface Ask { title: string; text: string; kind: 'confirm' | 'danger' | 'text' | 'password' | 'alert'; ok?: string; value?: string; save?: boolean; tab?: string; done: (r: { text: string; save: boolean } | null) => void }
export const asks = $state<Ask[]>([]);
const push = (a: Omit<Ask, 'done'>) => new Promise<{ text: string; save: boolean } | null>(done => asks.push({ ...a, done }));
export const ui = {
  push,
  alert: (title: string, text: string) => push({ title, text, kind: 'alert' }),
  confirm: async (title: string, text: string, ok = 'Đồng ý', danger = false) => (await push({ title, text, ok, kind: danger ? 'danger' : 'confirm' })) !== null,
  prompt: async (title: string, value = '') => (await push({ title, text: '', value, kind: 'text' }))?.text.trim() || null
};

export function openTab(node: Node | null, stored = true) {
  const id = crypto.randomUUID();
  app.tabs.push({ id, node, title: node?.Name || 'Máy này', kind: node ? node.Kind as 'Ssh' | 'Rdp' : 'Local', stored, state: 'connecting' });
  app.active = id;
}
export async function closeTab(t: Tab) {
  if (t.state === 'on' && t.kind !== 'Local' && !await ui.confirm(`Đóng "${t.title}"?`, 'Phiên này đang kết nối.', 'Đóng phiên')) return;
  const i = app.tabs.findIndex(x => x.id === t.id);
  if (i < 0) return;
  invoke('close_tab', { tab: t.id });
  app.tabs.splice(i, 1);
  if (app.active === t.id) app.active = app.tabs[Math.min(i, app.tabs.length - 1)]?.id ?? '';
}
export function cycle(d: number) {
  const n = app.tabs.length; if (!n) return;
  app.active = app.tabs[(app.tabs.findIndex(t => t.id === app.active) + d + n) % n].id;
}
export const size = (n: number) => n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : n < 1073741824 ? `${(n / 1048576).toFixed(1)} MB` : `${(n / 1073741824).toFixed(2)} GB`;
const p2 = (n: number) => String(n).padStart(2, '0');
export const when = (s: number) => { if (!s) return ''; const d = new Date(s * 1000); return `${p2(d.getDate())}-${p2(d.getMonth() + 1)}-${d.getFullYear()} ${p2(d.getHours())}:${p2(d.getMinutes())}`; };
/** Nhận tiêu điểm sau khi hộp thoại đã mở (showModal tự chọn phần tử đầu tiên). */
export const focused = (e: HTMLElement) => { queueMicrotask(() => { e.focus(); if (e instanceof HTMLInputElement) e.select(); }); };
