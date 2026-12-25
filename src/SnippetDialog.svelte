<script lang="ts">
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import { app, saveSettings, settings, type, ui } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Snippet } from './types';

  let { onclose, run }: { onclose: () => void; run: (s: Snippet) => void } = $props();
  let edit = $state<Snippet | null>(null);
  const tab = $derived(app.tabs.find(x => x.id === app.active));

  function store(e: Event) {
    e.preventDefault();
    if (!edit?.text) return;
    edit.name = edit.name.trim() || edit.text.split('\n')[0].slice(0, 40);
    const i = settings.snippets.findIndex(s => s.id === edit!.id);
    if (i < 0) settings.snippets.push(edit);
    else settings.snippets[i] = edit;
    saveSettings();
    edit = null;
  }
  async function remove(s: Snippet) {
    if (!(await ui.confirm(t('Delete the snippet "{0}"?', s.name), '', t('Delete'), true))) return;
    settings.snippets.splice(
      settings.snippets.findIndex(x => x.id === s.id),
      1
    );
    saveSettings();
  }
</script>

<Modal title={t('Snippets')} width={600} {onclose}>
  {#if edit}
    <form class="form" onsubmit={store}>
      <label>{t('Name')}<input bind:value={edit.name} /></label>
      <label>
        {t('Text to type')}<textarea class="mono" rows="7" bind:value={edit.text} spellcheck="false"></textarea>
      </label>
      <p>{t('A line break presses Enter. Write {{name}} to be asked for a value each time.')}</p>
      <div class="actions">
        <button type="button" onclick={() => (edit = null)}>{t('Back')}</button><button class="main">
          {t('Save')}
        </button>
      </div>
    </form>
  {:else}
    {#each settings.snippets as s (s.id)}
      <div class="item">
        <div><b>{s.name}</b><small class="mono">{s.text}</small></div>
        <button class="flat" aria-label={t('Edit')} title={t('Edit')} onclick={() => (edit = $state.snapshot(s))}>
          <Icon name="edit" />
        </button><button class="flat" aria-label={t('Delete')} title={t('Delete')} onclick={() => remove(s)}>
          <Icon name="trash" />
        </button>
        <button
          class="main"
          disabled={tab?.state !== 'on'}
          onclick={() => {
            onclose();
            run(s);
          }}
        >
          {t('Run')}
        </button>
      </div>
    {:else}<p class="empty">
        {t('No snippets yet. Save commands you type often, or record what you type in a terminal.')}
      </p>{/each}
    <div class="actions">
      <button onclick={onclose}>{t('Close')}</button>
      <button
        disabled={tab?.state !== 'on'}
        onclick={() => {
          app.recording = '';
          onclose();
        }}
      >
        <Icon name="record" color="var(--red)" />
        {t('Record typing')}
      </button>
      <button class="main" onclick={() => (edit = { id: crypto.randomUUID(), name: '', text: '' })}>
        {t('New snippet')}
      </button>
    </div>
  {/if}
</Modal>

<style>
  .item {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 8px 8px 12px;
    background: var(--side);
    border-radius: 8px;
    margin-bottom: 6px;
  }
  .item div {
    flex: 1;
    min-width: 0;
  }
  small {
    display: block;
    color: var(--dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
