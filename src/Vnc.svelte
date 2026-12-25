<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import RFB from '@novnc/novnc';
  import { app, chain, ui } from './app.svelte';
  import { t } from './i18n.svelte';
  import type { Node, Tab } from './types';

  let { tab, active, visible }: { tab: Tab; active: boolean; visible: boolean } = $props();
  let box: HTMLDivElement,
    why = $state(''),
    rfb: RFB | undefined,
    mounted = $state(false),
    failed = false;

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
    rfb.addEventListener('credentialsrequired', async () => {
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
        invoke('close_tab', { tab: tab.id });
        return stop(t('Cancelled.'));
      }
      if (r.save)
        invoke('set_password', { id: tab.node.Id, password: r.text }).catch(e =>
          ui.alert(t('The password was not saved'), String(e))
        );
      rfb?.sendCredentials({ username: tab.node.User, password: r.text, target: '' });
    });
    rfb.addEventListener('securityfailure', () => {
      failed = true;
      why = t('Sign-in refused: wrong password.');
    });
    rfb.addEventListener('clipboard', e =>
      navigator.clipboard?.writeText((e as CustomEvent).detail.text).catch(() => {})
    );
  }
  function stop(reason: string) {
    tab.state = 'off';
    why ||= reason;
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

<div class="wrap">
  <div class="bar">
    <span>{tab.node.Host}:{tab.node.Port}</span><button
      class="flat"
      disabled={tab.state !== 'on'}
      onclick={() => rfb?.sendCtrlAltDel()}
    >
      Ctrl+Alt+Del
    </button>
  </div>
  <div class="view">
    <div class="box" bind:this={box}></div>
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
