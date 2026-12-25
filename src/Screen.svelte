<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Icon from './Icon.svelte';
  import { app, ui, type Tab } from './lib.svelte';
  import { scancodes } from './keys';
  let { tab }: { tab: Tab } = $props();
  let box: HTMLDivElement, cv: HTMLCanvasElement, cursor = $state('default'), why = $state(''), full = $state(false), failed = false;
  const active = $derived(app.active === tab.id);
  const want = () => ({ width: Math.round(box.clientWidth * devicePixelRatio), height: Math.round(box.clientHeight * devicePixelRatio), scale: Math.round(devicePixelRatio * 100) });
  let asked = '';

  async function connect() {
    tab.state = 'connecting'; why = '';
    const n = $state.snapshot(tab.node!);
    if (!n.User) {
      const u = await ui.push({ title: 'Đăng nhập bằng user nào?', text: n.Host, value: 'Administrator', kind: 'text', tab: tab.id });
      if (!u?.text.trim()) return stop('Đã hủy.');
      n.User = u.text.trim();
    }
    const out = new Channel<ArrayBuffer>(b => {
      const [x, y, w, h, fw, fh] = new Uint16Array(b, 0, 6);
      if (cv.width !== fw || cv.height !== fh) { cv.width = fw; cv.height = fh; }
      cv.getContext('2d', { alpha: false })!.putImageData(new ImageData(new Uint8ClampedArray(b, 12), w, h), x, y);
      requestAnimationFrame(() => invoke('rdp_ack', { tab: tab.id }));
    });
    const s = want(); asked = JSON.stringify(s);
    try { await invoke('open_rdp', { tab: tab.id, node: n, stored: tab.stored, retry: failed, ...s, out }); } catch (e) { stop(String(e)); }
  }
  function stop(reason: string) { failed = tab.state === 'connecting' && reason.includes('Đăng nhập'); tab.state = 'off'; why = reason; }

  // Gom thao tác chuột trong một khung hình rồi gửi một lần, đúng thứ tự
  type In = Record<string, unknown>;
  let queue: In[] = [], timer = 0;
  const flush = () => { cancelAnimationFrame(timer); timer = 0; if (queue.length) { const list = queue; queue = []; invoke('rdp_input', { tab: tab.id, list }); } };
  function send(i: In, now = true) {
    if (tab.state !== 'on') return;
    if (i.t === 'move' && queue.at(-1)?.t === 'move') queue.pop();
    queue.push(i);
    if (now) flush(); else timer ||= requestAnimationFrame(flush);
  }
  // Hình giữ đúng tỉ lệ, nên trừ phần viền đen trước khi quy ra tọa độ máy từ xa
  const at = (e: MouseEvent) => {
    const r = cv.getBoundingClientRect(), k = Math.min(r.width / cv.width, r.height / cv.height), c = (v: number, m: number) => Math.max(0, Math.min(m - 1, Math.round(v)));
    return { x: c((e.clientX - r.left - (r.width - cv.width * k) / 2) / k, cv.width), y: c((e.clientY - r.top - (r.height - cv.height * k) / 2) / k, cv.height) };
  };
  let wx = 0, wy = 0;
  function wheel(e: WheelEvent) {
    e.preventDefault();
    const k = e.deltaMode === 1 ? 40 : 1; wx += e.deltaX * k; wy += e.deltaY * k;
    const y = Math.max(-255, Math.min(255, Math.trunc(-wy * 1.2))), x = Math.max(-255, Math.min(255, Math.trunc(wx * 1.2)));
    if (Math.abs(y) >= 12) { send({ t: 'wheel', d: y }, false); wy = 0; }
    if (Math.abs(x) >= 12) { send({ t: 'wheel', d: x, h: true }, false); wx = 0; }
  }
  function key(e: KeyboardEvent) {
    const code = scancodes[e.code]; e.stopPropagation();
    if (!code) return;
    e.preventDefault();
    if (e.ctrlKey && e.altKey && e.code === 'Enter') { if (e.type === 'keydown' && !e.repeat) toggle(); return; }
    send({ t: 'key', code, down: e.type === 'keydown' });
  }
  const press = (codes: string[]) => { for (const c of codes) send({ t: 'key', code: scancodes[c], down: true }); for (const c of [...codes].reverse()) send({ t: 'key', code: scancodes[c], down: false }); cv.focus(); };
  async function toggle() { full = !full; send({ t: 'release' }); await getCurrentWindow().setFullscreen(full); cv.focus(); }

  onMount(() => {
    let t = 0;
    const ro = new ResizeObserver(() => { clearTimeout(t); t = window.setTimeout(() => { if (tab.state !== 'on' || box.clientWidth < 100) return; const s = want(), k = JSON.stringify(s); if (k !== asked) { asked = k; invoke('rdp_resize', { tab: tab.id, ...s }); } }, 500); });
    ro.observe(box);
    const un = [
      listen<{ tab: string; reason: string }>('closed', e => { if (e.payload.tab === tab.id) { stop(e.payload.reason); if (full) toggle(); } }),
      listen<{ tab: string; event: string }>('screen', e => { if (e.payload.tab !== tab.id) return; if (e.payload.event === 'connected') { tab.state = 'on'; failed = false; if (active) cv.focus(); } else cursor = e.payload.event; })
    ];
    Promise.all(un).then(connect);
    return () => { ro.disconnect(); clearTimeout(t); un.forEach(u => u.then(f => f())); if (full) getCurrentWindow().setFullscreen(false); };
  });
  $effect(() => { if (active) requestAnimationFrame(() => cv?.focus()); });
