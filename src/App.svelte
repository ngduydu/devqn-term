<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { open } from '@tauri-apps/plugin-dialog';
  import AskDialog from './AskDialog.svelte';
  import Icon from './Icon.svelte';
  import Screen from './Screen.svelte';
  import SessionDialog from './SessionDialog.svelte';
  import Terminal from './Terminal.svelte';
  import Tree from './Tree.svelte';
  import { app, asks, closeTab, count, cycle, newNode, openTab, ownerOf, save, ui, walk, when, type Node } from './lib.svelte';

  let filter = $state(''), quick = $state(''), side = $state(265), findBox = $state<HTMLInputElement>()!, fatal = $state('');
  let menu = $state<{ x: number; y: number; node: Node | null } | null>(null);
  let dialog = $state<{ node: Node; isNew: boolean; list: Node[] } | null>(null);
  let over = $state(''), dragging: { node: Node; x: number; y: number; on: boolean } | null = null;
  const q = $derived(filter.trim().toLowerCase());
  const shown = $derived(q ? [...walk(app.sessions)].filter(n => n.Kind !== 'Folder' && `${n.Name}\n${n.Host}\n${n.User}\n${n.Note}`.toLowerCase().includes(q)) : app.sessions);
  const byId = (id: string) => [...walk(app.sessions)].find(n => n.Id === id) ?? null;
  const target = () => { const s = app.selected && byId(app.selected.Id); return !s ? app.sessions : s.Kind === 'Folder' ? s.Children : ownerOf(s) ?? app.sessions; };

  const create = () => dialog = { node: newNode('Ssh'), isNew: true, list: target() };
  async function createFolder() { const list = target(), Name = await ui.prompt('Tên thư mục'); if (Name) { list.push(newNode('Folder', { Name })); save(); } }
  async function edit(n: Node) {
    if (n.Kind === 'Folder') { const name = await ui.prompt('Tên thư mục', n.Name); if (name) { n.Name = name; save(); } }
    else dialog = { node: n, isNew: false, list: ownerOf(n)! };
  }
  function saved(n: Node) {
    const d = dialog!; dialog = null;
    if (d.isNew) d.list.push(n); else { const { Children: _, ...rest } = n; Object.assign(d.node, rest); }
    save();
  }
  function duplicate(n: Node) {
    const copies: [string, string][] = [];
    const copy = (x: Node): Node => { const c = { ...x, Id: crypto.randomUUID(), Children: x.Children.map(copy) }; if (x.Kind !== 'Folder') copies.push([x.Id, c.Id]); return c; };
    const c = copy($state.snapshot(n) as Node), list = ownerOf(n)!; c.Name += ' (2)';
    list.splice(list.findIndex(x => x.Id === n.Id) + 1, 0, c); save();
    for (const [from, to] of copies) invoke('copy_password', { from, to }).catch(() => {});
  }
  async function remove(n: Node) {
    const inside = [...walk([n])].filter(x => x.Kind !== 'Folder');
    if (!await ui.confirm(n.Kind === 'Folder' ? `Xóa thư mục "${n.Name}"?` : `Xóa phiên "${n.Name}"?`, n.Kind === 'Folder' ? `${inside.length} phiên bên trong cũng bị xóa, kèm mật khẩu đã lưu.` : 'Mật khẩu đã lưu của phiên này cũng bị xóa.', 'Xóa', true)) return;
    const list = ownerOf(n); if (!list) return;
    list.splice(list.findIndex(x => x.Id === n.Id), 1); app.selected = null; await save();
    for (const x of inside) invoke('delete_password', { id: x.Id }).catch(() => {});
  }
  function openAll(n: Node) { for (const x of [...walk([n])]) if (x.Kind !== 'Folder') openTab(x); }

  async function importMoba() {
    const found = await invoke<{ path: string; modified: number; sessions: number } | null>('find_moba');
    let path: string | null = null;
    if (found && await ui.confirm('Nhập phiên từ MobaXterm?', `Tìm thấy file Moba đang dùng, có ${found.sessions} phiên SSH/RDP, sửa lần cuối ${when(found.modified)}:\n${found.path}\n\nKhông lấy mật khẩu. Bấm Hủy nếu muốn chọn file khác.`, 'Nhập file này')) path = found.path;
    path ??= await open({ title: 'Chọn file phiên', filters: [{ name: 'File phiên', extensions: ['ini', 'mxtsessions'] }] });
    if (!path) return;
    try {
      const r = await invoke<{ sessions: Node[]; added: number; existing: number; skipped: number }>('import_moba', { path, sessions: $state.snapshot(app.sessions) });
      app.sessions = r.sessions; save();
      ui.alert(`Đã nhập ${r.added} phiên`, [r.existing && `${r.existing} phiên đã có sẵn nên bỏ qua.`, r.skipped && `${r.skipped} phiên không phải SSH/RDP nên bỏ qua.`, 'App sẽ hỏi mật khẩu khi kết nối lần đầu.'].filter(Boolean).join('\n'));
    } catch (e) { ui.alert('Không nhập được', String(e)); }
  }
  function quickOpen(e: SubmitEvent) {
    e.preventDefault();
    const m = quick.trim().match(/^(rdp:(?:\/\/)?|ssh\s+|ssh:\/\/)?(?:(.+)@)?(\[[^\]]+\]|[^:@\s]+)(?::(\d+))?$/i);
    if (!m) { if (quick.trim()) ui.alert('Chưa đúng dạng', 'Gõ user@host hoặc user@host:port. Với máy Windows thêm rdp: ở đầu.'); return; }
    const kind = m[1]?.toLowerCase().startsWith('rdp') ? 'Rdp' : 'Ssh', Port = m[4] ? Number(m[4]) : kind === 'Rdp' ? 3389 : 22, Host = m[3].replace(/^\[|\]$/g, '');
    if (Port < 1 || Port > 65535) { ui.alert('Port không hợp lệ', 'Port phải từ 1 đến 65535.'); return; }
    openTab(newNode(kind, { Host, Name: Host, Port, User: m[2] ?? '' }), false); quick = '';
  }

  // Kéo thả bằng pointer: Tauri giữ kéo thả HTML5 cho việc thả file vào cửa sổ
  function grab(e: PointerEvent, node: Node) { if (e.button === 0 && !q) dragging = { node, x: e.clientX, y: e.clientY, on: false }; }
  function moving(e: PointerEvent) {
    if (!dragging) return;
    if (!dragging.on && Math.hypot(e.clientX - dragging.x, e.clientY - dragging.y) < 6) return;
    dragging.on = true;
    over = (document.elementFromPoint(e.clientX, e.clientY)?.closest('[data-node]') as HTMLElement | null)?.dataset.node ?? '';
  }
  function dropped(e: PointerEvent) {
    const d = dragging; dragging = null; over = '';
    if (!d?.on) return;
    const el = document.elementFromPoint(e.clientX, e.clientY);
    if (!el?.closest('.tree')) return;
    const hit = byId((el.closest('[data-node]') as HTMLElement | null)?.dataset.node ?? '');
    if (hit && [...walk([d.node])].some(n => n.Id === hit.Id)) return;
    const from = ownerOf(d.node), to = !hit ? app.sessions : hit.Kind === 'Folder' ? hit.Children : ownerOf(hit)!;
    if (!from) return;
    const [n] = from.splice(from.findIndex(x => x.Id === d.node.Id), 1);
    to.splice(hit && hit.Kind !== 'Folder' ? to.findIndex(x => x.Id === hit.Id) : to.length, 0, n);
    if (hit?.Kind === 'Folder') hit.IsExpanded = true;
    save();
  }
  function resize(e: PointerEvent) {
    const x = e.clientX, w = side, el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId);
    el.onpointermove = m => side = Math.min(520, Math.max(170, w + m.clientX - x)); el.onpointerup = () => el.onpointermove = null;
  }
  function keys(e: KeyboardEvent) {
    if (document.querySelector('dialog[open]')) return;
    const t = app.tabs.find(x => x.id === app.active);
    if (e.ctrlKey && e.shiftKey && e.code === 'KeyN') create();
    else if (e.ctrlKey && e.shiftKey && e.code === 'KeyP') { findBox.focus(); findBox.select(); }
    else if (e.ctrlKey && e.shiftKey && e.code === 'KeyW') { if (t) closeTab(t); }
    else if (e.ctrlKey && e.code === 'Tab') cycle(e.shiftKey ? -1 : 1);
    else return;
    e.preventDefault();
  }
  const treeKeys = (e: KeyboardEvent) => { const n = app.selected && byId(app.selected.Id); if (n && e.key === 'Delete') remove(n); else if (n && e.key === 'F2') edit(n); };
  const scroll = (on: boolean) => (el: HTMLElement) => { if (on) el.scrollIntoView({ block: 'nearest', inline: 'nearest' }); };

  onMount(() => {
    invoke<{ sessions: Node[]; from_backup: boolean }>('load_sessions').then(r => {
      app.sessions = r.sessions; app.loaded = true;
      if (r.from_backup) ui.alert('Đã mở bản sao lưu', 'File phiên bị hỏng nên app dùng bản sao lưu gần nhất. File hỏng được giữ lại với đuôi .hong.');
    }).catch(e => fatal = String(e)); // không cho sửa tiếp, để không ghi đè danh sách đang có
    listen<{ id: number; tab: string; kind: 'confirm' | 'danger' | 'text' | 'password'; title: string; text: string; save: boolean }>('ask', async ({ payload: a }) => {
      const reply = await ui.push({ title: a.title, text: a.text, kind: a.kind, save: a.save, tab: a.tab });
      invoke('answer', { id: a.id, reply });
    });
    listen<string>('notice', e => ui.alert('Mật khẩu chưa được lưu', e.payload));
    getCurrentWindow().onCloseRequested(async e => {
      const n = app.tabs.filter(t => t.state === 'on' && t.kind !== 'Local').length;
      if (n && !await ui.confirm('Thoát DevQN Term?', `Còn ${n} phiên đang kết nối.`, 'Thoát')) e.preventDefault();
    });
  });
  // Đóng tab thì bỏ luôn hộp thoại của tab đó
  $effect(() => { const ids = app.tabs.map(t => t.id); for (const a of [...asks]) if (a.tab && !ids.includes(a.tab)) { asks.splice(asks.indexOf(a), 1); a.done(null); } });
