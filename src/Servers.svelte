<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open } from '@tauri-apps/plugin-dialog';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import { served, toast } from './state.svelte';
  import { t } from './i18n.svelte';

  interface Server {
    kind: string;
    dir: string;
    write: boolean;
    urls: string[];
  }
  const kinds = [
    { id: 'http', name: 'HTTP', port: 8000, about: 'Download in a browser, or with curl and wget' },
    { id: 'ftp', name: 'FTP', port: 2121, about: 'For FTP programs. Any user name works' },
    { id: 'tftp', name: 'TFTP', port: 69, about: 'For routers, switches and network boot' }
  ];
  let kind = $state(kinds[0]),
    port = $state(kinds[0].port),
    dir = $state(''),
    write = $state(false),
    password = $state(''),
    running = $state<Server[]>([]),
    error = $state(''),
    busy = $state(false);
  const load = async () => (running = await invoke<Server[]>('serve_list'));
  load();

  async function choose() {
    dir = (await open({ directory: true, title: t('Folder to share') })) ?? dir;
  }
  async function start() {
    busy = true;
    error = '';
    try {
      await invoke('serve_start', { kind: kind.id, dir, port, write: write && kind.id !== 'http', password });
    } catch (e) {
      error = String(e);
    }
    await load();
    busy = false;
  }
  async function stop(k: string) {
    await invoke('serve_stop', { kind: k });
    load();
  }
</script>

{#each running as s (s.kind)}
  <div class="on">
    <div>
      <b>{s.kind.toUpperCase()}</b>
      <span>{s.dir}{s.write ? ` · ${t('uploads allowed')}` : ''}</span>
      {#each s.urls as url}<button
          class="flat mono"
          title={t('Copy')}
          onclick={() => {
            writeText(url);
            toast(t('Copied: {0}', url));
          }}
        >
          {url}
        </button>{/each}
    </div>
    <button class="fit" onclick={() => stop(s.kind)}>{t('Stop')}</button>
  </div>
{/each}
<div class="row">
  <label>
    {t('Kind')}<select bind:value={kind} onchange={() => (port = kind.port)}>
      {#each kinds as k}<option value={k}>{k.name}</option>{/each}
    </select>
  </label>
  <label>{t('Port')}<input type="number" min="1" max="65535" bind:value={port} /></label>
</div>
<p>{t(kind.about)}</p>
<div class="row pick">
  <label>{t('Folder to share')}<input bind:value={dir} spellcheck="false" /></label>
  <button class="fit" onclick={choose}>{t('Choose...')}</button>
</div>
{#if kind.id === 'ftp'}<label>
    {t('Password')}<input type="password" bind:value={password} autocomplete="new-password" />
  </label>{/if}
{#if kind.id !== 'http'}<label class="check">
    <input type="checkbox" bind:checked={write} />
    {t('Allow uploads and changes')}
  </label>{/if}
<p>{t('Everyone who can reach this computer can read the folder. Nothing is encrypted. Stop the server when done.')}</p>
<div class="row">
  <button class="main fit" disabled={busy || !dir || !port} onclick={start}>{t('Start')}</button>
</div>
{#if error}<p class="bad" role="alert">{error}</p>{/if}
{#if served.length}<pre class="mono">{served.join('\n')}</pre>{/if}

<style>
  .on {
    display: flex;
    gap: 10px;
    align-items: center;
    padding: 9px 12px;
    background: var(--raise);
    border-left: 3px solid var(--teal);
    border-radius: 7px;
  }
  .on > div {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-wrap: wrap;
    gap: 2px 10px;
    align-items: center;
    overflow-wrap: anywhere;
  }
  .on span {
    color: var(--soft);
  }
  .pick {
    align-items: end;
  }
  pre {
    margin: 0;
    padding: 8px 12px;
    background: var(--term);
    border-radius: 8px;
    max-height: 150px;
    overflow: auto;
    white-space: pre-wrap;
    user-select: text;
  }
</style>
