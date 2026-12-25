<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import { SearchAddon } from '@xterm/addon-search';
  import { WebglAddon } from '@xterm/addon-webgl';
  import Files from './Files.svelte';
  import Icon from './Icon.svelte';
  import { app, cycle, ui, type Tab } from './lib.svelte';
  let { tab }: { tab: Tab } = $props();
  let host: HTMLDivElement, findBox = $state<HTMLInputElement>();
  let finding = $state(false), query = $state(''), files = $state(true), width = $state(300);
  const active = $derived(app.active === tab.id);
  const term = new Terminal({ fontFamily: "'Cascadia Mono', 'SF Mono', Menlo, Consolas, 'DejaVu Sans Mono', monospace", fontSize: 14, scrollback: 20000, cursorBlink: true, allowProposedApi: true,
    theme: { background: '#12181b', foreground: '#d7e0e2', cursor: '#fdba74', selectionBackground: '#2f6f73', black: '#1d262a', red: '#f2777a', green: '#8fd18a', yellow: '#ecc479', blue: '#6cb2f0', magenta: '#cf9bea', cyan: '#5fd0c5', white: '#d7e0e2',
      brightBlack: '#6d7f86', brightRed: '#ff9a9c', brightGreen: '#b0e8a9', brightYellow: '#ffdc9a', brightBlue: '#97ccff', brightMagenta: '#e4bcf7', brightCyan: '#92ebe2', brightWhite: '#ffffff' } });
  const fit = new FitAddon(), search = new SearchAddon();
  term.loadAddon(fit); term.loadAddon(search);
  const refit = () => { if (host?.clientWidth > 40 && host.clientHeight > 40) fit.fit(); };
  const zoom = (d: number) => { term.options.fontSize = d ? Math.min(40, Math.max(7, term.options.fontSize! + d)) : 14; refit(); };

  async function connect() {
    tab.state = 'connecting';
    const n = tab.node && $state.snapshot(tab.node);
    if (n && !n.User) {
      const u = await ui.push({ title: 'Đăng nhập bằng user nào?', text: n.Host, value: 'root', kind: 'text', tab: tab.id });
      if (!u?.text.trim()) return stop('Đã hủy.');
      n.User = u.text.trim();
    }
    if (n) term.write(`\x1b[90mĐang kết nối ${n.User}@${n.Host}:${n.Port}...\x1b[0m\r\n`);
    const out = new Channel<ArrayBuffer>(b => { const u = new Uint8Array(b); term.write(u, () => invoke('term_ack', { tab: tab.id, n: u.length })); });
    try {
      await invoke('open_terminal', { tab: tab.id, node: n, stored: tab.stored, cols: term.cols, rows: term.rows, out });
      tab.state = 'on';
      invoke('term_resize', { tab: tab.id, cols: term.cols, rows: term.rows });
      if (active) term.focus();
    } catch (e) { stop(String(e)); }
  }
  function stop(why: string) {
    tab.state = 'off';
    term.write(`\r\n\x1b[33m${why.replace(/\n/g, '\r\n')}\x1b[0m\r\n\x1b[90mNhấn R để kết nối lại.\x1b[0m\r\n`);
    if (active && !document.querySelector('dialog[open]')) term.focus();
  }
  async function paste() {
    if (tab.state !== 'on') return;
    const t = await readText().catch(() => '');
    if (!t) return;
    const lines = t.replace(/[\r\n]+$/, '').split('\n').length;
    if (lines > 1 && !await ui.confirm(`Dán ${lines} dòng vào terminal?`, 'Máy chủ có thể chạy ngay từng dòng.', 'Dán')) return;
    term.paste(t); term.focus();
  }
  const copy = () => { const s = term.getSelection(); if (s) writeText(s); };

  term.attachCustomKeyEventHandler(e => {
    const hit = (f: () => void) => { e.preventDefault(); if (e.type === 'keydown') f(); return false; };
    const mod = e.ctrlKey && e.shiftKey || e.metaKey;
    if (mod && e.code === 'KeyC') return hit(copy);
    if (mod && e.code === 'KeyV' || e.shiftKey && !e.ctrlKey && e.code === 'Insert') return hit(paste);
    if (mod && e.code === 'KeyF') return hit(() => { finding = true; setTimeout(() => findBox?.select()); });
    if (e.ctrlKey && e.code === 'Tab') return hit(() => cycle(e.shiftKey ? -1 : 1));
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.code === 'Digit0') return hit(() => zoom(0));
    if (e.ctrlKey && e.shiftKey && ['KeyN', 'KeyP', 'KeyW'].includes(e.code)) return false;
    return true;
  });
  term.onData(data => {
    if (tab.state === 'off') { if (data === 'r' || data === 'R') connect(); return; }
    if (tab.state !== 'on') return;
    const tabs = app.multi && tab.kind === 'Ssh' ? app.tabs.filter(t => t.kind === 'Ssh' && t.state === 'on').map(t => t.id) : [tab.id];
    invoke('term_input', { tabs, data });
  });
  term.onResize(s => invoke('term_resize', { tab: tab.id, cols: s.cols, rows: s.rows }));

  onMount(() => {
    term.open(host); refit();
    const ro = new ResizeObserver(refit); ro.observe(host);
    const un = listen<{ tab: string; reason: string }>('closed', e => { if (e.payload.tab === tab.id) stop(e.payload.reason); });
    un.then(connect);
    return () => { ro.disconnect(); un.then(f => f()); term.dispose(); };
  });
  // Trình duyệt chỉ cho khoảng 16 ngữ cảnh WebGL: chỉ tab đang xem mới dùng
  $effect(() => {
    if (!active) return;
    let gl: WebglAddon | undefined;
    try { gl = new WebglAddon(); gl.onContextLoss(() => { gl?.dispose(); gl = undefined; }); term.loadAddon(gl); } catch { gl = undefined; }
    requestAnimationFrame(() => { refit(); if (!document.querySelector('dialog[open]')) term.focus(); });
    return () => gl?.dispose();
  });
  function drag(e: PointerEvent) {
    const x = e.clientX, w = width, el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId);
    el.onpointermove = m => width = Math.min(700, Math.max(200, w + m.clientX - x));
    el.onpointerup = () => el.onpointermove = null;
  }
