<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { save as saveFile } from '@tauri-apps/plugin-dialog';
  import DiffDialog from './DiffDialog.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import { panes } from './pane.svelte';
  import { fold, size, toast, ui } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Check, Item, Report, Set as Entry } from './history.svelte';

  /** `place` limits the list to one server, `path` to one file. */
  let { place, path, onclose }: { place: string; path: string; onclose: () => void } = $props();
  let all = $state.raw<Entry[] | null>(null),
    query = $state(''),
    here = $state(true),
    open = $state(0),
    checks = $state.raw<Check[] | null>(null),
    picked = $state.raw<ReadonlySet<number>>(new Set()),
    note = $state(''),
    busy = $state(false),
    diff = $state.raw<{ set: Entry; n: number } | null>(null);
  const load = async () => (all = await invoke<Entry[]>('history_list'));
  load();

  const shown = $derived.by(() => {
    const q = fold(query.trim());
    return (all ?? []).filter(
      s =>
        (!place || !here || s.place === place) &&
        (!path || s.items.some(i => i.path === path || i.from === path)) &&
        (!q || fold(s.name).includes(q) || s.items.some(i => fold(i.path).includes(q)))
    );
  });
  const isFile = (i: Item) => !i.before?.dir && !i.after?.dir;
  const files = (s: Entry) => s.items.filter(isFile).length;
  const title = (s: Entry) => {
    const n = files(s) || s.items.length;
    const one =
      n === 1
        ? s.items
            .find(i => !i.before?.dir)
            ?.path.split('/')
            .pop()
        : '';
    const what = one || t('{0} files', n);
    return {
      upload: t('Uploaded {0}', what),
      auto: t('Uploaded automatically: {0}', what),
      edit: t('Edited {0}', what),
      delete: t('Deleted {0}', what),
      rename: t('Renamed {0}', what),
      undo: t('Undid changes to {0}', what)
    }[s.action];
  };
  const icons = { upload: 'upload', auto: 'sync', edit: 'edit', delete: 'trash', rename: 'edit', undo: 'undo' };
  /** The folder all items have in common. */
  function folder(s: Entry) {
    let dir = s.items[0].path.slice(0, s.items[0].path.lastIndexOf('/') + 1);
    for (const i of s.items)
      while (!i.path.startsWith(dir)) dir = dir.slice(0, dir.lastIndexOf('/', dir.length - 2) + 1);
    return dir || '/';
  }
  const time = (ms: number) =>
    new Date(ms).toLocaleString(document.documentElement.lang, { dateStyle: 'medium', timeStyle: 'short' });
  const gone = (s: Entry) => s.items.every(i => i.undone);

  /** Compares with the server, and picks everything that can go back without hurting anyone. */
  async function look(s: Entry) {
    checks = null;
    note = '';
    picked = new Set();
    if (!s.online) return void (note = t('Connect to {0} to undo this.', s.name));
    try {
      const found = await invoke<Check[]>('history_check', { id: s.id });
      if (open !== s.id) return;
      checks = found;
      picked = new Set(found.flatMap((c, n) => (c === 'ok' && (!path || s.items[n].path === path) ? [n] : [])));
    } catch (e) {
      note = String(e);
    }
  }
  function toggle(s: Entry) {
    open = open === s.id ? 0 : s.id;
    if (open) look(s);
  }
  function flip(n: number) {
    const p = new Set(picked);
    if (!p.delete(n)) p.add(n);
    picked = p;
  }
  /** What undoing does to this item. */
  const effect = (i: Item, c?: Check) =>
    c === 'undone' || i.undone
      ? t('Already undone')
      : c === 'lost'
        ? t('Not kept: {0}', i.lost)
        : c === 'changed'
          ? t('Changed by someone since')
          : i.from
            ? t('Gets its old name back')
            : i.before
              ? t('Comes back as it was')
              : t('Was new, will be deleted');

  async function undo(s: Entry) {
    if (busy) return;
    if (open !== s.id) {
      open = s.id;
      await look(s);
    }
    if (!checks || note) return;
    const picks = [...picked],
      force = picks.filter(n => checks![n] === 'changed'),
      left = checks.filter((c, n) => c === 'changed' && !picked.has(n)).length;
    if (!picks.length) return void toast(t('Nothing is selected that can be undone.'), true);
    const lines = [
      t('{0} items on {1} go back to how they were.', picks.length, s.name),
      ...(left ? [t('{0} items were changed by someone since and stay as they are.', left)] : []),
      ...(force.length
        ? [t('{0} of them were changed by someone since. Those newer versions are replaced.', force.length)]
        : []),
      t('You can undo this as well.')
    ];
    if (!(await ui.confirm(t('Undo on {0}?', s.name), lines.join('\n'), t('Undo'), force.length > 0))) return;
    busy = true;
    try {
      const r = await invoke<Report>('history_undo', { id: s.id, picks, force });
      if (r.done) toast(t('{0} items are back as they were.', r.done));
      if (r.errors.length)
        ui.alert(
          t('Some items were left alone'),
          r.errors.slice(0, 12).join('\n') + (r.errors.length > 12 ? '\n…' : '')
        );
      for (const p of panes.values()) if (p.tab) p.refresh();
    } catch (e) {
      ui.alert(t('Not undone'), String(e));
    }
    busy = false;
    await load();
    const again = all?.find(x => x.id === s.id);
    if (again && open === s.id) look(again);
  }
  async function keep(s: Entry, n: number) {
    const target = await saveFile({ defaultPath: s.items[n].path.split('/').pop() });
    if (!target) return;
    try {
      await invoke('history_save', { id: s.id, item: n, path: target });
      toast(t('Saved to {0}', target));
    } catch (e) {
      ui.alert(t('Not saved: {0}', target), String(e));
    }
  }
