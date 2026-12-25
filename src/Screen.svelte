<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Icon from './Icon.svelte';
  import { address, app, asks, byId, chain, save, toast, ui, withUser } from './app.svelte';
  import { t } from './i18n.svelte';
  import { scancodes } from './keys';
  import type { Tab } from './types';

  let { tab, active, visible }: { tab: Tab; active: boolean; visible: boolean } = $props();
  let box: HTMLDivElement, cv: HTMLCanvasElement;
  let cursor = $state('default'),
    why = $state(''),
    full = $state(false),
    mounted = $state(false);
  let failed = false,
    questioned = false,
    asked = '';

  function area() {
    const r = box.getBoundingClientRect(),
      d = devicePixelRatio;
    return {
      width: Math.round(r.width * d),
      height: Math.round(r.height * d),
      scale: Math.round(d * 100)
    };
  }

  const shape = (a: ReturnType<typeof area>) => `${a.width}x${a.height}@${a.scale}`;

  /** Draws one whole frame: width, height, number of areas, 0, the areas, then their pixels. */
  function draw(b: ArrayBuffer) {
    const [w, h, n] = new Uint16Array(b, 0, 4),
      areas = new Uint16Array(b, 8, n * 4),
      g = cv.getContext('2d', { alpha: false })!;
    if (cv.width !== w || cv.height !== h) {
      cv.width = w;
      cv.height = h;
    }
    let at = 8 + n * 8;
    for (let i = 0; i < areas.length; i += 4) {
      const [x, y, aw, ah] = areas.subarray(i, i + 4);
      g.putImageData(new ImageData(new Uint8ClampedArray(b, at, aw * ah * 4), aw, ah), x, y);
      at += aw * ah * 4;
    }
  }
  async function connect() {
    tab.state = 'connecting';
    why = '';
    questioned = false;
    const node = await withUser(tab.node, tab.id, 'Administrator');
    if (!node) return stop(t('Cancelled.'));
    const out = new Channel<ArrayBuffer>(b => {
      draw(b);
      requestAnimationFrame(() => invoke('rdp_ack', { tab: tab.id }));
    });
    const a = area();
    asked = shape(a);
    try {
      await invoke('open_rdp', {
        tab: tab.id,
        node,
        via: chain(tab.node),
        stored: tab.stored,
        retry: failed,
        area: a,
        out
      });
    } catch (e) {
      stop(String(e));
    }
  }
  function stop(reason: string) {
    // The time ran out while the person was reading the question about the certificate
    const refused = reason.startsWith(t('Sign-in refused: check the user name, password and domain.'));
    if (questioned && tab.state === 'connecting' && !refused && reason.startsWith(t('Could not connect.')))
      return void connect();
    // Ask for the password again only if it was refused
    failed = tab.state !== 'on' && refused;
    tab.state = 'off';
    why = reason;
    if (full) toggle();
  }

  let fitTimer = 0;
  function fitLater() {
    clearTimeout(fitTimer);
    fitTimer = window.setTimeout(() => {
      if (tab.state !== 'on' || !visible || box.clientWidth < 100) return;
      const a = area(),
        key = shape(a);
      if (key === asked) return;
      asked = key;
      invoke('rdp_resize', { tab: tab.id, area: a });
    }, 500);
  }

  // ---- Input: one message per frame, in order ----
  type Input = Record<string, unknown>;
  let queue: Input[] = [],
    frame = 0;
  function flush() {
    cancelAnimationFrame(frame);
    frame = 0;
    if (!queue.length) return;
    const list = queue;
    queue = [];
    invoke('rdp_input', { tab: tab.id, list });
  }
  function send(i: Input, now = true) {
    if (tab.state !== 'on') return;
    if (i.t === 'move' && queue.at(-1)?.t === 'move') queue.pop();
    queue.push(i);
    if (now) flush();
    else frame ||= requestAnimationFrame(flush);
  }
  // The picture keeps its proportions, so take the black borders off first
  function at(e: MouseEvent) {
    const r = cv.getBoundingClientRect(),
      k = Math.min(r.width / cv.width, r.height / cv.height);
    const clamp = (v: number, m: number) => Math.max(0, Math.min(m - 1, Math.round(v)));
    return {
      x: clamp((e.clientX - r.left - (r.width - cv.width * k) / 2) / k, cv.width),
      y: clamp((e.clientY - r.top - (r.height - cv.height * k) / 2) / k, cv.height)
    };
  }
  let wx = 0,
    wy = 0;
  function wheel(e: WheelEvent) {
    e.preventDefault();
    const k = e.deltaMode === 1 ? 40 : 1;
    wx += e.deltaX * k;
    wy += e.deltaY * k;
    const units = (v: number) => Math.max(-255, Math.min(255, Math.trunc(v * 1.2)));
    if (Math.abs(units(wy)) >= 12) {
      send({ t: 'wheel', d: units(-wy) }, false);
      wy = 0;
    }
    if (Math.abs(units(wx)) >= 12) {
      send({ t: 'wheel', d: units(wx), h: true }, false);
      wx = 0;
    }
  }
  function key(e: KeyboardEvent) {
    const code = scancodes[e.code];
    e.stopPropagation();
    if (!code) return;
    e.preventDefault();
    if (e.ctrlKey && e.altKey && e.code === 'Enter') {
      if (e.type === 'keydown' && !e.repeat) toggle();
      return;
    }
    send({ t: 'key', code, down: e.type === 'keydown' });
  }
  /** Turns the pointer of the server into a CSS cursor. */
  function shapeOf(data: string): string {
    const b = Uint8Array.from(atob(data), c => c.charCodeAt(0));
    const [w, h, x, y] = new Uint16Array(b.buffer, 0, 4);
    if (!w || !h || b.length < 8 + w * h * 4) return 'default';
    // Server pixels are screen pixels, but CSS counts in scaled ones
    const k = cv.width && cv.clientWidth ? Math.min(cv.clientWidth / cv.width, cv.clientHeight / cv.height) : 1;
    const small = Object.assign(document.createElement('canvas'), { width: w, height: h });
    small.getContext('2d')!.putImageData(new ImageData(new Uint8ClampedArray(b.buffer, 8, w * h * 4), w, h), 0, 0);
    const c = document.createElement('canvas');
    [c.width, c.height] = [Math.max(1, Math.round(w * k)), Math.max(1, Math.round(h * k))];
    if (c.width > 128 || c.height > 128) return 'default'; // browsers refuse larger ones
    c.getContext('2d')!.drawImage(small, 0, 0, c.width, c.height);
    return `url(${c.toDataURL()}) ${Math.round(x * k)} ${Math.round(y * k)}, default`;
  }
  function press(codes: string[]) {
    for (const c of codes) send({ t: 'key', code: scancodes[c], down: true });
    for (const c of [...codes].reverse()) send({ t: 'key', code: scancodes[c], down: false });
    cv.focus();
  }
  async function toggle() {
    full = !full;
    send({ t: 'release' });
    await getCurrentWindow().setFullscreen(full);
    focus();
  }
  function focus() {
    cv?.focus();
  }
  async function showLog() {
    const dir = await invoke<string>('data_path');
    invoke('reveal_local', { path: `${dir}\\logs\\rdp.log` }).catch(e => toast(String(e), true));
  }
  onMount(() => {
    const observer = new ResizeObserver(fitLater);
    observer.observe(box);
    const timer = setInterval(() => {
      if (tab.state === 'connecting' && asks.some(a => a.tab === tab.id)) questioned = true;
    }, 100);
    const off = [
      listen<{ tab: string; reason: string }>('closed', e => {
        if (e.payload.tab === tab.id) stop(e.payload.reason);
      }),
      listen<{ tab: string; event: string }>('screen', e => {
        if (e.payload.tab !== tab.id) return;
        if (e.payload.event === 'ready') return;
        if (e.payload.event !== 'connected') {
          cursor = e.payload.event;
          return;
        }
        const first = tab.state !== 'on';
        tab.state = 'on';
        failed = false;
        if (first && active) focus();
      })
    ];
    const pointers = listen<[string, string]>('pointer', ({ payload: [id, data] }) => {
      if (id === tab.id) cursor = shapeOf(data);
    });
    Promise.all([...off, pointers]).then(() => (mounted = true));
    return () => {
      observer.disconnect();
      clearInterval(timer);
      clearTimeout(fitTimer);
      [...off, pointers].forEach(o => o.then(f => f()));
      if (full) getCurrentWindow().setFullscreen(false);
    };
  });
  let started = -1;
  $effect(() => {
    const n = tab.restart;
    if (mounted && visible && started !== n) {
      started = n;
      connect();
    }
  });
  $effect(() => {
    if (active && visible && !app.overlays)
      requestAnimationFrame(() => {
        if (!document.querySelector('dialog[open], .palette')) focus();
      });
  });
