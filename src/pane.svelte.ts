import { invoke } from '@tauri-apps/api/core';
import { app, fold, saveSettings, settings, ui } from './state.svelte';
import { t } from './i18n.svelte';
import { removeFrom } from './history.svelte';
import { transfer } from './transfers.svelte';
import type { Entry, Listing } from './types';

/** Folders of sessions that are not saved. They are forgotten when the app closes. */
const passing = $state<Record<string, string[]>>({});

export type SortKey = 'name' | 'size' | 'modified' | 'mode';

/** One side of the file manager: a folder of this computer or of a server. */
export class Pane {
  id = crypto.randomUUID();
  /** Tab of the server, or empty for this computer. */
  tab = $state('');
  path = $state('');
  parent = $state<string | null>(null);
  list = $state.raw<Entry[]>([]);
  picked = $state.raw<ReadonlySet<string>>(new Set());
  /** The row the keyboard is on. */
  cursor = $state('');
  note = $state('');
  bad = $state(false);
  busy = $state(false);
  filter = $state('');
  key = $state<SortKey>('name');
  desc = $state(false);

  shown = $derived.by(() => {
    const q = fold(this.filter.trim());
    const rows = this.list.filter(e => (settings.showHidden || !e.hidden) && (!q || fold(e.name).includes(q)));
    const names = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
    const k = this.key;
    return rows.sort((a, b) => {
      if (a.dir !== b.dir) return a.dir ? -1 : 1;
      const d = k === 'name' ? 0 : (a[k] ?? 0) - (b[k] ?? 0);
      return (d || names.compare(a.name, b.name)) * (this.desc ? -1 : 1);
    });
  });
  sel = $derived(this.shown.filter(e => this.picked.has(e.path)));

  constructor(tab = '') {
    this.tab = tab;
    panes.set(this.id, this);
  }
  close() {
    panes.delete(this.id);
  }

  say(text: string, bad = false) {
    this.note = text;
    this.bad = bad;
  }
  /** Runs one thing at a time and shows its error in the status line. */
  async run<T>(label: string, f: () => Promise<T>): Promise<T | undefined> {
    if (this.busy) return void this.say(t('Something else is still running.'), true);
    this.busy = true;
    this.say(label);
    try {
      const r = await f();
      this.say('');
      return r;
    } catch (e) {
      this.say(String(e), true);
    } finally {
      this.busy = false;
    }
  }
  /** Reads a folder. Selected files stay selected if they are still there. */
  async load(path: string) {
    const r = await invoke<Listing>('fs_list', { tab: this.tab, path });
    if (this.tab) this.keep(r);
    this.show(r);
  }
  /** Folders seen before, to show them at once while they are read again. */
  private seen = new Map<string, Listing>();
  private keep(r: Listing) {
    const id = `${this.tab}\n${r.path}`;
    this.seen.delete(id);
    this.seen.set(id, r);
    if (this.seen.size > 200) this.seen.delete(this.seen.keys().next().value!);
  }
  private async renew() {
    const { path, tab } = this;
    const here = () => this.path === path && this.tab === tab && !this.busy;
    // Whoever clicks through quickly does not need every folder again
    await new Promise(r => setTimeout(r, 250));
    if (!here()) return;
    try {
      const r = await invoke<Listing>('fs_list', { tab, path });
      if (!here()) return;
      this.keep(r);
      this.show(r);
    } catch (e) {
      if (here()) this.say(String(e), true);
    }
  }
  /** Folders used last on this computer or on this server, newest first. */
  get recent() {
    const { store, id } = this.history();
    return store[id] ?? [];
  }
  private history() {
    const tab = app.tabs.find(x => x.id === this.tab);
    const kept = !this.tab || tab?.stored;
    return { store: kept ? settings.folders : passing, id: kept ? (tab?.node.Id ?? '') : this.tab };
  }
  private remember() {
    const { path, tab } = this;
    clearTimeout(this.stay);
    if (!path) return;
    // Folders that were only passed on the way are not worth keeping
    this.stay = window.setTimeout(() => {
      if (this.path !== path || this.tab !== tab || this.recent[0] === path) return;
      const { store, id } = this.history();
      store[id] = [path, ...this.recent.filter(x => x !== path)].slice(0, 20);
      if (store === settings.folders) saveSettings();
    }, 1000);
  }
  private stay = 0;
  forget(path: string) {
    const { store, id } = this.history();
    store[id] = this.recent.filter(x => x !== path);
    if (store === settings.folders) saveSettings();
  }
  private show(r: Listing) {
    const same = r.path === this.path;
    this.path = r.path;
    this.parent = r.parent;
    this.list = r.entries;
    this.picked = new Set(same ? r.entries.filter(e => this.picked.has(e.path)).map(e => e.path) : []);
    if (!same) this.filter = '';
    this.remember();
    if (!same || !r.entries.some(e => e.path === this.cursor)) this.cursor = '';
    if (!this.tab && settings.lastLocal !== r.path) {
      settings.lastLocal = r.path;
      saveSettings();
    }
  }
  /** Returns whether the folder was opened. */
  async go(path: string) {
    const known = path !== this.path && !this.busy && this.seen.get(`${this.tab}\n${path}`);
    if (known) {
      this.say('');
      this.show(known);
      this.renew();
      return true;
    }
    return (await this.run(t('Reading...'), async () => (await this.load(path), true))) ?? false;
  }
  async up() {
    if (this.parent === null) return;
    const from = this.path;
    if (await this.go(this.parent)) this.cursor = this.list.find(e => e.path === from)?.path ?? '';
  }
  refresh = () => this.go(this.path);

