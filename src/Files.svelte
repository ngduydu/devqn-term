<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { open } from '@tauri-apps/plugin-dialog';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import Editor from './Editor.svelte';
  import Icon from './Icon.svelte';
  import { saveSettings, settings, size, ui, when } from './app.svelte';
  import { t } from './i18n.svelte';
  import type { Entry, Tab } from './types';
  let { tab, active, onhide }: { tab: Tab; active: boolean; onhide?: () => void } = $props();
  let path = $state('.'),
    typed = $state(''),
    list = $state.raw<Entry[]>([]),
    picked = $state<string[]>([]),
    note = $state(''),
    bad = $state(false),
    busy = $state(false);
  let job = $state(''),
    step = $state<{ name: string; done: number; total: number } | null>(null),
    hover = $state(false),
    box: HTMLDivElement;
  let menu = $state<{ x: number; y: number } | null>(null),
    edit = $state<{ path: string; text: string } | null>(null);
  const sel = $derived(list.filter(e => picked.includes(e.path)));
  const say = (t: string, error = false) => {
    note = t;
    bad = error;
  };
  const more = (n: number) => (n > 8 ? '\n' + t('and {0} more', n - 8) : '');
  const join = (d: string, n: string) => d.replace(/\/+$/, '') + '/' + n;

  async function run<T>(label: string, f: () => Promise<T>): Promise<T | undefined> {
    if (busy) {
      say(t('Something else is still running.'), true);
      return;
    }
    busy = true;
    say(label);
    try {
      const r = await f();
      say('');
      return r;
    } catch (e) {
      say(String(e), true);
    } finally {
      busy = false;
      job = '';
      step = null;
    }
  }
  async function go(p: string) {
    await run(t('Reading...'), () => load(p));
  }
  async function load(p: string) {
    const r = await invoke<{ path: string; entries: Entry[] }>('fs_list', { tab: tab.id, path: p });
    path = typed = r.path;
    list = r.entries;
    picked = [];
  }
  $effect(() => {
    if (tab.state === 'on') setTimeout(() => go(path));
  });

  $effect(() => {
    if (!settings.followFolder || !active || tab.state !== 'on' || tab.node.Kind !== 'Ssh') return;
    let last = '';
    const timer = setInterval(async () => {
      if (busy) return;
      const now = await invoke<string>('ssh_cwd', { tab: tab.id }).catch(() => '');
      if (now && now !== last && now !== path && !busy) go(now);
      last = now || last;
    }, 1500);
    return () => clearInterval(timer);
  });

  function pick(e: MouseEvent, x: Entry) {
    if (e.shiftKey && picked.length) {
      const a = list.findIndex(y => y.path === picked.at(-1)),
        b = list.indexOf(x);
      picked = list.slice(Math.min(a, b), Math.max(a, b) + 1).map(y => y.path);
    } else if (e.ctrlKey || e.metaKey)
      picked = picked.includes(x.path) ? picked.filter(p => p !== x.path) : [...picked, x.path];
    else picked = [x.path];
  }
  async function enter(x: Entry) {
    if (x.dir) return go(x.path);
    if (x.link) {
      busy = true;
      try {
        await load(x.path);
        return;
      } catch {
        /* the link points to a file */
      } finally {
        busy = false;
      }
    }
    const text = await run(t('Opening...'), async () =>
      new TextDecoder().decode(await invoke<ArrayBuffer>('fs_read', { tab: tab.id, path: x.path }))
    );
    if (text !== undefined) edit = { path: x.path, text };
  }
  async function upload(files: string[]) {
    const dir = path,
      names = files.map(f =>
        f
          .replace(/[\\/]+$/, '')
          .split(/[\\/]/)
          .pop()!
      ),
      same = names.filter(n => list.some(e => e.name === n));
    if (
      same.length &&
      !(await ui.confirm(
        t('Replace files on the server?'),
        same.slice(0, 8).join('\n') + more(same.length),
        t('Replace'),
        true
      ))
    )
      return;
    await run(t('Uploading...'), async () => {
      job = crypto.randomUUID();
      try {
        await invoke('fs_upload', { tab: tab.id, id: job, files, dir });
      } finally {
        await load(dir);
      }
    });
  }
  async function pickUpload() {
    const f = await open({ multiple: true, title: t('Choose files to upload') });
    if (f) upload(f);
  }
  async function download() {
    const picks = sel.map(({ path, name, dir }) => ({ path, name, dir }));
    if (!picks.length) return say(t('Select files to download first.'), true);
    const to = await open({ directory: true, title: t('Save to folder') });
    if (!to) return;
    const start = (overwrite: boolean) => {
      job = crypto.randomUUID();
      return invoke<string[]>('fs_download', { tab: tab.id, id: job, picks, to, overwrite });
    };
    let same = await run(t('Downloading...'), () => start(false));
    if (same?.length) {
      if (!(await ui.confirm(t('Replace files on this computer?'), same.slice(0, 8).join('\n'), t('Replace'), true)))
        return;
      same = await run(t('Downloading...'), () => start(true));
    }
    if (same) say(t('Downloaded {0} items.', picks.length));
  }
  async function remove() {
    const picks = sel.map(({ path, name, dir, link }) => ({ path, name, dir: dir && !link }));
    if (!picks.length) return;
    if (
      !(await ui.confirm(
        t('Delete {0} items on the server?', picks.length),
        picks
          .slice(0, 8)
          .map(p => p.path)
          .join('\n') +
          more(picks.length) +
          '\n\n' +
          t('This cannot be undone.'),
        t('Delete'),
        true
      ))
    )
      return;
    await run(t('Deleting...'), async () => {
      try {
        await invoke('fs_delete', { tab: tab.id, picks });
      } finally {
        await load(path);
      }
    });
  }
  async function mkdir() {
    const n = await ui.prompt(t('Name of the new folder'));
    if (n)
      await run(t('Creating...'), async () => {
        await invoke('fs_mkdir', { tab: tab.id, path: join(path, n) });
        await load(path);
      });
  }
  async function rename() {
    const x = sel[0];
    if (!x) return;
    const n = await ui.prompt(t('New name'), x.name);
    if (n && n !== x.name)
      await run(t('Renaming...'), async () => {
        await invoke('fs_rename', { tab: tab.id, from: x.path, to: join(path, n) });
        await load(path);
      });
  }
  async function chmod() {
    const x = sel[0];
    if (!x) return;
    const v = await ui.prompt(t('Permissions of {0}', x.name), x.mode?.toString(8) ?? '644');
    if (!v) return;
    if (!/^[0-7]{3,4}$/.test(v)) return say(t('Permissions look like 644 or 755.'), true);
    await run(t('Changing permissions...'), async () => {
      await invoke('fs_chmod', { tab: tab.id, path: x.path, mode: parseInt(v, 8) });
      await load(path);
    });
  }
  function key(e: KeyboardEvent) {
    if (e.key === 'Delete') remove();
    else if (e.key === 'F2') rename();
    else if (e.key === 'F5') go(path);
    else if (e.key === 'Backspace') go(join(path, '..'));
    else if (e.key === 'Enter' && sel[0]) enter(sel[0]);
    else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyA') picked = list.map(x => x.path);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
  onMount(() => {
    const a = listen<{ job: string; name: string; done: number; total: number }>('progress', e => {
      if (e.payload.job === job) step = e.payload;
    });
    const b = getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (!active || tab.state !== 'on' || !box) return;
      if (p.type === 'leave') {
        hover = false;
        return;
      }
      const r = box.getBoundingClientRect(),
        x = p.position.x / devicePixelRatio,
        y = p.position.y / devicePixelRatio,
        inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
      hover = inside && p.type !== 'drop';
      if (p.type === 'drop' && inside && p.paths.length) upload(p.paths);
    });
    return () => {
      a.then(f => f());
      b.then(f => f());
    };
  });
