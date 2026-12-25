import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { app, byId, chain, isSession, toast, walk, withUser } from './state.svelte';
import { t } from './i18n.svelte';
import type { Node, Tunnel } from './types';

interface Running {
  id: string;
  state: 'connecting' | 'on' | 'waiting';
  error: string;
}
/** Running tunnels by id. They live on their own, so closing a tab does not stop them. */
export const running = $state<{ all: Record<string, Running> }>({ all: {} });
export async function refresh() {
  running.all = Object.fromEntries((await invoke<Running[]>('tunnel_list')).map(r => [r.id, r]));
}
listen('tunnels', refresh);

/** Sessions that can carry a tunnel: the saved ones, and open tabs that were not saved. */
export const carriers = (): Node[] => [
  ...[...walk(app.sessions)].filter(n => isSession(n) && (n.Kind === 'Ssh' || n.Kind === 'Sftp')),
  ...app.tabs.filter(x => !x.stored && x.node.Kind === 'Ssh').map(x => x.node)
];

/** Signs in to the server in the background and opens the tunnel. No tab is needed. Throws the reason if it fails. */
export async function start(node: Node, x: Tunnel) {
  const n = await withUser(node, '', 'root');
  if (!n) return;
  await invoke('tunnel_open', {
    node: n,
    via: chain(node),
    stored: byId(node.Id) !== null,
    tunnel: $state.snapshot(x)
  });
}
export const stop = (x: Tunnel) => invoke('tunnel_stop', { id: x.id });

/** Starts the tunnels that belong to the start of the app. */
export async function launch() {
  await refresh();
  for (const n of carriers())
    for (const x of n.Opt.tunnels)
      if (x.launch && !running.all[x.id])
        start(n, x).catch(e => toast(t('Tunnel {0}: {1}', x.name || `${x.host}:${x.hostPort}`, String(e)), true));
}
