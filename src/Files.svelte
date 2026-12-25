<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { open } from '@tauri-apps/plugin-dialog';
  import FilePane from './FilePane.svelte';
  import Icon from './Icon.svelte';
  import { saveSettings, settings, size } from './state.svelte';
  import { showHistory } from './history.svelte';
  import { t } from './i18n.svelte';
  import { Pane } from './pane.svelte';
  import { act, queue, remaining, transfer, transfers, unfinished } from './transfers.svelte';
  import type { Tab } from './types';

  let {
    tab,
    active,
    onhide,
    onmanager
  }: { tab: Tab; active: boolean; onhide: () => void; onmanager: (path: string) => void } = $props();
  // svelte-ignore state_referenced_locally
  const pane = new Pane(tab.id);
  onMount(() => () => pane.close());

  const mine = $derived(transfers().filter(x => (x.from === tab.id || x.to === tab.id) && unfinished(x)));
  const left = $derived(mine.reduce((n, x) => n + x.size - x.done, 0)),
    total = $derived(mine.reduce((n, x) => n + x.size, 0));

  $effect(() => {
    if (tab.state === 'on') untrack(() => setTimeout(() => pane.go(pane.path || tab.node.Opt.remoteDir || '.')));
  });
  $effect(() => {
    if (!settings.followFolder || !active || tab.state !== 'on') return;
    let last = '';
    const timer = setInterval(async () => {
      if (pane.busy) return;
      const now = await invoke<string>('ssh_cwd', { tab: tab.id }).catch(() => '');
      if (now && now !== last && now !== pane.path && !pane.busy) pane.go(now);
      last = now || last;
    }, 1500);
    return () => clearInterval(timer);
  });

  async function upload() {
    const f = await open({ multiple: true, title: t('Choose files to upload') });
    if (f)
      transfer(
        '',
        tab.id,
        f.map(path => ({ path, name: path.split(/[\\/]/).pop()!, dir: false })),
        pane.path
      );
  }
  async function download() {
    const picks = pane.sel.map(({ path, name, dir }) => ({ path, name, dir }));
    if (!picks.length) return pane.say(t('Select files to download first.'), true);
    const to = await open({
      directory: true,
      title: t('Save to folder'),
      defaultPath: settings.lastLocal || undefined
    });
    if (to) transfer(tab.id, '', picks, to);
  }
</script>

<div class="side">
  <div class="tools">
    <button class="flat wide" title={t('Two panels, like FileZilla')} onclick={() => onmanager(pane.path)}>
      <Icon name="split" />
      {t('File manager')}
    </button>
    <button class="flat" title={t('Upload files')} onclick={upload}><Icon name="upload" /></button>
    <button class="flat" title={t('Download')} onclick={download}><Icon name="download" /></button>
    <button
      class="flat"
      title={t('Bring back what was replaced or deleted on this server (Ctrl+Z)')}
      onclick={() => showHistory(tab.id)}
    >
      <Icon name="undo" />
    </button>
    <button
      class={['flat', { on: settings.followFolder }]}
      aria-pressed={settings.followFolder}
      title={t('Follow the folder of the terminal')}
      onclick={() => {
        settings.followFolder = !settings.followFolder;
        saveSettings();
      }}
    >
      <Icon name="follow" />
    </button>
    <button class="flat" title={t('Hide files')} onclick={onhide}><Icon name="side" /></button>
  </div>
  <FilePane {pane} {active} compact ondownload={download} online={tab.state === 'on'} />
  {#if mine.length}
    <div class="job">
      <progress value={total - left} max={total || 1}></progress>
      <span>
        {t('{0} files left', mine.length)}{queue.speed ? ` · ${size(queue.speed)}/s · ${remaining(left)}` : ''}
      </span>
      <button
        class="flat"
        onclick={() =>
          act(
            'stop',
            mine.map(x => x.id)
          )}
      >
        {t('Stop')}
      </button>
    </div>
  {/if}
</div>

<style>
  .side {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .side :global(.pane) {
    flex: 1;
    min-height: 0;
  }
  .tools {
    display: flex;
    padding: 4px 6px 0;
  }
  .tools .on {
    color: var(--teal);
  }
  .wide {
    margin-right: auto;
    overflow: hidden;
  }
  .job {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    padding: 5px 6px 5px 10px;
    font-size: 12.5px;
    color: var(--dim);
    border-top: 1px solid var(--line);
  }
  progress {
    grid-column: 1 / 3;
    width: 100%;
    height: 6px;
    accent-color: var(--teal);
  }
</style>
