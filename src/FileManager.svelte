<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import DiffDialog from './DiffDialog.svelte';
  import FilePane from './FilePane.svelte';
  import Icon from './Icon.svelte';
  import Queue from './Queue.svelte';
  import SyncDialog from './SyncDialog.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { app, byId, drag, reconnect, save, saveSettings, settings, toast, ui } from './state.svelte';
  import { showHistory } from './history.svelte';
  import { t } from './i18n.svelte';
  import { Pane } from './pane.svelte';
  import type { Bookmark, Entry, Tab } from './types';

  let {
    tab,
    active,
    start = '',
    onback
  }: {
    tab: Tab;
    active: boolean;
    /** Folder of the server to open first. */
    start?: string;
    /** Goes back to the terminal of an SSH tab. */
    onback?: () => void;
  } = $props();
  const left = new Pane(),
    // svelte-ignore state_referenced_locally
    right = new Pane(tab.id);
  let share = $state(50),
    comparing = $state(false),
    together = $state(false),
    syncing = $state(false),
    menu = $state<{ x: number; y: number } | null>(null),
    diff = $state(false),
    body: HTMLDivElement;

  /** Tabs that can take the place of this computer, to copy from server to server. */
  const others = $derived(
    app.tabs.filter(x => x.id !== tab.id && x.state === 'on' && ['Ssh', 'Sftp', 'Ftp'].includes(x.node.Kind))
  );
  const label = (p: Pane) =>
    p.tab ? (app.tabs.find(x => x.id === p.tab)?.node.Name ?? t('Closed tab')) : t('This computer');
  const online = $derived(!left.tab || others.some(x => x.id === left.tab));
  const bookmarks = $derived(settings.bookmarks.filter(b => b.session === tab.node.Id));
  const pair = $derived.by(() => {
    const [a, b] = [left.sel, right.sel];
    const file = (x: Entry[]) => (x.length === 1 && !x[0].dir ? x[0] : null);
    const x = file(a),
      y = file(b);
    if (x && y) return [x, y];
    // One selected file is compared with the one of the same name
    const twin = (e: Entry | null, p: Pane) => (e && p.list.find(o => !o.dir && o.name === e.name)) || null;
    if (x && !b.length) return twin(x, right) ? [x, twin(x, right)!] : null;
    if (y && !a.length) return twin(y, left) ? [twin(y, left)!, y] : null;
    return null;
  });
  // ---- Upload changes of a local folder automatically ----
  let watch = $state<{ root: string; target: string } | null>(null),
    trouble = $state('');
  // svelte-ignore state_referenced_locally
  invoke<typeof watch>('watch_get', { tab: tab.id }).then(w => (watch = w));
  onMount(() => {
    const off = listen<{ tab: string; error: string }>('watched', ({ payload: x }) => {
      if (x.tab === tab.id) trouble = x.error;
    });
    return () => void off.then(f => f());
  });
  async function toggleWatch() {
    trouble = '';
    if (watch) {
      await invoke('watch_stop', { tab: tab.id });
      watch = null;
      return;
    }
    const w = { root: left.path, target: right.path };
    const ok = await ui.confirm(
      t('Upload every change from now on?'),
      `${w.root}\n→ ${label(right)}: ${w.target}\n\n` +
        t(
          'Files you add or save in this folder replace the ones on the server, folders included. Nothing is deleted there. It stops when you close the tab.'
        ),
      t('Start')
    );
    if (!ok) return;
    try {
      await invoke('watch_start', { tab: tab.id, ...w });
      watch = w;
    } catch (e) {
      toast(String(e), true);
    }
  }
  // The pair must not change while its dialog is open
  let pairOpen = $state.raw<Entry[]>([]);

  function marksOf(mine: Pane, other: Pane) {
    if (!comparing) return undefined;
    const map = new Map<string, 'only' | 'newer' | 'older' | 'size'>();
    const there = new Map(other.list.map(e => [e.name, e]));
    for (const e of mine.list) {
      const o = there.get(e.name);
      if (!o || o.dir !== e.dir) map.set(e.name, 'only');
      else if (!e.dir && e.modified > o.modified + 2) map.set(e.name, 'newer');
      else if (!e.dir && e.modified < o.modified - 2) map.set(e.name, 'older');
      else if (!e.dir && e.size !== o.size) map.set(e.name, 'size');
    }
    return map;
  }
  const leftMarks = $derived(marksOf(left, right)),
    rightMarks = $derived(marksOf(right, left));

  /** Opens a folder, and the one with the same name on the other side when both move together. */
  async function open(p: Pane, other: Pane, path: string, name: string) {
    const twin = together ? other.list.find(e => e.dir && e.name === name)?.path : undefined;
    const ok = await p.go(path);
    if (ok && twin) other.go(twin);
    else if (ok && together) other.say(t('There is no folder "{0}" here.', name), true);
  }

  /** Plain FTP: the password and the files can be read on the way. */
  let plain = $state(false);
  $effect(() => {
    if (tab.state === 'on' && tab.node.Kind === 'Ftp')
      invoke<boolean>('files_encrypted', { tab: tab.id })
        .then(ok => (plain = !ok))
        .catch(() => {});
  });
  // First connection and every reconnection
  $effect(() => {
    if (tab.state === 'on')
      untrack(() => setTimeout(() => right.go(right.path || start || tab.node.Opt.remoteDir || '.')));
  });
  $effect(() => {
    // The other server was closed
    if (!online)
      untrack(() => {
        left.tab = '';
        setTimeout(() => left.go(settings.lastLocal || '.'));
      });
  });
  onMount(() => {
    (async () => {
      const first = tab.node.Opt.localDir || settings.lastLocal;
      if (!first || !(await left.go(first))) await left.go('.');
    })();
    return () => {
      left.close();
      right.close();
    };
  });

  async function addBookmark() {
    const name = await ui.prompt(t('Name of the bookmark'), right.path.split('/').pop() || right.path);
    if (!name) return;
    settings.bookmarks.push({
      id: crypto.randomUUID(),
      session: tab.node.Id,
      name,
      local: left.tab ? '' : left.path,
      remote: right.path
    });
    saveSettings();
    toast(t('Bookmark added.'));
  }
  function openBookmark(b: Bookmark) {
    if (b.local && !left.tab) left.go(b.local);
    right.go(b.remote);
  }
  function setStart() {
    // "Open files only" works on a copy, so change the session itself too
    for (const n of [tab.node, byId(tab.node.Id)])
      if (n) n.Opt = { ...n.Opt, localDir: left.tab ? '' : left.path, remoteDir: right.path };
    save();
    toast(t('This session now starts in these folders.'));
  }