</script>

<div class={['wrap', { full }]}>
  <div class="bar">
    <span>{tab.state === 'connecting' ? t('Connecting to {0}...', address(tab.node)) : address(tab.node)}</span>
    <button class="flat" disabled={tab.state !== 'on'} onclick={() => press(['ControlLeft', 'AltLeft', 'Delete'])}>
      Ctrl+Alt+Del
    </button>
    <button class="flat" disabled={tab.state !== 'on'} onclick={toggle}>
      <Icon name="full" />
      {full ? t('Exit full screen') : t('Full screen')}
    </button>
  </div>
  <div class="box" bind:this={box}>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <canvas
      bind:this={cv}
      width="1"
      height="1"
      tabindex="0"
      style:cursor
      aria-label={tab.node.Name}
      class={{ off: tab.state !== 'on' }}
      onpointermove={e => send({ t: 'move', ...at(e) }, false)}
      onpointerdown={e => {
        e.preventDefault();
        cv.focus();
        cv.setPointerCapture(e.pointerId);
        send({ t: 'button', b: e.button, down: true, ...at(e) });
      }}
      onpointerup={e => send({ t: 'button', b: e.button, down: false, ...at(e) })}
      oncontextmenu={e => e.preventDefault()}
      onwheel={wheel}
      onkeydown={key}
      onkeyup={key}
      onblur={() => send({ t: 'release' })}
    ></canvas>
    {#if tab.state === 'off'}
      <div class="msg">
        <p>{why}</p>
        <div>
          <button class="main" onclick={() => connect()}>
            {t('Reconnect')}
          </button><button onclick={showLog}>{t('Show the log')}</button>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .full {
    position: fixed;
    inset: 0;
    z-index: 30;
    background: #000;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 3px 8px 3px 12px;
    background: var(--side);
    color: var(--dim);
  }
  .bar span {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar button {
    color: var(--ink);
  }
  .box {
    flex: 1;
    min-height: 0;
    position: relative;
    background: #000;
  }
  canvas {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
    outline: none;
    touch-action: none;
  }
  .off {
    opacity: 0.2;
  }
  .msg {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    color: #e3ebed;
  }
  .msg div {
    display: flex;
    gap: 8px;
  }
  p {
    max-width: 560px;
    margin: 0;
    text-align: center;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
