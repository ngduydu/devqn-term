<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager';
  import RFB from '@novnc/novnc';
  import Icon from './Icon.svelte';
  import { app, chain, toast, ui } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Node, Tab } from './types';

  let { tab, active, visible }: { tab: Tab; active: boolean; visible: boolean } = $props();
  let box: HTMLDivElement,
    why = $state(''),
    rfb: RFB | undefined,
    mounted = $state(false),
    full = $state(false),
    failed = false;
  /** Text both sides have, so that it does not go back and forth. */
  let shared = '';

  /** Looks like a WebSocket to noVNC, but the bytes travel through Rust. */
  function socket() {
    const s = {
      binaryType: 'arraybuffer',
      protocol: '',
      readyState: 'connecting' as string,
      onopen: null as ((e: unknown) => void) | null,
      onmessage: null as ((e: { data: ArrayBuffer }) => void) | null,
      onclose: null as ((e: unknown) => void) | null,
      onerror: null as ((e: unknown) => void) | null,
      send(data: ArrayBufferView | ArrayBuffer) {
        const bytes =
          data instanceof ArrayBuffer
            ? new Uint8Array(data.slice(0))
            : new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
        invoke('vnc_send', bytes, { headers: { tab: tab.id } });
      },
      close() {
        s.readyState = 'closed';
      }
    };
    return s;
  }
  async function connect() {
    tab.state = 'connecting';
    why = '';
    rfb?.disconnect();
    box.replaceChildren();
    const s = socket();
    const early: ArrayBuffer[] = [];
    const out = new Channel<ArrayBuffer>(data => {
      if (s.onmessage) s.onmessage({ data });
      else early.push(data);
    });
    try {
      await invoke('open_vnc', { tab: tab.id, node: $state.snapshot(tab.node), via: chain(tab.node), out });
    } catch (e) {
      return stop(String(e));
    }
    s.readyState = 'open';
    rfb = new RFB(box, s as unknown as WebSocket);
    rfb.scaleViewport = true;
    rfb.resizeSession = true;
    rfb.background = 'transparent';
    for (const data of early) s.onmessage?.({ data });
    rfb.addEventListener('connect', () => {
      tab.state = 'on';
      failed = false;
      if (active) rfb?.focus();
    });
    rfb.addEventListener('credentialsrequired', async e => {
      const types: string[] = (e as CustomEvent).detail.types;
      let username = tab.node.User;
      if (types.includes('username') && !username) {
        const u = await ui.push({ title: t('Which user name?'), text: tab.node.Host, kind: 'text', tab: tab.id });
        if (!u) {
          invoke('close_tab', { tab: tab.id, keep: true });
          return stop(t('Cancelled.'));
        }
        username = u.text.trim();
      }
      if (!types.includes('password')) return rfb?.sendCredentials({ username, password: '', target: '' });
      const saved = tab.stored && !failed ? await invoke<string | null>('vnc_password', { id: tab.node.Id }) : null;
      const r =
        saved !== null
          ? { text: saved, save: false }
          : await ui.push({
              title: t('Enter the VNC password'),
              text: tab.node.Host,
              kind: 'password',
              save: tab.stored,
              tab: tab.id
            });
      if (!r) {
        invoke('close_tab', { tab: tab.id, keep: true });
        return stop(t('Cancelled.'));
      }
      if (r.save)
        invoke('set_password', { id: tab.node.Id, password: r.text }).catch(e =>
          ui.alert(t('The password was not saved'), String(e))
        );
      rfb?.sendCredentials({ username, password: r.text, target: '' });
    });
    rfb.addEventListener('securityfailure', () => {
      failed = true;
      why = t('Sign-in refused: wrong password.');
    });
    rfb.addEventListener('clipboard', e => {
      shared = (e as CustomEvent).detail.text;
      writeText(shared).catch(() => {});
    });
  }
  /** Gives the server what was copied on this computer. Only when asked to, because VNC itself is not encrypted. */
  async function offer() {
    const text = await readText().catch(() => '');
    if (!text || text === shared) return;
    shared = text;
    rfb?.clipboardPasteFrom(text);
  }
  /** Ctrl+V: the text has to be there before the key. */
  function pasting(e: KeyboardEvent) {
    if (e.code !== 'KeyV' || !(e.ctrlKey || e.metaKey) || e.altKey || tab.state !== 'on') return;
    e.preventDefault();
    e.stopPropagation();
    if (e.type === 'keydown') offer().then(() => rfb?.sendKey(e.shiftKey ? 0x56 : 0x76, 'KeyV'));
  }
  async function toggle() {
    full = !full;
    await getCurrentWindow().setFullscreen(full);
    rfb?.focus();
  }
  function stop(reason: string) {
    tab.state = 'off';
    why ||= reason;
    if (full) toggle();
    rfb = undefined;
  }

  onMount(() => {
    const off = listen<{ tab: string; reason: string }>('closed', e => {
      if (e.payload.tab === tab.id) stop(e.payload.reason);
    });
    off.then(() => (mounted = true));
    return () => {
      off.then(f => f());
      rfb?.disconnect();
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
    if (active && !app.overlays) requestAnimationFrame(() => rfb?.focus());
  });
</script>

<div class={['wrap', { full }]}>
  <div class="bar">
    <span>{tab.node.Host}:{tab.node.Port}</span><button
      class="flat"
      disabled={tab.state !== 'on'}
      onclick={() => rfb?.sendCtrlAltDel()}
    >
      Ctrl+Alt+Del
    </button>
    <button
      class="flat"
      disabled={tab.state !== 'on'}
      title={t('Then paste there with the mouse or the menu. Ctrl+V does both at once')}
      onclick={() => offer().then(() => toast(t('The text you copied is on the server.')))}
    >
      {t('Send what I copied')}
    </button>
    <button class="flat" disabled={tab.state !== 'on'} onclick={toggle}>
      <Icon name="full" />
      {full ? t('Exit full screen') : t('Full screen')}
    </button>
  </div>
  <div class="view">
    <div class="box" bind:this={box} onkeydowncapture={pasting} onkeyupcapture={pasting} role="presentation"></div>
    {#if tab.state === 'off'}<div class="over">
        <p>{why}</p>
        <button class="main" onclick={connect}>{t('Reconnect')}</button>
      </div>{/if}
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
    padding: 3px 8px 3px 12px;
    background: var(--side);
    color: var(--dim);
  }
  .bar span {
    flex: 1;
  }
  .view {
    flex: 1;
    min-height: 0;
    position: relative;
    background: #000;
  }
  .box {
    height: 100%;
  }
  .over {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    background: var(--term);
  }
  p {
    max-width: 520px;
    margin: 0;
    text-align: center;
    white-space: pre-wrap;
  }
</style>
