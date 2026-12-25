<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { open } from '@tauri-apps/plugin-dialog';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import Editor from './Editor.svelte';
  import Icon from './Icon.svelte';
  import { size, ui, when, type Entry, type Tab } from './lib.svelte';
  let { tab, active, onhide }: { tab: Tab; active: boolean; onhide: () => void } = $props();
  let path = $state('.'), typed = $state(''), list = $state.raw<Entry[]>([]), picked = $state<string[]>([]), note = $state(''), bad = $state(false), busy = $state(false);
  let job = $state(''), step = $state<{ name: string; done: number; total: number } | null>(null), hover = $state(false), box: HTMLDivElement;
  let menu = $state<{ x: number; y: number } | null>(null), edit = $state<{ path: string; text: string } | null>(null);
  const sel = $derived(list.filter(e => picked.includes(e.path)));
  const say = (t: string, error = false) => { note = t; bad = error; };
  const join = (d: string, n: string) => d.replace(/\/+$/, '') + '/' + n;

  async function run<T>(label: string, f: () => Promise<T>): Promise<T | undefined> {
    if (busy) { say('Đang làm việc khác, đợi xong đã.', true); return; }
    busy = true; say(label);
    try { const r = await f(); say(''); return r; } catch (e) { say(String(e), true); } finally { busy = false; job = ''; step = null; }
  }
  async function go(p: string) { await run('Đang đọc...', () => load(p)); }
  async function load(p: string) { const r = await invoke<{ path: string; entries: Entry[] }>('fs_list', { tab: tab.id, path: p }); path = typed = r.path; list = r.entries; picked = []; }
  $effect(() => { if (tab.state === 'on') setTimeout(() => go(path)); });

  function pick(e: MouseEvent, x: Entry) {
    if (e.shiftKey && picked.length) { const a = list.findIndex(y => y.path === picked.at(-1)), b = list.indexOf(x); picked = list.slice(Math.min(a, b), Math.max(a, b) + 1).map(y => y.path); }
    else if (e.ctrlKey || e.metaKey) picked = picked.includes(x.path) ? picked.filter(p => p !== x.path) : [...picked, x.path];
    else picked = [x.path];
  }
  async function enter(x: Entry) {
    if (x.dir) return go(x.path);
    if (x.link) { busy = true; try { await load(x.path); return; } catch { /* symlink tới file */ } finally { busy = false; } }
    const text = await run('Đang mở...', async () => new TextDecoder().decode(await invoke<ArrayBuffer>('fs_read', { tab: tab.id, path: x.path })));
    if (text !== undefined) edit = { path: x.path, text };
  }
  async function upload(files: string[]) {
    const dir = path, names = files.map(f => f.replace(/[\\/]+$/, '').split(/[\\/]/).pop()!), same = names.filter(n => list.some(e => e.name === n));
    if (same.length && !await ui.confirm('Ghi đè file trên server?', same.slice(0, 8).join('\n') + (same.length > 8 ? `\nvà ${same.length - 8} mục nữa` : ''), 'Ghi đè', true)) return;
    await run('Đang tải lên...', async () => { job = crypto.randomUUID(); try { await invoke('fs_upload', { tab: tab.id, id: job, files, dir }); } finally { await load(dir); } });
  }
  async function pickUpload() { const f = await open({ multiple: true, title: 'Chọn file tải lên' }); if (f) upload(f); }
  async function download() {
    const picks = sel.map(({ path, name, dir }) => ({ path, name, dir }));
    if (!picks.length) return say('Chọn file cần tải trước.', true);
    const to = await open({ directory: true, title: 'Lưu vào thư mục' }); if (!to) return;
    const start = (overwrite: boolean) => { job = crypto.randomUUID(); return invoke<string[]>('fs_download', { tab: tab.id, id: job, picks, to, overwrite }); };
    let same = await run('Đang tải xuống...', () => start(false));
    if (same?.length) {
      if (!await ui.confirm('Ghi đè file trên máy này?', same.slice(0, 8).join('\n'), 'Ghi đè', true)) return;
      same = await run('Đang tải xuống...', () => start(true));
    }
    if (same) say(`Đã tải ${picks.length} mục.`);
  }
  async function remove() {
    const picks = sel.map(({ path, name, dir, link }) => ({ path, name, dir: dir && !link })); if (!picks.length) return;
    if (!await ui.confirm(`Xóa ${picks.length} mục trên server?`, picks.slice(0, 8).map(p => p.path).join('\n') + (picks.length > 8 ? `\nvà ${picks.length - 8} mục nữa` : '') + '\n\nXóa hẳn, không lấy lại được.', 'Xóa', true)) return;
    await run('Đang xóa...', async () => { try { await invoke('fs_delete', { tab: tab.id, picks }); } finally { await load(path); } });
  }
  async function mkdir() { const n = await ui.prompt('Tên thư mục mới'); if (n) await run('Đang tạo...', async () => { await invoke('fs_mkdir', { tab: tab.id, path: join(path, n) }); await load(path); }); }
  async function rename() { const x = sel[0]; if (!x) return; const n = await ui.prompt('Tên mới', x.name); if (n && n !== x.name) await run('Đang đổi tên...', async () => { await invoke('fs_rename', { tab: tab.id, from: x.path, to: join(path, n) }); await load(path); }); }
  function key(e: KeyboardEvent) {
    if (e.key === 'Delete') remove(); else if (e.key === 'F2') rename(); else if (e.key === 'F5') go(path); else if (e.key === 'Backspace') go(join(path, '..')); else if (e.key === 'Enter' && sel[0]) enter(sel[0]);
    else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyA') picked = list.map(x => x.path); else return;
    e.preventDefault(); e.stopPropagation();
  }
  onMount(() => {
    const a = listen<{ job: string; name: string; done: number; total: number }>('progress', e => { if (e.payload.job === job) step = e.payload; });
    const b = getCurrentWebview().onDragDropEvent(({ payload: p }) => {
      if (!active || tab.state !== 'on' || !box) return;
      if (p.type === 'leave') { hover = false; return; }
      const r = box.getBoundingClientRect(), x = p.position.x / devicePixelRatio, y = p.position.y / devicePixelRatio, inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
      hover = inside && p.type !== 'drop';
      if (p.type === 'drop' && inside && p.paths.length) upload(p.paths);
    });
    return () => { a.then(f => f()); b.then(f => f()); };
  });