</script>
<svelte:window onkeydown={keys} onclick={() => menu = null} onpointermove={moving} onpointerup={dropped} oncontextmenu={e => { if (!(e.target as HTMLElement).closest('input, .cm-editor')) e.preventDefault(); }} />

{#if fatal}
  <main class="fatal"><h1>Không đọc được danh sách phiên</h1><p>{fatal}</p><p>App dừng ở đây để không ghi đè lên file của bạn. Hãy sao lưu rồi sửa hoặc chuyển file đó đi chỗ khác, sau đó mở lại app.</p></main>
{:else if app.loaded}
  <div class="top">
    <button class="main" onclick={create} title="Ctrl+Shift+N"><Icon name="plus" /> Phiên mới</button>
    <button onclick={() => openTab(null, false)}><Icon name="ssh" /> Terminal máy này</button>
    <button onclick={importMoba}><Icon name="import" /> Nhập từ Moba</button>
    <button class:hot={app.multi} aria-pressed={app.multi} onclick={() => app.multi = !app.multi} title="Gõ ở một tab SSH, mọi tab SSH đang kết nối cùng nhận"><Icon name="multi" /> Gõ nhiều máy</button>
    <form onsubmit={quickOpen}><input bind:value={quick} placeholder="Kết nối nhanh: root@10.0.0.5 hoặc rdp:admin@10.0.0.6:3389" aria-label="Kết nối nhanh" spellcheck="false" /></form>
  </div>
  {#if app.multi}<div class="warn">Đang gõ nhiều máy: mọi phím bấm được gửi tới tất cả tab SSH đang kết nối.</div>{/if}
  <div class="body">
    <aside style:width="{side}px">
      <input class="search" bind:this={findBox} bind:value={filter} placeholder="Tìm phiên, IP, user" aria-label="Tìm phiên" onkeydown={e => { if (e.key === 'Enter' && q && shown[0]) openTab(shown[0]); if (e.key === 'Escape') filter = ''; }} />
      <div class="tree" role="tree" tabindex="-1" onkeydown={treeKeys} oncontextmenu={e => { if (!(e.target as HTMLElement).closest('[data-node]')) { app.selected = null; menu = { x: e.clientX, y: Math.min(e.clientY, innerHeight - 100), node: null }; } }}>
        <Tree list={shown} {over} ongrab={grab} onmenu={(e, node) => menu = { x: e.clientX, y: Math.min(e.clientY, innerHeight - 240), node }} />
        {#if !shown.length}<p class="none">{q ? 'Không có phiên nào khớp.' : 'Chưa có phiên nào. Bấm Phiên mới hoặc Nhập từ Moba.'}</p>{/if}
      </div>
      <div class="count">{count()} phiên</div>
    </aside>
    <div class="split" onpointerdown={resize} role="separator" aria-orientation="vertical"></div>
    <main>
      {#if app.tabs.length}
        <div class="tabs" role="tablist">
          {#each app.tabs as t (t.id)}
            <div class="tab" class:on={t.id === app.active} role="tab" tabindex="0" aria-selected={t.id === app.active} {@attach scroll(t.id === app.active)} title={t.node ? `${t.node.Host}:${t.node.Port}` : ''}
              onclick={() => app.active = t.id} onkeydown={e => { if (e.key === 'Enter') app.active = t.id; }} onauxclick={e => { if (e.button === 1) closeTab(t); }}>
              <i class={t.state}></i><Icon name={t.kind === 'Rdp' ? 'rdp' : 'ssh'} size={13} color="var(--dim)" /><span>{t.title}</span>
              <button class="flat x" aria-label="Đóng {t.title}" onclick={e => { e.stopPropagation(); closeTab(t); }}><Icon name="close" size={11} /></button>
            </div>
          {/each}
        </div>
      {/if}
      <div class="views">
        {#each app.tabs as t, i (t.id)}<div class="view" class:hide={t.id !== app.active}>{#if t.kind === 'Rdp'}<Screen tab={app.tabs[i]} />{:else}<Terminal tab={app.tabs[i]} />{/if}</div>{/each}
        {#if !app.tabs.length}<div class="empty"><h1>Chưa mở phiên nào</h1><p>Bấm đúp một phiên bên trái để kết nối, hoặc gõ user@host vào ô kết nối nhanh.</p></div>{/if}
      </div>
    </main>
  </div>
{/if}

{#if menu}
  {@const n = menu.node}
  <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    {#if n}
      <button onclick={() => openAll(n)}>{n.Kind === 'Folder' ? 'Mở tất cả bên trong' : 'Kết nối'}</button><button onclick={() => edit(n)}>{n.Kind === 'Folder' ? 'Đổi tên' : 'Sửa'}</button>
      <button onclick={() => duplicate(n)}>Nhân bản</button><button onclick={() => remove(n)}>Xóa</button><hr />
    {/if}
    <button onclick={create}>Phiên mới ở đây</button><button onclick={createFolder}>Thư mục mới ở đây</button>
  </div>
{/if}
{#if dialog}<SessionDialog node={dialog.node} isNew={dialog.isNew} onclose={() => dialog = null} onsave={saved} />{/if}
{#if asks.length}{#key asks[asks.length - 1]}<AskDialog ask={asks[asks.length - 1]} />{/key}{/if}

<style>
  :global(#app) { display: flex; flex-direction: column; }
  .top { display: flex; gap: 6px; padding: 7px 10px; background: var(--bar); border-bottom: 1px solid var(--line); } .top form { flex: 1; min-width: 120px; max-width: 520px; margin-left: 10px; }
  .hot, .hot:hover { background: #b45309 !important; } .warn { background: #9a3412; padding: 5px 14px; }
  .body { flex: 1; display: flex; min-height: 0; }
  aside { display: flex; flex-direction: column; flex: none; } .search { margin: 8px; width: auto; } .tree { flex: 1; overflow: auto; padding: 0 6px; } .none { color: var(--dim); padding: 6px 10px; }
  .count { padding: 6px 14px; color: var(--dim); font-size: 12.5px; border-top: 1px solid var(--line); }
  .split { width: 5px; cursor: col-resize; background: var(--bar); touch-action: none; } .split:hover { background: var(--deep); }
  main { flex: 1; min-width: 0; display: flex; flex-direction: column; background: var(--term); }
  .tabs { display: flex; overflow-x: auto; background: var(--bar); scrollbar-width: none; flex: none; } .tabs::-webkit-scrollbar { display: none; }
  .tab { display: flex; align-items: center; gap: 7px; padding: 5px 5px 5px 12px; max-width: 230px; color: var(--dim); border-radius: 7px 7px 0 0; margin-top: 4px; flex: none; } .tab:hover { color: var(--ink); } .on { background: var(--term); color: var(--ink); }
  .tab:focus-visible { outline-offset: -2px; } .tab span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; } .x { padding: 5px; }
  i { width: 8px; height: 8px; border-radius: 50%; flex: none; background: #d9a441; } i.on { background: #4ade80; } i.off { background: #e06468; }
  .views { flex: 1; position: relative; min-height: 0; } .view { position: absolute; inset: 0; } .hide { visibility: hidden; pointer-events: none; }
  .empty { height: 100%; display: grid; place-content: center; text-align: center; padding: 20px; } h1 { font-size: 20px; font-weight: 600; margin: 0 0 8px; } .empty p { color: var(--dim); margin: 0; max-width: 46ch; }
  .fatal { padding: 40px; user-select: text; } .fatal p { max-width: 70ch; }
</style>
