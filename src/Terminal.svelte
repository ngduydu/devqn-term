<script lang="ts">
  import { onMount } from 'svelte';
  import { Channel, invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { readText, writeText } from '@tauri-apps/plugin-clipboard-manager';
  import { openUrl } from '@tauri-apps/plugin-opener';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import { SearchAddon } from '@xterm/addon-search';
  import { WebLinksAddon } from '@xterm/addon-web-links';
  import { WebglAddon } from '@xterm/addon-webgl';
  import { save as saveFile } from '@tauri-apps/plugin-dialog';
  import FileManager from './FileManager.svelte';
  import Files from './Files.svelte';
  import Icon from './Icon.svelte';
  import Monitor from './Monitor.svelte';
  import { address, app, chain, cycle, drag, saveSettings, settings, toast, type, ui, withUser } from './state.svelte';
  import { t } from './i18n.svelte';
  import { highlighter } from './highlight';
  import { themes } from './themes';
  import type { Tab } from './types';

  let { tab, active, visible, single }: { tab: Tab; active: boolean; visible: boolean; single: boolean } = $props();
  // svelte-ignore state_referenced_locally
  const kind = tab.node.Kind;
  const filesOnly = kind === 'Sftp' || kind === 'Ftp';
  let host: HTMLDivElement,
    findBox = $state<HTMLInputElement>();
  let finding = $state(false),
    query = $state(''),
    menu = $state<{ x: number; y: number } | null>(null),
    start = $state(''),
    why = $state(''),
    mounted = $state(false);

  const term = new Terminal({ cursorBlink: true, allowProposedApi: true, macOptionIsMeta: true });
  const fit = new FitAddon(),
    search = new SearchAddon();
  term.loadAddon(fit);
  term.loadAddon(search);
  term.loadAddon(
    new WebLinksAddon((e, url) => {
      if (e.ctrlKey || e.metaKey) openUrl(url);
    })
  );

  const refit = () => {
    if (host?.clientWidth > 40 && host.clientHeight > 40) fit.fit();
  };
  const canFocus = () => active && !filesOnly && !tab.files && !document.querySelector('dialog[open], .palette');

  $effect(() => {
    term.options.theme = (themes[settings.termTheme] ?? themes.devqn).colors;
    term.options.fontFamily = `${settings.font ? `'${settings.font}', ` : ''}'Cascadia Mono', 'SF Mono', Menlo, Consolas, 'DejaVu Sans Mono', monospace`;
    term.options.fontSize = settings.fontSize;
    term.options.scrollback = settings.scrollback;
    refit();
  });

  let retry = 0;
  async function connect() {
    clearTimeout(retry);
    tab.state = 'connecting';
    why = '';
    const node =
      kind === 'Ssh' || filesOnly
        ? await withUser(tab.node, tab.id, kind === 'Ftp' ? 'anonymous' : 'root')
        : ($state.snapshot(tab.node) as Tab['node']);
    if (!node) return stop(t('Cancelled.'), false);
    if (kind !== 'Shell') term.write(`\x1b[90m${t('Connecting to {0}...', address(node))}\x1b[0m\r\n`);
    const out = new Channel<ArrayBuffer>(b => {
      const bytes = new Uint8Array(b);
      term.write(bytes, () => invoke('term_ack', { tab: tab.id, n: bytes.length }));
    });
    try {
      await invoke('open_terminal', {
        tab: tab.id,
        node,
        via: chain(tab.node),
        stored: tab.stored,
        cols: term.cols,
        rows: term.rows,
        out
      });
      tab.state = 'on';
      invoke('term_resize', { tab: tab.id, cols: term.cols, rows: term.rows });
      if (canFocus()) term.focus();
    } catch (e) {
      stop(String(e), retrying);
    }
  }
  let retrying = false;
  function stop(reason: string, lost: boolean) {
    tab.state = 'off';
    why = reason;
    term.write(`\r\n\x1b[33m${reason.replace(/\n/g, '\r\n')}\x1b[0m\r\n`);
    retrying = lost && tab.node.Opt.auto;
    if (retrying) {
      term.write(`\x1b[90m${t('Reconnecting in 5 seconds...')}\x1b[0m\r\n`);
      retry = window.setTimeout(connect, 5000);
    } else term.write(`\x1b[90m${t('Press R to reconnect.')}\x1b[0m\r\n`);
    if (canFocus()) term.focus();
  }
  async function paste() {
    if (tab.state !== 'on') return;
    const text = await readText().catch(() => '');
    if (!text) return;
    const lines = text.replace(/[\r\n]+$/, '').split('\n').length;
    if (
      settings.confirmPaste &&
      lines > 1 &&
      !(await ui.confirm(
        t('Paste {0} lines into the terminal?', lines),
        t('The server may run each line right away.'),
        t('Paste')
      ))
    )
      return;
    term.paste(text);
    term.focus();
  }
  const copy = () => {
    const s = term.getSelection();
    if (s) writeText(s);
  };
  /** Everything in the scrollback as plain text. */
  async function saveOutput() {
    const path = await saveFile({ defaultPath: `${tab.node.Name.replace(/[^\p{L}\p{N}._ -]/gu, '_')}.txt` });
    if (!path) return;
    const b = term.buffer.normal,
      out: string[] = [];
    for (let i = 0; i < b.length; i++) {
      const line = b.getLine(i);
      const text = line?.translateToString(true) ?? '';
      if (line?.isWrapped && out.length) out[out.length - 1] += text;
      else out.push(text);
    }
    try {
      await invoke('fs_write', { tab: '', path, content: out.join('\n').trimEnd() + '\n' });
      toast(t('Saved to {0}', path));
    } catch (e) {
      ui.alert(t('Not saved: {0}', path), String(e));
    }
  }
  function find() {
    finding = true;
    setTimeout(() => findBox?.select());
  }
  function openMenu(e: MouseEvent) {
    menu = { x: Math.min(e.clientX, innerWidth - 260), y: Math.max(8, Math.min(e.clientY, innerHeight - 370)) };
  }
  function showFiles(on: boolean) {
    settings.filePanel = on;
    saveSettings();
  }
  function zoom(step: number) {
    settings.fontSize = step ? Math.min(40, Math.max(7, settings.fontSize + step)) : 14;
    saveSettings();
  }

  term.attachCustomKeyEventHandler(e => {
    const hit = (run: () => void) => {
      e.preventDefault();
      if (e.type === 'keydown') run();
      return false;
    };
    const mod = (e.ctrlKey && e.shiftKey) || e.metaKey;
    if (mod && e.code === 'KeyC') return hit(copy);
    if ((mod && e.code === 'KeyV') || (e.shiftKey && !e.ctrlKey && e.code === 'Insert')) return hit(paste);
    if (mod && e.code === 'KeyF') return hit(find);
    if (e.ctrlKey && e.code === 'Tab') return hit(() => cycle(e.shiftKey ? -1 : 1));
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.code === 'Digit0') return hit(() => zoom(0));
    // Leave the app shortcuts to the window
    return !(mod && ['KeyN', 'KeyP', 'KeyW', 'KeyT'].includes(e.code)) && e.key !== 'F11';
  });
  term.onData(data => {
    if (tab.state === 'off') {
      if (data === 'r' || data === 'R') connect();
    } else if (tab.state === 'on') type(tab, data);
  });
  term.onResize(s => invoke('term_resize', { tab: tab.id, cols: s.cols, rows: s.rows }));

  onMount(() => {
    term.open(host);
    refit();
    const observer = new ResizeObserver(refit);
    observer.observe(host);
    const off = listen<{ tab: string; reason: string; lost: boolean }>('closed', e => {
      if (e.payload.tab === tab.id) stop(e.payload.reason, e.payload.lost);
    });
    off.then(() => (mounted = true));
    return () => {
      clearTimeout(retry);
      observer.disconnect();
      off.then(f => f());
      term.dispose();
    };
  });
  // Restored tabs connect when first shown
  let started = -1;
  $effect(() => {
    const n = tab.restart;
    if (mounted && visible && started !== n) {
      started = n;
      connect();
    }
  });
  $effect(() => {
    if (!settings.highlight || filesOnly) return;
    return highlighter(term, () => settings.termTheme === 'paper');
  });
  // Browsers allow about 16 WebGL contexts, so only visible terminals get one
  $effect(() => {
    if (!visible || filesOnly) return;
    let gl: WebglAddon | undefined;
    try {
      gl = new WebglAddon();
      gl.onContextLoss(() => {
        gl?.dispose();
        gl = undefined;
      });
      term.loadAddon(gl);
    } catch {
      gl = undefined;
    }
    requestAnimationFrame(refit);
    return () => gl?.dispose();
  });
  $effect(() => {
    if (!active || !visible || app.overlays || tab.files) return;
    // Repaint too: a WebKit terminal can stay stale after a dialog covered it
    requestAnimationFrame(() => {
      if (canFocus()) term.focus();
      term.refresh(0, term.rows - 1);
    });
  });
