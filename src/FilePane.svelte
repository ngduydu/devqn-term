<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import ChmodDialog from './ChmodDialog.svelte';
  import Editor from './Editor.svelte';
  import FindDialog from './FindDialog.svelte';
  import Icon from './Icon.svelte';
  import { decode, fold, settings, size, ui, when } from './state.svelte';
  import { showHistory } from './history.svelte';
  import { t } from './i18n.svelte';
  import { dragged, panes, type Pane, type SortKey } from './pane.svelte';
  import { onArrive, transfer } from './transfers.svelte';
  import type { Entry } from './types';

  let {
    pane,
    active,
    compact = false,
    online = true,
    marks,
    onsend,
    onopen,
    ondownload
  }: {
    pane: Pane;
    active: boolean;
    /** Narrow panel next to a terminal: only names and sizes. */
    compact?: boolean;
    online?: boolean;
    /** Result of comparing both sides, by name. */
    marks?: Map<string, 'only' | 'newer' | 'older' | 'size'>;
    /** Copies the selection to the other side. */
    onsend?: () => void;
    /** Opens a folder, so that both sides can move together. */
    onopen?: (path: string, name: string) => void;
    /** Asks where to save, for a pane without another side. */
    ondownload?: () => void;
  } = $props();

  const ROW = 26;
  let box: HTMLDivElement, rows: HTMLDivElement, pathBox: HTMLInputElement;
  let typed = $state(''),
    top = $state(0),
    height = $state(400),
    hover = $state(false),
    chmod = $state(false),
    finding = $state(false),
    filtering = $state(false);
  let menu = $state<{ x: number; y: number } | null>(null),
    edit = $state.raw<{ path: string; text: string; encode: (s: string) => string } | null>(null);
  const first = $derived(Math.max(0, Math.floor(top / ROW) - 6));
  const part = $derived(pane.shown.slice(first, first + Math.ceil(height / ROW) + 12));
  const bytes = $derived(pane.sel.reduce((n, e) => n + (e.dir ? 0 : e.size), 0));
  const one = $derived(pane.sel.length === 1 ? pane.sel[0] : null);
  const windows = navigator.userAgent.includes('Windows');

  $effect(() => {
    typed = pane.path;
    if (rows) rows.scrollTop = 0;
  });

  const open = (path: string, name: string) => (onopen ? onopen(path, name) : pane.go(path));
  async function enter(x: Entry) {
    if (x.dir) return open(x.path, x.name);
    if (x.link) {
      // A link may point to a folder
      pane.busy = true;
      try {
        return await pane.load(x.path);
      } catch {
        /* it points to a file */
      } finally {
        pane.busy = false;
      }
    }
    if (onsend) onsend();
    else editHere(x);
  }
  async function editHere(x: Entry) {
    const file = await pane.run(t('Opening...'), async () =>
      decode(await invoke<ArrayBuffer>('fs_read', { tab: pane.tab, path: x.path }))
    );
    if (file) edit = { path: x.path, ...file };
  }
  const editOutside = (x: Entry) =>
    pane.run(t('Opening...'), () =>
      pane.tab
        ? invoke('edit_outside', { tab: pane.tab, path: x.path, editor: settings.editor })
        : invoke('edit_local', { path: x.path, editor: settings.editor })
    );
  /** F4 follows the editor chosen in Settings, on both sides. */
  const f4Outside = $derived(!!settings.editor);
  async function openLocal(x: Entry) {
    if (
      /\.(exe|com|bat|cmd|scr|msi|lnk|js|vbs|ps1|reg|jar|hta)$/i.test(x.name) &&
      !(await ui.confirm(t('Run this program?'), x.path, t('Run')))
    )
      return;
    await pane.run(t('Opening...'), () => invoke('open_local', { path: x.path }));
  }

  // ---- Selection ----
  function pick(e: MouseEvent | KeyboardEvent, x: Entry) {
    const list = pane.shown;
    if (e.shiftKey && pane.cursor) {
      const a = Math.max(
          0,
          list.findIndex(y => y.path === anchor)
        ),
        b = list.indexOf(x);
      pane.picked = new Set(list.slice(Math.min(a, b), Math.max(a, b) + 1).map(y => y.path));
    } else if (e instanceof MouseEvent && (e.ctrlKey || e.metaKey)) {
      const s = new Set(pane.picked);
      if (!s.delete(x.path)) s.add(x.path);
      pane.picked = s;
      anchor = x.path;
    } else {
      pane.picked = new Set([x.path]);
      anchor = x.path;
    }
    pane.cursor = x.path;
  }
  let anchor = '';
  function step(e: KeyboardEvent, to: (i: number, n: number) => number) {
    const list = pane.shown;
    if (!list.length) return;
    const now = list.findIndex(y => y.path === pane.cursor);
    const i = Math.min(list.length - 1, Math.max(0, to(now, list.length)));
    pick(e, list[i]);
    // The row ".." comes before the list
    const y = (pane.parent === null ? i : i + 1) * ROW;
    if (y < rows.scrollTop) rows.scrollTop = i ? y : 0;
    else if (y + ROW > rows.scrollTop + rows.clientHeight) rows.scrollTop = y + ROW - rows.clientHeight;
  }
  let word = '',
    wordAt = 0;
  function key(e: KeyboardEvent) {
    const mod = e.ctrlKey || e.metaKey;
    const page = Math.max(1, Math.floor(rows.clientHeight / ROW) - 1);
    if (e.key === 'ArrowDown') step(e, i => i + 1);
    else if (e.key === 'ArrowUp') step(e, i => (i < 0 ? 0 : i - 1));
    else if (e.key === 'PageDown') step(e, i => i + page);
    else if (e.key === 'PageUp') step(e, i => i - page);
    else if (e.key === 'Home') step(e, () => 0);
    else if (e.key === 'End') step(e, (_, n) => n - 1);
    else if (e.key === 'Delete') pane.remove();
    else if (e.key === 'F2') pane.rename();
    else if (e.key === 'F4' && one && !one.dir) (f4Outside ? editOutside : editHere)(one);
    else if (e.key === 'F5') pane.refresh();
    else if (e.key === 'F7') pane.mkdir();
    else if (e.key === 'Backspace') pane.up();
    else if (e.key === 'Enter' && one) enter(one);
    else if (e.key === 'Enter' && pane.sel.length) onsend?.();
    else if (mod && e.code === 'KeyA') pane.picked = new Set(pane.shown.map(x => x.path));
    else if (mod && e.code === 'KeyF') filtering = true;
    else if (mod && e.code === 'KeyZ' && pane.tab) showHistory(pane.tab);
    else if (mod && e.code === 'KeyC') copyPath();
    else if (e.key.length === 1 && !mod && !e.altKey) {
      // Typing jumps to a name
      word = Date.now() - wordAt > 900 ? e.key : word + e.key;
      wordAt = Date.now();
      const i = pane.shown.findIndex(x => x.name.toLowerCase().startsWith(word.toLowerCase()));
      if (i >= 0) step(e, () => i);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }
  const copyPath = () => writeText((pane.sel.map(x => x.path).join('\n') || pane.path).trim());
  function sort(k: SortKey) {
    if (pane.key === k) pane.desc = !pane.desc;
    else {
      pane.key = k;
      pane.desc = k !== 'name';
    }
  }

  // ---- Dragging files to another pane or folder ----
  let from = $state.raw<{ x: number; y: number; entry: Entry } | null>(null);
  function moving(e: PointerEvent) {
    if (!from || (!dragged.on && Math.hypot(e.clientX - from.x, e.clientY - from.y) < 6)) return;
    if (!dragged.on) {
      if (!pane.picked.has(from.entry.path)) pane.picked = new Set([from.entry.path]);
      Object.assign(dragged, { on: true, count: pane.sel.length, name: from.entry.name });
    }
    const el = document.elementFromPoint(e.clientX, e.clientY);
    const dir = el?.closest<HTMLElement>('[data-dir]')?.dataset.dir ?? '';
    Object.assign(dragged, {
      x: e.clientX,
      y: e.clientY,
      over: el?.closest<HTMLElement>('[data-pane]')?.dataset.pane ?? '',
      dir: pane.picked.has(dir) ? '' : dir
    });
  }
  function dropped() {
    const was = dragged.on;
    from = null;
    dragged.on = false;
    const to = panes.get(dragged.over);
    if (!was || !to) return;
    const dir = dragged.dir || to.path;
    if (to.tab !== pane.tab) pane.send(to, dir);
    else if (dir !== pane.path) pane.move(pane.sel, dir);
  }

  onMount(() => {
    let timer = 0;
    const off = onArrive((tab, dir) => {
      if (tab !== pane.tab) return;
      // A new folder shows up here when the first file inside arrives
      const same = (a: string, b: string) => a.replace(/[\\/]+$/, '') === b.replace(/[\\/]+$/, '');
      if (!same(dir, pane.path) && !dir.startsWith(pane.path)) return;
      clearTimeout(timer);
      timer = window.setTimeout(() => !pane.busy && pane.load(pane.path).catch(() => {}), 500);
    });
    const drop = getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (!active || !online || !box) return;
      if (p.type === 'leave') return void (hover = false);
      const r = box.getBoundingClientRect(),
        x = p.position.x / devicePixelRatio,
        y = p.position.y / devicePixelRatio,
        inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
      hover = inside && p.type !== 'drop';
      if (p.type !== 'drop' || !inside || !p.paths.length) return;
      const picks = p.paths.map(path => ({
        path,
        name:
          path
            .replace(/[\\/]+$/, '')
            .split(/[\\/]/)
            .pop() ?? path,
        dir: false
      }));
      transfer('', pane.tab, picks, pane.path);
    });
    return () => {
      clearTimeout(timer);
      off();
      drop.then(f => f());
    };
  });
  // ---- Folders used last, under the path ----
  let recalling = $state(false),
    all = $state(false),
    at = $state(-1);
  const recalled = $derived.by(() => {
    if (!recalling || (!all && typed === pane.path && typed)) return [];
    if (all) return pane.recent.filter(x => x !== pane.path);
    const q = fold(typed.trim());
    return pane.recent.filter(x => x !== pane.path && fold(x).includes(q));
  });
  /** The arrow opens the whole list, and closes it again. */
  function unfold() {
    const open = recalling && all;
    pathBox.focus();
    [recalling, all, at] = [!open, !open, -1];
  }
  function recall(path: string) {
    recalling = false;
    typed = path;
    pane.go(path);
  }
  function pathKey(e: KeyboardEvent) {
    e.stopPropagation();
    const n = recalled.length;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (n) at = e.key === 'ArrowDown' ? (at + 1) % n : at > 0 ? at - 1 : n - 1;
      else recalling = all = true;
    } else if (e.key === 'Enter') {
      const path = recalled[at] ?? typed;
      if (path) recall(path);
      else {
        recalling = false;
        pane.go(pane.tab ? '/' : '');
      }
    } else if (e.key === 'Escape') {
      recalling = false;
      typed = pane.path;
    }
  }
  const near = (e: MouseEvent) => {
    e.preventDefault();
    menu = { x: Math.min(e.clientX, innerWidth - 240), y: Math.max(8, Math.min(e.clientY, innerHeight - 400)) };
  };
  const focus = (el: HTMLInputElement) => el.focus();
