import { invoke } from '@tauri-apps/api/core';
import { settings, ui } from './state.svelte';
import { t } from './i18n.svelte';

export interface Was {
  dir: boolean;
  size: number;
  modified: number;
  hash: string | null;
}
export interface Item {
  path: string;
  /** The old path of something that was renamed. */
  from: string | null;
  before: Was | null;
  /** What was left behind. */
  after: Was | null;
  /** Why the old content could not be kept. */
  lost: string;
  undone: boolean;
}
export interface Set {
  id: number;
  action: 'upload' | 'auto' | 'edit' | 'delete' | 'rename' | 'undo';
  place: string;
  name: string;
  items: Item[];
  /** A tab is connected there, so it can be undone right away. */
  online: boolean;
}
export type Check = 'ok' | 'changed' | 'lost' | 'undone';
export interface Report {
  set: number | null;
  done: number;
  errors: string[];
}

/** The history window: which place and which file it shows. Null while it is closed. */
export const view = $state<{ now: { place: string; path: string } | null }>({ now: null });
/** Opens the history of the server of a tab, or of one file on it. */
export async function showHistory(tab = '', path = '') {
  const place = tab ? await invoke<string | null>('history_place', { tab }) : null;
  view.now = { place: place ?? '', path };
}
export const setupHistory = () =>
  invoke('history_setup', {
    on: settings.history,
    maxMb: Math.max(50, Math.round(settings.historyMax || 2048)),
    days: Math.max(1, Math.round(settings.historyDays || 30))
  });

/** Deletes on a server. Asks again if something could not be brought back. False if the person said no. */
export async function removeFrom(tab: string, picks: { path: string; name: string; dir: boolean }[]) {
  const lost = await invoke<string[]>('fs_delete', { tab, picks, force: false });
  if (!lost.length) return true;
  const some = lost.slice(0, 8).join('\n') + (lost.length > 8 ? '\n' + t('and {0} more', lost.length - 8) : '');
  const ok = await ui.confirm(
    t('Delete without a way back?'),
    t('These cannot be kept, because they are links, too large or not readable:') + '\n\n' + some,
    t('Delete anyway'),
    true
  );
  if (ok) await invoke('fs_delete', { tab, picks, force: true });
  return ok;
}