</script>

<svelte:window onclick={() => (menu = null)} />
<div class="wrap">
  <div class="body">
    {#if filesOnly}
      <div class="files wide">
        <FileManager {tab} {active} />
        {#if tab.state === 'off'}<div class="over">
            <p>{why}</p>
            <button class="main" onclick={connect}>{t('Reconnect')}</button>
          </div>{/if}
      </div>
    {:else if tab.files}
      <div class="files wide"><FileManager {tab} {active} {start} onback={() => (tab.files = false)} /></div>
    {:else if kind === 'Ssh' && single && settings.filePanel}
      <div class="files" style:width="{settings.filePanelWidth}px">
        <Files
          {tab}
          {active}
          onhide={() => showFiles(false)}
          onmanager={path => {
            start = path;
            tab.files = true;
          }}
        />
      </div>
      <div
        class="split"
        onpointerdown={e => {
          const w = settings.filePanelWidth;
          drag(e, d => {
            settings.filePanelWidth = Math.min(800, Math.max(200, w + d));
            saveSettings();
          });
        }}
        role="separator"
        aria-orientation="vertical"
      ></div>
    {:else if kind === 'Ssh' && single}
      <button class="flat show" title={t('Show files')} onclick={() => showFiles(true)}><Icon name="side" /></button>
    {/if}
    <div
      class={['term', { gone: filesOnly || tab.files }]}
      style:background={(themes[settings.termTheme] ?? themes.devqn).colors.background}
      bind:this={host}
      role="presentation"
      onmouseup={() => settings.copyOnSelect && copy()}
      oncontextmenu={e => {
        e.preventDefault();
        if (settings.rightClickPaste && !e.ctrlKey && !e.shiftKey) paste();
        else openMenu(e);
      }}
      onwheelcapture={e => {
        if (e.ctrlKey) {
          e.preventDefault();
          e.stopPropagation();
          zoom(e.deltaY < 0 ? 1 : -1);
        }
      }}
    ></div>
    {#if finding}
      <input
        class="find"
        bind:this={findBox}
        bind:value={query}
        placeholder={t('Find: Enter for previous, Shift+Enter for next')}
        onkeydown={e => {
          e.stopPropagation();
          if (e.key === 'Escape') {
            finding = false;
            search.clearDecorations();
            term.focus();
          } else if (e.key === 'Enter' && query) e.shiftKey ? search.findNext(query) : search.findPrevious(query);
        }}
      />
    {/if}
  </div>
  {#if menu}
    <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px">
      <button onclick={copy} disabled={!term.hasSelection()}>{t('Copy')}<kbd>Ctrl+Shift+C</kbd></button>
      <button onclick={paste}>{t('Paste')}<kbd>Ctrl+Shift+V</kbd></button>
      <button onclick={() => term.selectAll()}>{t('Select all')}</button>
      <button onclick={find}>{t('Find')}<kbd>Ctrl+Shift+F</kbd></button>
      <hr />
      <button onclick={saveOutput}>{t('Save the output to a file')}</button>
      <button onclick={() => term.clear()}>{t('Clear the scrollback')}</button>
      <button
        onclick={() => {
          term.reset();
          invoke('term_input', { tabs: [tab.id], data: '\f' });
        }}
      >
        {t('Reset the terminal')}
      </button>
      <hr />
      <button
        onclick={() => {
          settings.highlight = !settings.highlight;
          saveSettings();
        }}
      >
        {settings.highlight ? t('Stop coloring errors and addresses') : t('Color errors and addresses')}
      </button>
      <button
        onclick={() => (app.recording = app.recording === null ? '' : app.recording)}
        disabled={app.recording !== null}
      >
        {t('Record what I type')}
      </button>
      {#if kind === 'Ssh'}<button onclick={() => (tab.files = true)}>{t('File manager')}</button>{/if}
    </div>
  {/if}
  {#if kind === 'Ssh' && !tab.node.Opt.noMonitor && tab.state === 'on'}<Monitor {tab} {visible} />{/if}
</div>

<style>
  .wrap {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    position: relative;
    background: var(--term);
  }
  .files {
    flex: none;
    background: var(--side);
    position: relative;
  }
  .wide {
    flex: 1;
  }
  .split {
    width: 5px;
    cursor: col-resize;
    background: var(--bar);
    touch-action: none;
  }
  .split:hover {
    background: var(--deep);
  }
  .term {
    flex: 1;
    min-width: 0;
    padding: 6px 0 4px 10px;
  }
  .gone {
    display: none;
  }
  .show {
    align-self: start;
    margin: 6px 0 0 6px;
  }
  .find {
    position: absolute;
    top: 10px;
    right: 26px;
    width: 300px;
    z-index: 5;
    background: var(--bar);
  }
  .over {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    background: color-mix(in srgb, var(--side) 88%, transparent);
  }
  kbd {
    margin-left: auto;
    padding-left: 24px;
    font: inherit;
    font-size: 12px;
    color: var(--dim);
  }
  .menu {
    min-width: 250px;
  }
  p {
    max-width: 520px;
    margin: 0;
    text-align: center;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
</style>