</script>
<div class="wrap" class:full>
  <div class="bar">
    <span>{tab.state === 'connecting' ? `Đang kết nối ${tab.node!.Host}:${tab.node!.Port}...` : `${tab.node!.User ? tab.node!.User + '@' : ''}${tab.node!.Host}`}</span>
    <button class="flat" disabled={tab.state !== 'on'} onclick={() => press(['ControlLeft', 'AltLeft', 'Delete'])}>Ctrl+Alt+Del</button>
    <button class="flat" disabled={tab.state !== 'on'} onclick={toggle} title="Ctrl+Alt+Enter"><Icon name="full" /> {full ? 'Thu nhỏ' : 'Toàn màn hình'}</button>
  </div>
  <div class="box" bind:this={box}>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <canvas bind:this={cv} width="1" height="1" tabindex="0" style:cursor aria-label="Màn hình {tab.title}" class:off={tab.state !== 'on'}
      onpointermove={e => send({ t: 'move', ...at(e) }, false)} onpointerdown={e => { e.preventDefault(); cv.focus(); cv.setPointerCapture(e.pointerId); send({ t: 'button', b: e.button, down: true, ...at(e) }); }}
      onpointerup={e => send({ t: 'button', b: e.button, down: false, ...at(e) })} oncontextmenu={e => e.preventDefault()} onwheel={wheel} onkeydown={key} onkeyup={key} onblur={() => send({ t: 'release' })}></canvas>
    {#if tab.state === 'off'}<div class="msg"><p>{why}</p><button class="main" onclick={connect}>Kết nối lại</button></div>{/if}
  </div>
</div>
<style>
  .wrap { display: flex; flex-direction: column; height: 100%; } .full { position: fixed; inset: 0; z-index: 30; background: #000; }
  .bar { display: flex; align-items: center; gap: 4px; padding: 3px 8px 3px 12px; background: var(--side); } .bar span { flex: 1; color: var(--dim); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .box { flex: 1; min-height: 0; position: relative; background: #000; } canvas { width: 100%; height: 100%; object-fit: contain; display: block; outline: none; touch-action: none; } .off { opacity: .25; }
  .msg { position: absolute; inset: 0; display: grid; place-content: center; justify-items: center; gap: 14px; } p { max-width: 560px; margin: 0; text-align: center; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
</style>