</script>

<svelte:window onclick={() => (menu = null)} />
<div class="wrap">
  <div class="tools">
    {#if onback}<button class="flat" onclick={onback}><Icon name="ssh" /> {t('Back to the terminal')}</button>{/if}
    <button
      class={['flat', { on: comparing }]}
      aria-pressed={comparing}
      title={t('Marks what is missing, newer or different on each side')}
      onclick={() => (comparing = !comparing)}
    >
      <Icon name="compare" />
      {t('Show differences')}
    </button>
    <button
      class={['flat', { on: together }]}
      aria-pressed={together}
      title={t('Opens the folder with the same name on both sides')}
      onclick={() => (together = !together)}
    >
      <Icon name="chain" />
      {t('Browse both together')}
    </button>
    <button class="flat" onclick={() => (syncing = true)} disabled={tab.state !== 'on' || !left.path}>
      <Icon name="sync" />
      {t('Synchronize')}
    </button>
    <button
      class={['flat', { on: watch }]}
      aria-pressed={!!watch}
      title={t('Uploads files as soon as you save them on this computer')}
      onclick={toggleWatch}
      disabled={!watch && (tab.state !== 'on' || !!left.tab || !left.path || !right.path)}
    >
      <Icon name="upload" />
      {t('Auto upload')}
    </button>
    <button
      class="flat"
      disabled={!pair}
      title={t('Select a text file that exists on both sides')}
      onclick={() => {
        pairOpen = pair!;
        diff = true;
      }}
    >
      <Icon name="edit" />
      {t('Compare files')}
    </button>
    <button
      class="flat"
      disabled={tab.state !== 'on'}
      title={t('Bring back what was replaced or deleted on this server (Ctrl+Z)')}
      onclick={() => showHistory(tab.id)}
    >
      <Icon name="undo" />
      {t('Undo')}
    </button>
    <button
      class={['flat', { on: settings.showHidden }]}
      aria-pressed={settings.showHidden}
      onclick={() => {
        settings.showHidden = !settings.showHidden;
        saveSettings();
      }}
    >
      <Icon name="eye" />
      {t('Hidden files')}
    </button>
    <button
      class="flat"
      onclick={e => {
        e.stopPropagation();
        const r = e.currentTarget.getBoundingClientRect();
        menu = { x: Math.min(r.left, innerWidth - 280), y: r.bottom + 4 };
      }}
    >
      <Icon name="star" />
      {t('Bookmarks')}
    </button>
  </div>
  {#if watch}<div class={['watching', { bad: trouble }]} role="status">
      {t('Auto upload: {0} → {1}', watch.root, watch.target)}{trouble ? ` · ${trouble}` : ''}
    </div>{/if}
  <div class="body" bind:this={body} style:grid-template-columns="minmax(0, {share}fr) 34px minmax(0, {100 - share}fr)">
    <section>
      <header>
        <Icon name={left.tab ? 'ssh' : 'pc'} size={14} />
        <select
          value={left.tab}
          aria-label={t('Left side')}
          onchange={e => {
            left.tab = e.currentTarget.value;
            left.list = [];
            left.go(left.tab ? '.' : settings.lastLocal || '.');
          }}
        >
          <option value="">{t('This computer')}</option>
          {#each others as x (x.id)}<option value={x.id}>{x.node.Name}</option>{/each}
        </select>
      </header>
      <FilePane
        pane={left}
        {active}
        {online}
        marks={leftMarks}
        onsend={() => left.send(right)}
        onopen={(p, n) => open(left, right, p, n)}
      />
    </section>
    <div class="mid">
      <button
        class="flat"
        title={t('Copy to the right')}
        disabled={!left.sel.length || tab.state !== 'on'}
        onclick={() => left.send(right)}
      >
        <Icon name="right" />
      </button>
      <button
        class="flat"
        title={t('Copy to the left')}
        disabled={!right.sel.length || tab.state !== 'on'}
        onclick={() => right.send(left)}
      >
        <Icon name="left" />
      </button>
      <div
        class="grip"
        role="separator"
        aria-orientation="vertical"
        onpointerdown={e => {
          const s = share,
            w = body.clientWidth;
          drag(e, d => (share = Math.min(80, Math.max(20, s + (d / w) * 100))));
        }}
      ></div>
    </div>
    <section>
      <header>
        <Icon name="ssh" size={14} /> <strong>{tab.node.Name}</strong>
        {#if plain}<span
            class="plain"
            title={t(
              'Anyone on the way can read the password and the files. Turn on TLS in the session, or use SFTP if the server has it.'
            )}
          >
            <Icon name="warn" size={13} />
            {t('Not encrypted')}
          </span>{/if}
        {#if tab.state === 'off' && onback}<button class="main small" onclick={() => reconnect(tab)}>
            <Icon name="refresh" size={13} />
            {t('Reconnect')}
          </button>{/if}
      </header>
      <FilePane
        pane={right}
        {active}
        online={tab.state === 'on'}
        marks={rightMarks}
        onsend={() => right.send(left)}
        onopen={(p, n) => open(right, left, p, n)}
      />
    </section>
  </div>
  <Queue />
</div>
{#if menu}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    {#each bookmarks as b (b.id)}
      <div class="mark">
        <button onclick={() => openBookmark(b)} title="{b.local}\n{b.remote}">
          <Icon name="star" size={13} />
          {b.name}
        </button>
        <button
          title={t('Delete')}
          onclick={() => {
            settings.bookmarks = settings.bookmarks.filter(x => x.id !== b.id);
            saveSettings();
          }}
        >
          <Icon name="close" size={11} />
        </button>
      </div>
    {/each}
    {#if bookmarks.length}<hr />{/if}
    <button onclick={addBookmark} disabled={!tab.stored}>{t('Bookmark these two folders')}</button>
    <button onclick={setStart} disabled={!tab.stored}>{t('Always start in these folders')}</button>
  </div>
{/if}
{#if syncing}<SyncDialog {left} {right} name={label} onclose={() => (syncing = false)} />{/if}
{#if diff}<DiffDialog
    a={{ tab: left.tab, path: pairOpen[0].path, label: label(left) }}
    b={{ tab: right.tab, path: pairOpen[1].path, label: label(right) }}
    onclose={() => (diff = false)}
    onsaved={() => {
      left.refresh();
      right.refresh();
    }}
  />{/if}

<style>
  .watching {
    padding: 5px 14px;
    background: var(--raise);
    border-left: 3px solid var(--teal);
    overflow-wrap: anywhere;
  }
  .watching.bad {
    border-left-color: var(--red);
  }
  .wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: var(--side);
  }
  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 4px 6px;
    background: var(--bar);
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .tools .on {
    color: var(--teal);
  }
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
  }
  section {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  section :global(.pane) {
    flex: 1;
    min-height: 0;
  }
  header {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 4px 10px 0;
    height: 32px;
    flex: none;
  }
  header strong {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plain {
    display: flex;
    align-items: center;
    gap: 4px;
    color: #d9a441;
    font-size: 12px;
    white-space: nowrap;
  }
  select {
    width: auto;
    max-width: 100%;
    padding: 2px 26px 2px 8px;
    font-weight: 600;
  }
  .small {
    padding: 2px 10px;
    margin-left: auto;
  }
  .mid {
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: center;
    gap: 6px;
    background: var(--bar);
    border-inline: 1px solid var(--line);
    position: relative;
  }
  .mid button {
    z-index: 1;
    padding: 7px;
  }
  .grip {
    position: absolute;
    inset: 0;
    cursor: col-resize;
    touch-action: none;
  }
  .menu {
    min-width: 260px;
  }
  .mark {
    display: flex;
  }
  .mark button:first-child {
    flex: 1;
  }
</style>
