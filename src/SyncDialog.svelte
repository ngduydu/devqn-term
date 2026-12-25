<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import Modal from './Modal.svelte';
  import { removeFrom } from './history.svelte';
  import { settings, size, ui, when } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Pane } from './pane.svelte';
  import { transfer } from './transfers.svelte';
  import type { Change } from './types';

  let { left, right, name, onclose }: { left: Pane; right: Pane; name: (p: Pane) => string; onclose: () => void } =
    $props();
  let up = $state(true),
    extra = $state(false),
    job = $state(''),
    note = $state('');
  let list = $state.raw<Change[] | null>(null),
    off = $state.raw<ReadonlySet<string>>(new Set());
  const from = $derived(up ? left : right),
    to = $derived(up ? right : left);
  const use = $derived((list ?? []).filter(c => (c.kind !== 'extra' || extra) && !off.has(c.target)));
  const copies = $derived(use.filter(c => c.kind !== 'extra'));
  const gone = $derived(use.filter(c => c.kind === 'extra'));
  const shown = $derived((list ?? []).filter(c => c.kind !== 'extra' || extra));

  async function compare() {
    if (job) return void invoke('cancel_job', { job });
    list = null;
    off = new Set();
    note = '';
    job = crypto.randomUUID();
    try {
      list = await invoke<Change[]>('fs_compare', {
        id: job,
        from: from.tab,
        to: to.tab,
        source: from.path,
        target: to.path
      });
    } catch (e) {
      note = String(e);
    } finally {
      job = '';
    }
  }
  function flip(c: Change) {
    const s = new Set(off);
    if (!s.delete(c.target)) s.add(c.target);
    off = s;
  }
  async function start() {
    if (
      gone.length &&
      !(await ui.confirm(
        t('Delete {0} items that only exist at the target?', gone.length),
        gone
          .slice(0, 10)
          .map(c => c.target)
          .concat(gone.length > 10 ? [t('and {0} more', gone.length - 10)] : [])
          .join('\n') +
          (to.tab
            ? '\n\n' + (settings.history ? t('You can bring them back from the history.') : t('This cannot be undone.'))
            : ''),
        t('Delete'),
        true
      ))
    )
      return;
    onclose();
    transfer(
      from.tab,
      to.tab,
      copies.map(c => ({ path: c.source, name: c.name.split('/').pop()!, dir: c.dir, to: c.target_dir })),
      to.path,
      'replace'
    );
    if (gone.length)
      await to.run(t('Deleting...'), async () => {
        await removeFrom(
          to.tab,
          gone.map(c => ({ path: c.target, name: c.name, dir: c.dir }))
        );
        await to.load(to.path);
      });
  }
  onMount(() => () => {
    if (job) invoke('cancel_job', { job });
  });
</script>

<Modal title={t('Synchronize folders')} width={760} {onclose}>
  <div class="form">
    <div class="row">
      <label>
        {t('Direction')}<select
          bind:value={up}
          onchange={() => {
            list = null;
          }}
        >
          <option value={true}>{name(left)} → {name(right)}</option>
          <option value={false}>{name(right)} → {name(left)}</option>
        </select>
      </label>
      <button class="fit main" onclick={compare}>{job ? t('Stop') : t('Compare')}</button>
    </div>
    <p class="mono">{from.path} → {to.path}</p>
    <label class="check">
      <input type="checkbox" bind:checked={extra} />
      {t('Also delete what only exists at the target')}
    </label>
    {#if job}<p>{t('Comparing...')}</p>{/if}
    {#if note}<p class="bad">{note}</p>{/if}
    {#if list}
      {#if !shown.length}<p>{t('Both folders have the same files.')}</p>
      {:else}
        <div class="list">
          {#each shown.slice(0, 1000) as c (c.kind + c.target)}
            <label class={c.kind}>
              <input type="checkbox" checked={!off.has(c.target)} onchange={() => flip(c)} />
              <span>{c.kind === 'new' ? t('New') : c.kind === 'changed' ? t('Changed') : t('Delete')}</span>
              <b>{c.name}{c.dir ? '/' : ''}</b>
              <small>{c.dir ? '' : size(c.size)}</small>
              <small class="d">{when(c.modified || c.old_modified)}</small>
            </label>
          {/each}
          {#if shown.length > 1000}<p>{t('and {0} more', shown.length - 1000)}</p>{/if}
        </div>
        <p>
          {t('{0} to copy, {1}', copies.length, size(copies.reduce((n, c) => n + c.size, 0)))}{gone.length
            ? ' · ' + t('{0} to delete', gone.length)
            : ''}
        </p>
      {/if}
    {/if}
  </div>
  <div class="actions">
    <button onclick={onclose}>{t('Close')}</button><button class="main" disabled={!use.length} onclick={start}>
      {t('Synchronize')}
    </button>
  </div>
</Modal>

<style>
  .list {
    max-height: 42vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--side);
    padding: 4px 0;
  }
  .form .list label {
    display: grid;
    grid-template-columns: auto 76px 1fr 80px 120px;
    gap: 10px;
    align-items: center;
    padding: 2px 10px;
  }
  .list label:hover {
    background: var(--bar);
  }
  .list span {
    color: var(--teal);
  }
  .changed span {
    color: var(--apricot);
  }
  .extra span {
    color: var(--red);
  }
  b {
    font-weight: 400;
    overflow-wrap: anywhere;
  }
  small {
    color: var(--dim);
    text-align: right;
  }
</style>
