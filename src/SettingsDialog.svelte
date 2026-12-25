<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { save as saveFile } from '@tauri-apps/plugin-dialog';
  import Modal from './Modal.svelte';
  import { app, saveSettings, settings, ui } from './app.svelte';
  import { languages, setLanguage, t } from './i18n.svelte';
  import { themes } from './themes';

  let { onclose }: { onclose: () => void } = $props();
  let folder = $state('');
  invoke<string>('data_path').then(p => (folder = p));
  $effect(() => {
    JSON.stringify(settings);
    saveSettings();
  });

  async function exportAll() {
    const path = await saveFile({
      defaultPath: 'devqn-term-sessions.json',
      filters: [{ name: 'JSON', extensions: ['json'] }]
    });
    if (!path) return;
    try {
      await invoke('export_sessions', { path, sessions: $state.snapshot(app.sessions) });
      ui.alert(t('Sessions exported'), `${path}\n\n${t('Passwords are not included.')}`);
    } catch (e) {
      ui.alert(t('Export failed'), String(e));
    }
  }
</script>

{#snippet check(label: string, key: 'copyOnSelect' | 'rightClickPaste' | 'confirmPaste' | 'restoreTabs')}
  <label class="check"><input type="checkbox" bind:checked={settings[key]} /> {label}</label>
{/snippet}

<Modal title={t('Settings')} width={540} {onclose}>
  <div class="form">
    <div class="row">
      <label>
        {t('Language')}<select bind:value={settings.language} onchange={() => setLanguage(settings.language)}>
          {#each languages as l}<option value={l.code}>{l.name}</option>{/each}
        </select>
      </label>
      <label>
        {t('Appearance')}<select bind:value={settings.theme}>
          <option value="system">{t('Same as the system')}</option><option value="dark">{t('Dark')}</option><option
            value="light"
          >
            {t('Light')}
          </option>
        </select>
      </label>
    </div>
    <div class="row">
      <label>
        {t('Terminal colors')}<select bind:value={settings.termTheme}>
          {#each Object.entries(themes) as [id, x]}<option value={id}>{x.name}</option>{/each}
        </select>
      </label>
      <label>
        {t('Terminal font')}<input bind:value={settings.font} placeholder="Cascadia Mono" spellcheck="false" />
      </label>
    </div>
    <div class="row">
      <label>{t('Font size')}<input type="number" min="7" max="40" bind:value={settings.fontSize} /></label>
      <label>
        {t('Lines to keep')}<input type="number" min="100" max="200000" step="1000" bind:value={settings.scrollback} />
      </label>
    </div>
    {@render check(t('Copy when text is selected'), 'copyOnSelect')}
    {@render check(t('Paste with the right mouse button'), 'rightClickPaste')}
    {@render check(t('Ask before pasting several lines'), 'confirmPaste')}
    {@render check(t('Reopen the tabs from last time'), 'restoreTabs')}
    <div class="row"><button class="fit" onclick={exportAll}>{t('Export sessions')}</button></div>
    <p>{t('Data folder: {0}', folder)}</p>
  </div>
  <div class="actions"><button class="main" onclick={onclose}>{t('Done')}</button></div>
</Modal>

<style>
  p {
    user-select: text;
    overflow-wrap: anywhere;
  }
</style>
