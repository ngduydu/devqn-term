<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import { focused, size, when } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Pane } from './pane.svelte';
  import { folderOf } from './transfers.svelte';
  import type { Entry } from './types';

  let { pane, onclose }: { pane: Pane; onclose: () => void } = $props();
  let pattern = $state(''),
    job = $state(''),
    list = $state.raw<Entry[]>([]),
    note = $state('');
  // svelte-ignore state_referenced_locally
  const dir = pane.path;

  async function search(e: SubmitEvent) {
    e.preventDefault();
    if (job) return void invoke('cancel_job', { job });
    if (!pattern.trim()) return;
    list = [];
    note = '';
    const id = (job = crypto.randomUUID());
    try {
      await invoke('fs_find', { tab: pane.tab, id, dir, pattern: pattern.trim() });
      note = list.length ? t('Found {0}.', list.length) : t('Nothing was found.');
    } catch (e) {
      note = String(e);
    } finally {
      job = '';
    }
  }
  async function jump(x: Entry) {
    onclose();
    if (await pane.go(folderOf(x.path))) {
      pane.picked = new Set([x.path]);
      pane.cursor = x.path;
    }
  }
  onMount(() => {
    const off = listen<{ job: string; entries: Entry[] }>('found', e => {
      if (e.payload.job === job) list = [...list, ...e.payload.entries];
    });
    return () => {
      if (job) invoke('cancel_job', { job });
      off.then(f => f());
    };
  });
</script>

<Modal title={t('Search in {0}', dir)} width={720} {onclose}>
  <form onsubmit={search}>
    <input bind:value={pattern} {@attach focused} placeholder={t('Part of the name, or a pattern like *.log')} />
    <button class="main">{job ? t('Stop') : t('Search')}</button>
  </form>
  <div class="list">
    {#each list.slice(0, 500) as x (x.path)}
      <button class="flat" onclick={() => jump(x)}>
        <Icon name={x.dir ? 'folder' : 'file'} color={x.dir ? 'var(--apricot)' : 'var(--dim)'} />
        <span>{x.path.slice(dir.length).replace(/^[\\/]/, '')}</span>
        <small>{x.dir ? '' : size(x.size)}</small><small class="d">{when(x.modified)}</small>
      </button>
    {/each}
  </div>
  <p>{job ? t('Searching... {0} found', list.length) : note}</p>
  <div class="actions"><button onclick={onclose}>{t('Close')}</button></div>
</Modal>

<style>
  form {
    display: flex;
    gap: 8px;
  }
  .list {
    height: 46vh;
    overflow: auto;
    margin-top: 12px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--side);
  }
  .list button {
    display: flex;
    width: 100%;
    border-radius: 0;
  }
  span {
    flex: 1;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  small {
    color: var(--dim);
  }
  .d {
    width: 120px;
  }
  p {
    color: var(--dim);
    margin: 8px 0 0;
    min-height: 1.4em;
  }
</style>