</script>

<Modal title={path ? t('Earlier versions of {0}', path.split('/').pop()!) : t('Undo on servers')} width={860} {onclose}>
  <div class="find">
    <input bind:value={query} placeholder={t('Find a file or a session')} aria-label={t('Find a file or a session')} />
    {#if place && !path}<label class="check">
        <input type="checkbox" bind:checked={here} />
        {t('Only this server')}
      </label>{/if}
  </div>
  <div class="list">
    {#each shown.slice(0, 300) as s (s.id)}
      <div class={['set', { gone: gone(s) }]}>
        <button class="flat head" aria-expanded={open === s.id} onclick={() => toggle(s)}>
          <Icon name={icons[s.action]} color="var(--dim)" />
          <span>
            <b>{title(s)}</b>
            <small>{s.name} · {folder(s)}</small>
          </span>
          <small class="time">{gone(s) ? t('Already undone') : time(s.id)}</small>
        </button>
        {#if !gone(s)}<button class={{ main: open === s.id }} disabled={busy || !s.online} onclick={() => undo(s)}>
            <Icon name="undo" />
            {t('Undo')}
          </button>{/if}
      </div>
      {#if open === s.id}
        <div class="items">
          {#if note}<p class="bad">{note}</p>
          {:else if !checks}<p>{t('Comparing with the server...')}</p>{/if}
          {#each s.items.slice(0, 500) as i, n}
            {const c = $derived(checks?.[n])}
            <div class={['item', c]}>
              <input
                type="checkbox"
                checked={picked.has(n)}
                disabled={!c || c === 'lost' || c === 'undone'}
                aria-label={i.path}
                onchange={() => flip(n)}
              />
              <span class="path" title={i.path}>{i.path.slice(folder(s).length) || i.path}</span>
              <small>{c ? effect(i, c) : ''}</small>
              {#if i.before?.hash}
                {#if i.before.size <= 2 * 1024 * 1024}<button
                    class="flat"
                    disabled={!s.online}
                    title={t('Compare the old version with the present one')}
                    aria-label={t('Compare the old version with the present one')}
                    onclick={() => (diff = { set: s, n })}
                  >
                    <Icon name="compare" />
                  </button>{/if}
                <button
                  class="flat"
                  title={t('Save the old version on this computer ({0})', size(i.before.size))}
                  aria-label={t('Save the old version on this computer ({0})', size(i.before.size))}
                  onclick={() => keep(s, n)}
                >
                  <Icon name="download" />
                </button>
              {/if}
            </div>
          {/each}
          {#if s.items.length > 500}<p>{t('and {0} more', s.items.length - 500)}</p>{/if}
        </div>
      {/if}
    {:else}{#if all}<p>
          {all.length
            ? t('Nothing matches.')
            : t('Nothing yet. From now on, what you replace, edit, rename or delete on a server is kept here.')}
        </p>{/if}{/each}
  </div>
  <p class="about">{t('Only changes made with this app are kept. What commands do in a terminal is not.')}</p>
  <div class="actions"><button onclick={onclose}>{t('Close')}</button></div>
</Modal>
{#if diff}
  {const d = $derived(diff)}
  <DiffDialog
    a={{
      tab: '',
      path: d.set.items[d.n].path,
      label: t('Before'),
      load: () => invoke<ArrayBuffer>('history_read', { id: d.set.id, item: d.n })
    }}
    b={{
      tab: '',
      path: d.set.items[d.n].path,
      label: t('Now on {0}', d.set.name),
      load: () => invoke<ArrayBuffer>('history_now', { id: d.set.id, item: d.n })
    }}
    onclose={() => (diff = null)}
    onsaved={() => {}}
  />
{/if}

<style>
  .find {
    display: flex;
    gap: 14px;
    align-items: center;
    margin-bottom: 10px;
  }
  .check {
    display: flex;
    gap: 7px;
    align-items: center;
    white-space: nowrap;
  }
  .list {
    height: min(52vh, 480px);
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--side);
  }
  .set {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 10px 4px 4px;
    border-bottom: 1px solid var(--line);
  }
  .head {
    flex: 1;
    min-width: 0;
    text-align: left;
    gap: 11px;
  }
  .head span {
    flex: 1;
    min-width: 0;
    display: grid;
  }
  b,
  .head small,
  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  b {
    font-weight: 600;
  }
  small {
    color: var(--dim);
  }
  .gone b {
    color: var(--dim);
    font-weight: 400;
  }
  .items {
    padding: 6px 10px 8px 34px;
    border-bottom: 1px solid var(--line);
    background: var(--term);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 9px;
    min-height: 28px;
  }
  .path {
    flex: 1;
  }
  .item .flat {
    padding: 3px 5px;
  }
  .changed small {
    color: #d9a441;
  }
  .lost small {
    color: var(--red);
  }
  p {
    margin: 6px 0;
    padding: 0 10px;
    color: var(--dim);
  }
  .about {
    padding: 0;
    margin-top: 10px;
  }
</style>