</script>
<svelte:window onclick={() => menu = null} />
<div class="pane" bind:this={box} class:hover>
  <div class="tools">
    <button class="flat" title="Lên một cấp" onclick={() => go(join(path, '..'))}><Icon name="up" /></button>
    <button class="flat" title="Thư mục nhà" onclick={() => go('.')}><Icon name="home" /></button>
    <button class="flat" title="Làm mới (F5)" onclick={() => go(path)}><Icon name="refresh" /></button>
    <button class="flat" title="Tải file lên" onclick={pickUpload}><Icon name="upload" /></button>
    <button class="flat" title="Tải xuống" onclick={download}><Icon name="download" /></button>
    <button class="flat" title="Thư mục mới" onclick={mkdir}><Icon name="folder" /></button>
    <button class="flat" title="Xóa" onclick={remove}><Icon name="trash" /></button>
    <button class="flat end" title="Ẩn khung file" onclick={onhide}><Icon name="side" /></button>
  </div>
  <input class="path" bind:value={typed} aria-label="Đường dẫn" spellcheck="false" onkeydown={e => { if (e.key === 'Enter') go(typed || '/'); }} />
  <div class="list" role="listbox" aria-multiselectable="true" tabindex="0" onkeydown={key}>
    {#each list as x (x.path)}
      <div class="f" class:on={picked.includes(x.path)} role="option" tabindex="-1" aria-selected={picked.includes(x.path)} title="{x.name}{x.dir ? '' : '\n' + size(x.size)}{x.modified ? '\n' + when(x.modified) : ''}"
        onclick={e => pick(e, x)} onkeydown={() => {}} ondblclick={() => enter(x)} oncontextmenu={e => { e.preventDefault(); if (!picked.includes(x.path)) picked = [x.path]; menu = { x: Math.min(e.clientX, innerWidth - 190), y: Math.min(e.clientY, innerHeight - 200) }; }}>
        <Icon name={x.dir ? 'folder' : x.link ? 'link' : 'file'} color={x.dir ? 'var(--apricot)' : 'var(--dim)'} /><span class="n">{x.name}</span><span class="s">{x.dir ? '' : size(x.size)}</span>
      </div>
    {/each}
  </div>
  {#if step}<div class="job"><div>{step.name}</div><progress value={step.done} max={step.total || 1}></progress><span>{size(step.done)} / {size(step.total)}</span><button class="flat" onclick={() => invoke('cancel_job', { job })}>Dừng</button></div>
  {:else}<div class="note" class:bad title={note}>{note || (tab.state === 'on' ? `${list.length} mục` : 'Chưa kết nối')}</div>{/if}
</div>
{#if menu}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    <button onclick={() => sel[0] && enter(sel[0])}>Mở hoặc sửa</button><button onclick={download}>Tải xuống</button><button onclick={rename}>Đổi tên</button>
    <button onclick={() => writeText(sel.map(x => x.path).join('\n'))}>Copy đường dẫn</button><hr /><button onclick={remove}>Xóa</button>
  </div>
{/if}
{#if edit}<Editor tab={tab.id} path={edit.path} text={edit.text} onclose={() => edit = null} onsaved={() => go(path)} />{/if}
<style>
  .pane { display: flex; flex-direction: column; height: 100%; } .hover { box-shadow: inset 0 0 0 2px var(--teal); }
  .tools { display: flex; padding: 5px 6px 3px; } .end { margin-left: auto; }
  .path { margin: 0 8px 6px; width: auto; }
  .list { flex: 1; overflow: auto; padding: 0 4px; } .list:focus-visible { outline: none; }
  .f { display: flex; gap: 8px; align-items: center; padding: 3px 8px; border-radius: 5px; } .f:hover { background: #222d32; } .on, .on:hover { background: #20504e; }
  .n { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; } .s { color: var(--dim); font-size: 12px; font-variant-numeric: tabular-nums; }
  .note, .job { padding: 6px 10px; font-size: 12.5px; color: var(--dim); border-top: 1px solid var(--line); } .note { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bad { color: var(--red); white-space: normal; max-height: 90px; overflow: auto; user-select: text; }
  .job { display: grid; grid-template-columns: 1fr auto; gap: 2px 8px; align-items: center; } .job div { grid-column: 1 / 3; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); } progress { grid-column: 1 / 3; width: 100%; height: 6px; accent-color: var(--teal); }
</style>