</script>
<div class="wrap">
  {#if tab.kind === 'Ssh' && files}
    <div class="files" style:width="{width}px"><Files {tab} {active} onhide={() => files = false} /></div>
    <div class="split" onpointerdown={drag} role="separator" aria-orientation="vertical"></div>
  {:else if tab.kind === 'Ssh'}<button class="flat show" title="Hiện khung file" onclick={() => files = true}><Icon name="side" /></button>{/if}
  <div class="term" bind:this={host} role="presentation" onmouseup={copy} oncontextmenu={e => { e.preventDefault(); paste(); }}
    onwheelcapture={e => { if (e.ctrlKey) { e.preventDefault(); e.stopPropagation(); zoom(e.deltaY < 0 ? 1 : -1); } }}></div>
  {#if finding}
    <input class="find" bind:this={findBox} bind:value={query} placeholder="Tìm: Enter lùi, Shift+Enter tới"
      onkeydown={e => { e.stopPropagation(); if (e.key === 'Escape') { finding = false; search.clearDecorations(); term.focus(); } else if (e.key === 'Enter' && query) e.shiftKey ? search.findNext(query) : search.findPrevious(query); }} />
  {/if}
</div>
<style>
  .wrap { display: flex; height: 100%; position: relative; background: var(--term); }
  .files { flex: none; background: var(--side); } .split { width: 5px; cursor: col-resize; background: var(--bar); touch-action: none; } .split:hover { background: var(--deep); }
  .term { flex: 1; min-width: 0; margin: 6px 0 4px 10px; } .show { align-self: start; margin: 6px 0 0 6px; }
  .find { position: absolute; top: 10px; right: 26px; width: 260px; z-index: 5; background: var(--bar); }
</style>