  private async change(label: string, f: () => Promise<unknown>) {
    await this.run(label, async () => {
      try {
        await f();
      } finally {
        await this.load(this.path);
      }
    });
  }
  async mkdir() {
    const name = await ui.prompt(t('Name of the new folder'));
    if (name) await this.change(t('Creating...'), () => invoke('fs_mkdir', { tab: this.tab, dir: this.path, name }));
  }
  async newFile() {
    const name = await ui.prompt(t('Name of the new file'));
    if (!name) return;
    if (this.list.some(e => e.name === name)) return this.say(t('{0} already exists.', name), true);
    const path = this.path + (this.tab || !this.path.includes('\\') ? '/' : '\\') + name;
    await this.change(t('Creating...'), () => invoke('fs_write', { tab: this.tab, path, content: '' }));
  }
  async rename() {
    const x = this.sel[0];
    if (!x) return;
    const name = await ui.prompt(t('New name'), x.name);
    if (name && name !== x.name)
      await this.change(t('Renaming...'), () =>
        invoke('fs_rename', { tab: this.tab, from: x.path, dir: this.path, name })
      );
  }
  async move(items: Entry[], dir: string) {
    const list = items.map(x => x.name).slice(0, 8);
    if (!(await ui.confirm(t('Move {0} items?', items.length), `${list.join('\n')}\n\n→ ${dir}`, t('Move')))) return;
    await this.change(t('Moving...'), async () => {
      for (const x of items) await invoke('fs_rename', { tab: this.tab, from: x.path, dir, name: x.name });
    });
  }
  async remove() {
    const picks = this.sel.map(({ path, name, dir, link }) => ({ path, name, dir: dir && !link }));
    if (!picks.length) return;
    const names = picks.slice(0, 8).map(p => p.path);
    if (picks.length > 8) names.push(t('and {0} more', picks.length - 8));
    const ok = this.tab
      ? await ui.confirm(
          t('Delete {0} items on the server?', picks.length),
          names.join('\n') +
            '\n\n' +
            (settings.history ? t('You can bring them back from the history.') : t('This cannot be undone.')),
          t('Delete'),
          true
        )
      : await ui.confirm(t('Move {0} items to the recycle bin?', picks.length), names.join('\n'), t('Delete'), true);
    if (ok) await this.change(t('Deleting...'), () => removeFrom(this.tab, picks));
  }
  chmod(mode: number, files: boolean, dirs: boolean) {
    const picks = this.sel.map(({ path, name, dir }) => ({ path, name, dir }));
    return this.change(t('Changing permissions...'), () =>
      invoke('fs_chmod', { tab: this.tab, picks, mode, files, dirs })
    );
  }
  /** Copies the selection, or `items`, into a folder of another pane. */
  send(to: Pane, dir = to.path, items = this.sel) {
    if (!items.length) return void this.say(t('Select files first.'), true);
    if (!to.tab && !dir) return void this.say(t('Open a drive first.'), true);
    return transfer(
      this.tab,
      to.tab,
      items.map(({ path, name, dir }) => ({ path, name, dir })),
      dir
    );
  }
}

/** Every pane on screen, so files can be dragged between tabs too. */
export const panes = new Map<string, Pane>();

/** Files being dragged with the pointer. Tauri reserves HTML5 drag and drop for files from outside. */
export const dragged = $state({ on: false, x: 0, y: 0, count: 0, name: '', over: '', dir: '' });
