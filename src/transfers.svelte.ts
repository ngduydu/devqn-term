import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { settings, ui } from './state.svelte';
import { t } from './i18n.svelte';
import type { Rule, Transfer } from './types';

const all = new Map<number, Transfer>();
export const queue = $state({
  /** Changes with every update. The files are kept outside of `$state`, because there can be thousands. */
  version: 0,
  paused: false,
  /** Bytes per second. */
  speed: 0,
  /** Folders being read before their files can be added. */
  reading: 0
});
export const transfers = () => {
  void queue.version;
  return [...all.values()];
};
export const unfinished = (x: Transfer) => x.state === 'waiting' || x.state === 'active' || x.state === 'asking';

/** Called with the tab and folder of files that have arrived. */
const watchers = new Set<(tab: string, dir: string) => void>();
export function onArrive(f: (tab: string, dir: string) => void) {
  watchers.add(f);
  return () => void watchers.delete(f);
}
export const folderOf = (path: string) => {
  const i = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  const dir = path.slice(0, i);
  return dir === '' ? '/' : /^[A-Za-z]:$/.test(dir) ? dir + '\\' : dir;
};

let moved = 0;
listen<{ items: Transfer[]; removed: number[]; paused: boolean }>('transfers', ({ payload: u }) => {
  const arrived = new Map<string, [string, string]>();
  for (const x of u.items) {
    const old = all.get(x.id);
    if (old && x.done > old.done) moved += x.done - old.done;
    if (x.state === 'done' && old?.state !== 'done') {
      const dir = folderOf(x.target);
      arrived.set(x.to + '\n' + dir, [x.to, dir]);
    }
    all.set(x.id, x);
  }
  for (const id of u.removed) all.delete(id);
  queue.paused = u.paused;
  queue.version++;
  for (const [tab, dir] of arrived.values()) for (const f of watchers) f(tab, dir);
});
setInterval(() => {
  const now = moved;
  moved = 0;
  if (now || queue.speed) queue.speed = queue.speed ? Math.round(queue.speed * 0.6 + now * 0.4) : now;
  if (!now && queue.speed < 1024) queue.speed = 0;
}, 1000);

export interface Pick {
  path: string;
  name: string;
  dir: boolean;
  /** Target folder, if it differs from the common one. */
  to?: string;
}
/** Adds files and folders to the queue. Empty tab ids mean this computer. */
export async function transfer(
  from: string,
  to: string,
  picks: Pick[],
  dir: string,
  rule: Rule = settings.transferRule
) {
  if (!picks.length) return;
  queue.reading++;
  try {
    await invoke('transfer_add', { from, to, picks, dir, rule });
  } catch (e) {
    ui.alert(t('Some files were not added'), String(e));
  } finally {
    queue.reading--;
  }
}
export const act = (action: 'stop' | 'start' | 'remove' | 'pause' | 'resume', ids: number[] = []) =>
  invoke('transfer_do', { action, ids });
export const resolve = (ids: number[], rule: Rule) => invoke('transfer_resolve', { ids, rule });
export const setup = () =>
  invoke('transfer_setup', {
    max: settings.transferMax || 3,
    limit: Math.max(0, Math.round(settings.transferLimit || 0)),
    keepTime: settings.keepTime
  });

/** "4 min 20 s", or an empty string when it cannot be known. */
export function remaining(bytes: number) {
  if (!queue.speed) return '';
  const s = Math.ceil(bytes / queue.speed);
  return s < 60
    ? t('{0} s left', s)
    : s < 3600
      ? t('{0} min left', Math.ceil(s / 60))
      : t('{0} h {1} min left', Math.floor(s / 3600), Math.ceil((s % 3600) / 60));
}
