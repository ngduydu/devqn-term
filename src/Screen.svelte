<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Icon from './Icon.svelte';
  import { address, app, byId, chain, save, toast, ui, withUser } from './app.svelte';
  import { t } from './i18n.svelte';
  import { scancodes } from './keys';
  import type { Tab } from './types';

  let { tab, active, visible }: { tab: Tab; active: boolean; visible: boolean } = $props();
  let box: HTMLDivElement, cv: HTMLCanvasElement;
  let cursor = $state('default'),
    why = $state(''),
    full = $state(false),
    mounted = $state(false);
  /** native: the Windows control sits on top of `box`. rust: frames are drawn on the canvas. */
  let engine = $state<'native' | 'rust' | ''>('');
  let failed = false,
    asked = '';
  /** Signed in: only now may the size change, and only now should there be a picture. */
  let ready = false,
    watch = 0;
  const windows = navigator.userAgent.includes('Windows');

  function area() {
    const r = box.getBoundingClientRect(),
      d = devicePixelRatio;
    return {
      x: Math.round(r.x * d),
      y: Math.round(r.y * d),
      width: Math.round(r.width * d),
      height: Math.round(r.height * d),
      scale: Math.round(d * 100)
    };
  }

  async function connect() {
    tab.state = 'connecting';
    why = '';
    engine = '';
    placed = '';
    ready = false;
    clearTimeout(watch);
    const node = await withUser(tab.node, tab.id, 'Administrator');
    if (!node) return stop(t('Cancelled.'));
    const out = new Channel<ArrayBuffer>(b => {
      const [x, y, w, h, fw, fh] = new Uint16Array(b, 0, 6);
      if (cv.width !== fw || cv.height !== fh) {
        cv.width = fw;
        cv.height = fh;
      }
      cv.getContext('2d', { alpha: false })!.putImageData(new ImageData(new Uint8ClampedArray(b, 12), w, h), x, y);
      requestAnimationFrame(() => invoke('rdp_ack', { tab: tab.id }));
    });
    const a = area();
    asked = JSON.stringify(a);
    try {
      engine = await invoke('open_rdp', {
        tab: tab.id,
        node,
        via: chain(tab.node),
        stored: tab.stored,
        retry: failed,
        area: a,
        engine: tab.node.Opt.engine,
        out
      });
    } catch (e) {
      stop(String(e));
    }
  }
  /** Changes between the Windows control and the built-in engine, and remembers it for this session. */
  async function change(to: '' | 'rust') {
    tab.node.Opt.engine = to;
    const saved = byId(tab.node.Id);
    if (saved) {
      saved.Opt.engine = to;
      save();
    }
    if (full) await toggle();
    connect();
  }
  // The Windows control can fail without telling: a black tab, or a window of its own. Look at the real screen a few
  // times after sign-in, and go on with the built-in engine if there is never a picture.
  function look(tries = 0, dark = 0) {
    clearTimeout(watch);
    watch = window.setTimeout(async () => {
      if (engine !== 'native' || tab.state !== 'on') return;
      const seen = await invoke<string>('rdp_check', { tab: tab.id }).catch(() => 'unknown');
      if (engine !== 'native' || tab.state !== 'on' || seen === 'picture') return;
      if (seen !== 'unknown') dark++;
      if (dark >= 4 || (seen === 'outside' && dark >= 2)) {
        toast(t('The Windows RDP control showed no picture, so the built-in engine is used now.'));
        change('rust');
      } else if (tries < 60) look(tries + 1, dark);
    }, 2000);
  }
  function stop(reason: string) {
    clearTimeout(watch);
    // Ask for the password again only if it was refused
    failed = tab.state !== 'on' && reason.startsWith(t('Sign-in refused: check the user name, password and domain.'));
    tab.state = 'off';
    engine = '';
    why = reason;
    if (full) toggle();
  }

  // The native window covers the page, so follow the layout and step aside for dialogs and menus
  let placed = '';
  function follow() {
    if (engine !== 'native') return;
    const show = visible && tab.state !== 'off' && !document.querySelector('dialog[open], .menu, .palette');
    const a = area(),
      now = JSON.stringify([a, show]);
    if (now === placed) return;
    placed = now;
    invoke('rdp_place', { tab: tab.id, area: a, show, resize: false });
    if (show) fitLater();
  }
  let fitTimer = 0;
  function fitLater() {
    clearTimeout(fitTimer);
    fitTimer = window.setTimeout(() => {
      if (tab.state !== 'on' || !visible || box.clientWidth < 100 || (engine === 'native' && !ready)) return;
      const a = area(),
        key = JSON.stringify({ ...a, x: 0, y: 0 });
      if (key === asked) return;
      asked = key;
      if (engine === 'native') invoke('rdp_place', { tab: tab.id, area: a, show: true, resize: true });
      else invoke('rdp_resize', { tab: tab.id, area: a });
    }, 500);
  }

  // ---- Input for the canvas engine: one message per frame, in order ----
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
    if (tab.state !== 'on' || engine !== 'rust') return;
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
    if (engine === 'native') invoke('rdp_focus', { tab: tab.id });
    else cv?.focus();
  }
  async function showLog() {
    const dir = await invoke<string>('data_path');
    invoke('reveal_local', { path: `${dir}\\logs\\rdp.log` }).catch(e => toast(String(e), true));
  }
  const external = () =>
    invoke('open_mstsc', { host: tab.node.Host, port: tab.node.Port }).catch(e =>
      ui.alert(t('Could not open Remote Desktop'), String(e))
    );

  onMount(() => {
    const observer = new ResizeObserver(() => {
      follow();
      fitLater();
    });
    observer.observe(box);
    const timer = setInterval(follow, 100);
    const off = [
      listen<{ tab: string; reason: string }>('closed', e => {
        if (e.payload.tab === tab.id) stop(e.payload.reason);
      }),
      listen<{ tab: string; event: string }>('screen', e => {
        if (e.payload.tab !== tab.id) return;
        if (e.payload.event === 'fullscreen') {
          if (tab.state === 'on' && active) toggle();
          return;
        }
        if (e.payload.event === 'ready') {
          setTimeout(() => {
            ready = true;
            fitLater();
          }, 1500);
          look();
          return;
        }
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
    Promise.all(off).then(() => (mounted = true));
    return () => {
      observer.disconnect();
      clearInterval(timer);
      clearTimeout(fitTimer);
      clearTimeout(watch);
      off.forEach(o => o.then(f => f()));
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
    {#if engine === 'rust'}<button
        class="flat"
        disabled={tab.state !== 'on'}
        onclick={() => press(['ControlLeft', 'AltLeft', 'Delete'])}
      >
        Ctrl+Alt+Del
      </button>
    {:else if engine === 'native'}<small>{t('Ctrl+Alt+End sends Ctrl+Alt+Del')}</small>{/if}
    {#if windows && engine}<button
        class="flat"
        title={t('Try this if the screen stays black or the picture is wrong.')}
        onclick={() => change(engine === 'native' ? 'rust' : '')}
      >
        {engine === 'native' ? t('Black screen? Change engine') : t('Use the Windows engine')}
      </button>{/if}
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
          <button class="main" onclick={connect}>
            {t('Reconnect')}
          </button>{#if windows}<button onclick={() => change(tab.node.Opt.engine === 'rust' ? '' : 'rust')}>
              {t('Try the other engine')}
            </button><button onclick={external}>
              {t('Open in Remote Desktop')}
            </button><button onclick={showLog}>{t('Show the log')}</button>{/if}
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