</script>

<svelte:window onclick={() => (menu = null)} onpointermove={moving} onpointerup={dropped} />
<div
  class={['pane', { hover: hover || (dragged.on && dragged.over === pane.id && !dragged.dir) }]}
  bind:this={box}
  data-pane={pane.id}
>
  <div class="path">
    <button class="flat" title={t('Up one level')} disabled={pane.parent === null} onclick={() => pane.up()}>
      <Icon name="up" />
    </button>
    <button class="flat" title={t('Home folder')} onclick={() => pane.go('.')}><Icon name="home" /></button>
    {#if !pane.tab && windows}<button class="flat" title={t('Drives')} onclick={() => pane.go('')}>
        <Icon name="pc" />
      </button>{/if}
    <div class="where">
      <input
        bind:this={pathBox}
        bind:value={typed}
        aria-label={t('Path')}
        spellcheck="false"
        onfocus={() => ((recalling = true), (all = false), (at = -1))}
        onclick={() => (recalling = true)}
        oninput={() => ((recalling = true), (all = false), (at = -1))}
        onblur={() => (recalling = false)}
        onkeydown={pathKey}
      />
      <button
        class={['flat', 'past-all', { on: recalling && all }]}
        tabindex="-1"
        title={t('Recent folders')}
        aria-label={t('Recent folders')}
        aria-expanded={recalling && all}
        onmousedown={e => e.preventDefault()}
        onclick={unfold}
      >
        <Icon name="down" size={13} />
      </button>
    </div>
    {#if recalled.length || (recalling && all)}
      <!-- The path keeps the focus, or the list would close before the click -->
      <div
        class="recent"
        role="listbox"
        tabindex="-1"
        onpointerdown={e => e.preventDefault()}
        onmousedown={e => e.preventDefault()}
      >
        <small>{t('Recent folders')}</small>
        {#if !recalled.length}<p>{t('No other folders yet. The ones you open are listed here.')}</p>{/if}
        {#each recalled as path, i (path)}
          <div class={['past', { at: i === at }]} role="option" aria-selected={i === at}>
            <button class="go" tabindex="-1" title={path} onclick={() => recall(path)}>
              <bdi dir="ltr">{path}</bdi>
            </button>
            <button class="flat" tabindex="-1" title={t('Remove from the list')} onclick={() => pane.forget(path)}>
              <Icon name="close" />
            </button>
          </div>
        {/each}
      </div>
    {/if}
    <button class="flat" title={t('Refresh (F5)')} onclick={pane.refresh}><Icon name="refresh" /></button>
    <button
      class={['flat', { on: filtering }]}
      title={t('Filter this folder')}
      onclick={() => {
        filtering = !filtering;
        if (!filtering) pane.filter = '';
      }}
    >
      <Icon name="search" />
    </button>
  </div>
  {#if filtering}<input
      class="filter"
      bind:value={pane.filter}
      placeholder={t('Filter this folder')}
      {@attach focus}
      onkeydown={e => {
        e.stopPropagation();
        if (e.key === 'Escape') {
          filtering = false;
          pane.filter = '';
        }
      }}
    />{/if}
  <div class={['head', { compact }]}>
    {#snippet col(k: SortKey, label: string)}<button class={['c', k]} onclick={() => sort(k)}>
        {label}{pane.key === k ? (pane.desc ? ' ▾' : ' ▴') : ''}
      </button>{/snippet}
    {@render col('name', t('Name'))}
    {@render col('size', t('Size'))}
    {#if !compact}{@render col('modified', t('Modified'))}{#if pane.tab || !windows}
        {@render col('mode', t('Rights'))}{/if}{/if}
  </div>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="rows"
    role="listbox"
    aria-multiselectable="true"
    aria-label={pane.path}
    tabindex="0"
    bind:this={rows}
    bind:clientHeight={height}
    onscroll={() => (top = rows.scrollTop)}
    onkeydown={key}
    onclick={e => {
      if (e.target === rows || (e.target as HTMLElement).classList.contains('all')) pane.picked = new Set();
    }}
    oncontextmenu={e => {
      if (!(e.target as HTMLElement).closest('.f')) pane.picked = new Set();
      near(e);
    }}
  >
    {#if pane.parent !== null}
      <div
        class={['f', 'back', { into: dragged.on && dragged.dir === pane.parent }]}
        role="option"
        tabindex="-1"
        aria-selected="false"
        title={t('Up one level')}
        data-dir={pane.parent}
        onclick={() => (pane.picked = new Set())}
        onkeydown={() => {}}
        ondblclick={() => pane.up()}
      >
        <span class="c name"><Icon name="folder" color="var(--apricot)" /><b>..</b></span>
      </div>
    {/if}
    <div class="all" style:height="{pane.shown.length * ROW}px">
      {#each part as x, i (x.path)}
        <div
          class={[
            'f',
            marks?.get(x.name),
            {
              on: pane.picked.has(x.path),
              cur: pane.cursor === x.path,
              faint: x.hidden,
              into: dragged.on && dragged.dir === x.path
            }
          ]}
          style:top="{(first + i) * ROW}px"
          role="option"
          tabindex="-1"
          aria-selected={pane.picked.has(x.path)}
          title="{x.name}{x.dir ? '' : '\n' + size(x.size)}{x.modified ? '\n' + when(x.modified) : ''}"
          data-dir={x.dir ? x.path : undefined}
          onpointerdown={e => {
            if (e.button === 0 && !e.shiftKey && !e.ctrlKey) from = { x: e.clientX, y: e.clientY, entry: x };
          }}
          onclick={e => pick(e, x)}
          onkeydown={() => {}}
          ondblclick={() => enter(x)}
          oncontextmenu={() => {
            if (!pane.picked.has(x.path)) pane.picked = new Set([x.path]);
            pane.cursor = x.path;
          }}
        >
          <span class="c name">
            <Icon
              name={x.dir ? 'folder' : x.link ? 'link' : 'file'}
              color={x.dir ? 'var(--apricot)' : 'var(--dim)'}
            /><b>{x.name}</b>
          </span>
          <span class="c size">{x.dir ? '' : size(x.size)}</span>
          {#if !compact}<span class="c modified">{when(x.modified)}</span>{#if pane.tab || !windows}
              <span class="c mode">{x.mode?.toString(8) ?? ''}</span>{/if}{/if}
        </div>
      {/each}
    </div>
    {#if !pane.shown.length && !pane.busy && online}<p class="none">
        {pane.filter ? t('Nothing matches.') : t('This folder is empty.')}
      </p>{/if}
  </div>
  <div class={['note', { bad: pane.bad }]} title={pane.note}>
    {#if pane.note}{pane.note}
    {:else if !online}{t('Not connected')}
    {:else if pane.sel.length}{t('{0} selected, {1}', pane.sel.length, size(bytes))}
    {:else}{t('{0} items', pane.shown.length)}{/if}
  </div>
</div>

{#if menu}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    {#if pane.sel.length}
      {#if onsend}<button onclick={onsend}>
          {pane.tab ? t('Download') : t('Upload')}<kbd>Enter</kbd>
        </button>{/if}
      {#if ondownload}<button onclick={ondownload}>{t('Download')}</button>{/if}
      {#if one?.dir}<button onclick={() => open(one.path, one.name)}>{t('Open')}</button>
      {:else if one}
        <button onclick={() => editHere(one)}>
          {t('View or edit')}{#if !f4Outside}<kbd>F4</kbd>{/if}
        </button>
        {#if pane.tab || settings.editor}<button onclick={() => editOutside(one)}>
            {t('Edit in another program')}{#if f4Outside}<kbd>F4</kbd>{/if}
          </button>{/if}
        {#if !pane.tab}<button onclick={() => openLocal(one)}>{t('Open with its program')}</button>{/if}
        {#if pane.tab}<button onclick={() => showHistory(pane.tab, one.path)}>{t('Earlier versions')}</button>{/if}
      {/if}
      <hr />
      <button onclick={() => pane.rename()} disabled={!one}>{t('Rename')}<kbd>F2</kbd></button>
      {#if pane.tab || !windows}<button onclick={() => (chmod = true)}>{t('Permissions')}</button>{/if}
      <button onclick={copyPath}>{t('Copy path')}<kbd>Ctrl+C</kbd></button>
      <button onclick={() => pane.remove()}>{t('Delete')}<kbd>Del</kbd></button>
      <hr />
    {/if}
    <button onclick={() => pane.mkdir()}>{t('New folder')}<kbd>F7</kbd></button>
    <button onclick={() => pane.newFile()}>{t('New file')}</button>
    <button onclick={() => (finding = true)}>{t('Search in this folder')}</button>
    <button onclick={pane.refresh}>{t('Refresh')}<kbd>F5</kbd></button>
    {#if !pane.tab && pane.path}<button onclick={() => invoke('reveal_local', { path: one?.path ?? pane.path })}>
        {t('Show in the file explorer')}
      </button>{/if}
  </div>
{/if}
{#if dragged.on && from}<div class="ghost" style:left="{dragged.x + 14}px" style:top="{dragged.y + 10}px">
    {dragged.count > 1 ? t('{0} items', dragged.count) : dragged.name}
  </div>{/if}
{#if chmod}<ChmodDialog {pane} onclose={() => (chmod = false)} />{/if}
{#if finding}<FindDialog {pane} onclose={() => (finding = false)} />{/if}
{#if edit}<Editor
    tab={pane.tab}
    path={edit.path}
    text={edit.text}
    encode={edit.encode}
    onclose={() => (edit = null)}
    onsaved={pane.refresh}
  />{/if}

<style>
  .pane {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-width: 0;
    background: var(--side);
  }
  .hover {
    box-shadow: inset 0 0 0 2px var(--teal);
  }
  .path {
    position: relative;
    display: flex;
    gap: 2px;
    padding: 5px 6px;
    align-items: center;
  }
  .where {
    position: relative;
    flex: 1;
    min-width: 0;
    margin: 0 4px;
  }
  .where input {
    padding: 4px 28px 4px 8px;
    text-overflow: ellipsis;
  }
  .past-all {
    position: absolute;
    right: 2px;
    top: 50%;
    translate: 0 -50%;
    padding: 4px 6px;
    color: var(--dim);
  }
  .recent {
    position: absolute;
    z-index: 30;
    top: 100%;
    left: 6px;
    right: 6px;
    max-height: min(360px, 50vh);
    overflow: auto;
    padding: 4px;
    background: var(--bar);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 8px 24px #0006;
  }
  .recent p {
    margin: 0;
    padding: 4px 8px 8px;
    color: var(--dim);
  }
  .recent small {
    display: block;
    padding: 4px 8px;
    color: var(--dim);
  }
  .past {
    display: flex;
    align-items: center;
    border-radius: 6px;
  }
  .past:hover,
  .past.at {
    background: var(--pick);
  }
  /* A long path loses its start, not the folder itself */
  .go {
    display: block;
    flex: 1;
    min-width: 0;
    padding: 5px 8px;
    background: none;
    direction: rtl;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .filter {
    margin: 0 8px 6px;
    width: auto;
    padding: 4px 8px;
  }
  .head,
  .f {
    display: grid;
    grid-template-columns: minmax(90px, 1fr) 82px 128px 40px;
    align-items: center;
    column-gap: 10px;
  }
  .head {
    padding: 0 19px 0 11px;
    border-block: 1px solid var(--line);
    background: var(--bar);
    flex: none;
  }
  .head.compact,
  .head.compact ~ .rows .f {
    grid-template-columns: minmax(60px, 1fr) 74px;
  }
  .head button {
    background: none;
    border-radius: 0;
    padding: 3px 0;
    color: var(--dim);
    font-size: 12.5px;
  }
  .head button:hover {
    color: var(--ink);
  }
  .head .size,
  .f .size {
    justify-content: end;
    text-align: right;
  }
  .rows {
    flex: 1;
    overflow: auto;
    scrollbar-gutter: stable;
    position: relative;
  }
  .rows:focus-visible {
    outline: none;
  }
  .all {
    position: relative;
  }
  .f {
    position: absolute;
    left: 0;
    right: 0;
    height: 26px;
    padding: 0 8px;
    border-left: 3px solid transparent;
  }
  .back {
    position: relative;
  }
  .f:hover {
    background: var(--bar);
  }
  .rows:focus-within .cur {
    box-shadow: inset 0 0 0 1px var(--dim);
  }
  .on,
  .on:hover {
    background: var(--pick);
  }
  .into {
    background: var(--deep);
    color: #fff;
  }
  .faint .name {
    opacity: 0.65;
  }
  .only {
    border-left-color: var(--teal);
  }
  .newer {
    border-left-color: #d9a441;
  }
  .older {
    border-left-color: var(--dim);
  }
  .f.size:not(.c) {
    border-left-color: var(--red);
  }
  .c {
    color: var(--dim);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .f .name {
    display: flex;
    gap: 8px;
    align-items: center;
    color: var(--ink);
    font-size: inherit;
  }
  .mode {
    width: 40px;
  }
  b {
    font-weight: inherit;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .none {
    color: var(--dim);
    text-align: center;
    margin: 28px 12px;
  }
  .note {
    padding: 4px 10px;
    font-size: 12.5px;
    color: var(--dim);
    border-top: 1px solid var(--line);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: none;
  }
  .bad {
    color: var(--red);
    white-space: normal;
    max-height: 90px;
    overflow: auto;
    user-select: text;
  }
  kbd {
    margin-left: auto;
    padding-left: 24px;
    font: inherit;
    font-size: 12px;
    color: var(--dim);
  }
  .menu {
    min-width: 230px;
  }
  .ghost {
    position: fixed;
    z-index: 60;
    background: var(--deep);
    color: #fff;
    padding: 3px 10px;
    border-radius: 6px;
    pointer-events: none;
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