</script>

<svelte:window onclick={() => (menu = null)} />
<div class={['pane', { hover }]} bind:this={box}>
  <div class="tools">
    <button class="flat" title={t('Up one level')} onclick={() => go(join(path, '..'))}><Icon name="up" /></button>
    <button class="flat" title={t('Home folder')} onclick={() => go('.')}><Icon name="home" /></button>
    <button class="flat" title={t('Refresh (F5)')} onclick={() => go(path)}><Icon name="refresh" /></button>
    <button class="flat" title={t('Upload files')} onclick={pickUpload}><Icon name="upload" /></button>
    <button class="flat" title={t('Download')} onclick={download}><Icon name="download" /></button>
    <button class="flat" title={t('New folder')} onclick={mkdir}><Icon name="folder" /></button>
    <button class="flat" title={t('Delete')} onclick={remove}><Icon name="trash" /></button>
    {#if tab.node.Kind === 'Ssh'}<button
        class={['flat', { on: settings.followFolder }]}
        aria-pressed={settings.followFolder}
        title={t('Follow the folder of the terminal')}
        onclick={() => {
          settings.followFolder = !settings.followFolder;
          saveSettings();
        }}
      >
        <Icon name="follow" />
      </button>{/if}
    {#if onhide}<button class="flat end" title={t('Hide files')} onclick={onhide}><Icon name="side" /></button>{/if}
  </div>
  <input
    class="path"
    bind:value={typed}
    aria-label={t('Path')}
    spellcheck="false"
    onkeydown={e => {
      if (e.key === 'Enter') go(typed || '/');
    }}
  />
  <div class="list" role="listbox" aria-multiselectable="true" tabindex="0" onkeydown={key}>
    {#each list as x (x.path)}
      <div
        class={['f', { on: picked.includes(x.path) }]}
        role="option"
        tabindex="-1"
        aria-selected={picked.includes(x.path)}
        title="{x.name}{x.dir ? '' : '\n' + size(x.size)}{x.modified ? '\n' + when(x.modified) : ''}"
        onclick={e => pick(e, x)}
        onkeydown={() => {}}
        ondblclick={() => enter(x)}
        oncontextmenu={e => {
          e.preventDefault();
          if (!picked.includes(x.path)) picked = [x.path];
          menu = { x: Math.min(e.clientX, innerWidth - 190), y: Math.min(e.clientY, innerHeight - 200) };
        }}
      >
        <Icon name={x.dir ? 'folder' : x.link ? 'link' : 'file'} color={x.dir ? 'var(--apricot)' : 'var(--dim)'} /><span
          class="n"
        >
          {x.name}
        </span>{#if !onhide}<span class="s m">{x.mode?.toString(8) ?? ''}</span><span class="s d">
            {when(x.modified)}
          </span>{/if}<span class="s z">{x.dir ? '' : size(x.size)}</span>
      </div>
    {/each}
  </div>
  {#if step}<div class="job">
      <div>{step.name}</div>
      <progress value={step.done} max={step.total || 1}></progress><span>
        {size(step.done)} / {size(step.total)}
      </span><button class="flat" onclick={() => invoke('cancel_job', { job })}>{t('Stop')}</button>
    </div>
  {:else}<div class={['note', { bad }]} title={note}>
      {note || (tab.state === 'on' ? t('{0} items', list.length) : t('Not connected'))}
    </div>{/if}
</div>
{#if menu}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    <button onclick={() => sel[0] && enter(sel[0])}>{t('Open or edit')}</button><button onclick={download}>
      {t('Download')}
    </button><button onclick={rename}>{t('Rename')}</button><button onclick={chmod}>{t('Permissions')}</button>
    <button onclick={() => writeText(sel.map(x => x.path).join('\n'))}>{t('Copy path')}</button>
    <hr />
    <button onclick={remove}>{t('Delete')}</button>
  </div>
{/if}
{#if edit}<Editor
    tab={tab.id}
    path={edit.path}
    text={edit.text}
    onclose={() => (edit = null)}
    onsaved={() => go(path)}
  />{/if}

<style>
  .pane {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .hover {
    box-shadow: inset 0 0 0 2px var(--teal);
  }
  .tools {
    display: flex;
    padding: 5px 6px 3px;
  }
  .end {
    margin-left: auto;
  }
  .path {
    margin: 0 8px 6px;
    width: auto;
  }
  .list {
    flex: 1;
    overflow: auto;
    padding: 0 4px;
  }
  .list:focus-visible {
    outline: none;
  }
  .f {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 3px 8px;
    border-radius: 5px;
  }
  .f:hover {
    background: var(--bar);
  }
  .on,
  .on:hover {
    background: var(--pick);
  }
  .n {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .s {
    color: var(--dim);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .m {
    width: 44px;
  }
  .d {
    width: 130px;
  }
  .z {
    min-width: 62px;
    text-align: right;
  }
  .note,
  .job {
    padding: 6px 10px;
    font-size: 12.5px;
    color: var(--dim);
    border-top: 1px solid var(--line);
  }
  .note {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bad {
    color: var(--red);
    white-space: normal;
    max-height: 90px;
    overflow: auto;
    user-select: text;
  }
  .job {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 2px 8px;
    align-items: center;
  }
  .job div {
    grid-column: 1 / 3;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink);
  }
  progress {
    grid-column: 1 / 3;
    width: 100%;
    height: 6px;
    accent-color: var(--teal);
  }
</style>
