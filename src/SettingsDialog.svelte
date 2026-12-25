<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open as openFile, save as saveFile } from '@tauri-apps/plugin-dialog';
  import Modal from './Modal.svelte';
  import { app, isSession, saveSettings, settings, size, toast, ui, unlock, walk } from './state.svelte';
  import { languages, setLanguage, t } from './i18n.svelte';
  import { themes } from './themes';
  import { setupHistory } from './history.svelte';
  import { setup } from './transfers.svelte';

  let { onclose }: { onclose: () => void } = $props();
  let folder = $state('');
  let used = $state(0),
    sealed = $state(true);
  const measure = () => invoke<[number, boolean]>('history_size').then(r => ([used, sealed] = r));
  measure();
  async function empty() {
    if (
      !(await ui.confirm(
        t('Empty the history?'),
        t('What was replaced or deleted before can then no longer be brought back.'),
        t('Delete'),
        true
      ))
    )
      return;
    await invoke('history_forget', { ids: [] });
    measure();
  }
  invoke<string>('data_path').then(p => (folder = p));
  $effect(() => {
    JSON.stringify(settings);
    saveSettings();
  });

  let master = $state({ enabled: false, locked: false });
  const refresh = async () => (master = await invoke('master_status'));
  refresh();
  const open = () =>
    unlock()
      .catch(e => ui.alert(t('Notice'), String(e)))
      .then(refresh);
  async function setMaster(remove = false) {
    let password = '';
    if (!remove) {
      const ask = (title: string, text = '') => ui.push({ title, text, kind: 'password' });
      const a = await ask(
        t('New master password'),
        t('If you forget it, the saved passwords are lost and have to be typed again.')
      );
      if (!a) return;
      if (a.text.length < 8) return void ui.alert(t('Too short'), t('Use at least 8 characters.'));
      const b = await ask(t('Type it once more'));
      if (!b) return;
      if (a.text !== b.text) return void ui.alert(t('Not saved'), t('The two passwords are different.'));
      password = a.text;
    }
    try {
      await invoke('master_set', { password, ids: [...walk(app.sessions)].filter(isSession).map(n => n.Id) });
      toast(remove ? t('The master password was removed.') : t('The master password is set.'));
    } catch (e) {
      ui.alert(t('Not saved'), String(e));
    }
    refresh();
  }
  async function pickEditor() {
    const f = await openFile({ title: t('Choose the program'), multiple: false });
    if (f) settings.editor = f;
  }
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

{#snippet check(
  label: string,
  key: 'copyOnSelect' | 'rightClickPaste' | 'confirmPaste' | 'restoreTabs' | 'highlight' | 'toolbarText'
)}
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
      <label>
        {t('Font size')}<input
          type="number"
          min="7"
          max="40"
          bind:value={() => settings.fontSize, v => (settings.fontSize = v || 14)}
        />
      </label>
      <label>
        {t('Lines to keep')}<input
          type="number"
          min="100"
          max="200000"
          step="1000"
          bind:value={() => settings.scrollback, v => (settings.scrollback = v || 20000)}
        />
      </label>
    </div>
    {@render check(t('Copy when text is selected'), 'copyOnSelect')}
    {@render check(t('Paste with the right mouse button (Ctrl+right-click opens the menu)'), 'rightClickPaste')}
    {@render check(t('Ask before pasting several lines'), 'confirmPaste')}
    {@render check(t('Color errors and addresses'), 'highlight')}
    {@render check(t('Reopen the tabs from last time'), 'restoreTabs')}
    {@render check(t('Show names under the toolbar icons'), 'toolbarText')}
    <h3>{t('Files')}</h3>
    <div class="row">
      <label>
        {t('When a file already exists')}<select bind:value={settings.transferRule}>
          <option value="ask">{t('Ask')}</option>
          <option value="replace">{t('Replace')}</option>
          <option value="newer">{t('Replace if newer')}</option>
          <option value="rename">{t('Keep both')}</option>
          <option value="skip">{t('Skip')}</option>
        </select>
      </label>
      <label>
        {t('Files at the same time')}<input
          type="number"
          min="1"
          max="10"
          bind:value={settings.transferMax}
          onchange={setup}
        />
      </label>
    </div>
    <label>
      {t('Editor for files (F4)')}<span class="row">
        <input
          bind:value={() => settings.editor, v => (settings.editor = v.replace(/^\s*"(.*)"\s*$/, '$1'))}
          placeholder={t('The editor of this app')}
          spellcheck="false"
        /><button class="fit" type="button" onclick={pickEditor}>{t('Choose')}</button>
      </span>
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={settings.keepTime} onchange={setup} />
      {t('Keep the modification time of files')}
    </label>
    <label class="check">
      <input type="checkbox" bind:checked={settings.history} onchange={setupHistory} />
      {t('Keep what I replace or delete on servers, so I can undo it')}
    </label>
    {#if settings.history}
      <div class="row">
        <label>
          {t('Days to keep')}<input
            type="number"
            min="1"
            max="3650"
            bind:value={settings.historyDays}
            onchange={setupHistory}
          />
        </label>
        <label>
          {t('At most (MB)')}<input
            type="number"
            min="50"
            step="256"
            bind:value={settings.historyMax}
            onchange={setupHistory}
          />
        </label>
      </div>
      <p>
        {sealed
          ? t('The copies are encrypted on this computer. In use: {0}', size(used))
          : t('This system has no keychain, so the copies are not encrypted. In use: {0}', size(used))}
        <button class="fit" onclick={empty}>{t('Empty the history')}</button>
      </p>
    {/if}
    <h3>{t('Security')}</h3>
    <p>{t('A master password encrypts the saved passwords and is asked when the app starts.')}</p>
    <div class="row buttons">
      {#if master.locked}<button class="main fit" onclick={open}>{t('Unlock')}</button>
      {:else}<button class="fit" onclick={() => setMaster()}>
          {master.enabled ? t('Change the master password') : t('Set a master password')}
        </button>{/if}
      {#if master.enabled && !master.locked}
        <button class="fit" onclick={() => invoke('master_lock').then(refresh)}>{t('Lock now')}</button>
        <button class="fit" onclick={() => setMaster(true)}>{t('Remove it')}</button>
      {/if}
    </div>
    <div class="row"><button class="fit" onclick={exportAll}>{t('Export sessions')}</button></div>
    <p>
      {t('Data folder: {0}', folder)}
      <button
        class="fit"
        onclick={() => invoke('open_local', { path: folder }).catch(e => ui.alert(t('Notice'), String(e)))}
      >
        {t('Open folder')}
      </button>
    </p>
  </div>
  <div class="actions"><button class="main" onclick={onclose}>{t('Done')}</button></div>
</Modal>

<style>
  .buttons {
    flex-wrap: wrap;
  }
  h3 {
    font-size: 14px;
    font-weight: 600;
    margin: 8px 0 0;
  }
  p {
    user-select: text;
    overflow-wrap: anywhere;
  }
</style>
