<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open } from '@tauri-apps/plugin-dialog';
  import Modal from './Modal.svelte';
  import { app, save, ui, when } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Node } from './types';

  let { onclose }: { onclose: () => void } = $props();
  interface Source {
    app: string;
    source: string;
    modified: number;
    sessions: number;
  }
  let found = $state<Source[] | null>(null);
  invoke<Source[]>('find_imports').then(v => (found = v));
  const names: Record<string, string> = { 'putty:': 'Windows Registry', 'winscp:': 'Windows Registry' };

  async function load(source: string) {
    try {
      const r = await invoke<{ sessions: Node[]; added: number; existing: number; skipped: number }>(
        'import_sessions',
        { source, sessions: $state.snapshot(app.sessions) }
      );
      app.sessions = r.sessions;
      save();
      onclose();
      ui.alert(
        t('{0} sessions imported', r.added),
        [
          r.existing ? t('{0} were already in your list.', r.existing) : '',
          r.skipped ? t('{0} were skipped because their type is not supported.', r.skipped) : '',
          t('Passwords are not imported. You will be asked the first time you connect.')
        ]
          .filter(Boolean)
          .join('\n')
      );
    } catch (e) {
      ui.alert(t('Import failed'), String(e));
    }
  }
  async function choose(directory: boolean) {
    const f = await open({
      directory,
      title: t('Choose a session list'),
      filters: directory
        ? undefined
        : [
            {
              name: t('Session lists'),
              extensions: ['ini', 'mxtsessions', 'xml', 'rdg', 'rdp', 'reg', 'csv', 'json', 'xsh', 'remmina', '*']
            }
          ]
    });
    if (f) load(f);
  }
</script>

<Modal title={t('Import sessions')} width={600} {onclose}>
  {#if !found}<p class="empty">{t('Looking for other programs...')}</p>
  {:else if found.length}
    <p>{t('Found on this computer:')}</p>
    {#each found as f}
      <div class="source">
        <div>
          <b>{f.app}</b> <span>{t('{0} sessions', f.sessions)}{f.modified ? ', ' + when(f.modified) : ''}</span><small>
            {names[f.source] ?? f.source}
          </small>
        </div>
        <button class="main" onclick={() => load(f.source)}>{t('Import')}</button>
      </div>
    {/each}
  {:else}<p class="empty">{t('No other program was found on this computer.')}</p>{/if}
  <p>
    {t(
      'You can also open a file or folder from MobaXterm, PuTTY, mRemoteNG, RDCMan, WinSCP, FileZilla, Xshell, SecureCRT, Remmina, electerm, OpenSSH, .rdp files or CSV.'
    )}
  </p>
  <div class="actions">
    <button onclick={onclose}>{t('Cancel')}</button><button onclick={() => choose(true)}>
      {t('Open folder')}
    </button><button class={{ main: !found?.length }} onclick={() => choose(false)}>{t('Open file')}</button>
  </div>
</Modal>

<style>
  p {
    color: var(--soft);
    margin: 0 0 10px;
  }
  .source + p {
    margin-top: 16px;
  }
  .source {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    background: var(--side);
    border-radius: 8px;
    margin-bottom: 6px;
  }
  .source div {
    flex: 1;
    min-width: 0;
  }
  span {
    color: var(--dim);
  }
  small {
    display: block;
    color: var(--dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
