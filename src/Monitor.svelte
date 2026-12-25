<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { size } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Tab } from './types';

  let { tab, visible }: { tab: Tab; visible: boolean } = $props();
  interface Stats {
    cpu: number | null;
    load: string;
    memory: number;
    used: number;
    total: number;
    swap: number;
    disk: number;
    diskText: string;
    down: number;
    up: number;
    days: number;
    hours: number;
    users: number;
  }
  let s = $state<Stats | null>(null),
    missing = $state(false);
  let last: { busy: number; all: number; rx: number; tx: number; at: number } | null = null;

  function parse(text: string): Stats {
    const lines = text.split('\n');
    const cpu = lines
      .find(l => l.startsWith('cpu '))!
      .trim()
      .split(/\s+/)
      .slice(1)
      .map(Number);
    const all = cpu.slice(0, 8).reduce((a, b) => a + b, 0),
      busy = all - cpu[3] - (cpu[4] ?? 0);
    const mem = (k: string) => Number(lines.find(l => l.startsWith(k + ':'))?.match(/\d+/)?.[0] ?? 0) * 1024;
    const total = mem('MemTotal'),
      used = total - (mem('MemAvailable') || mem('MemFree'));
    const disk = lines[lines.indexOf('=disk') + 1]?.trim().split(/\s+/) ?? [];
    let rx = 0,
      tx = 0;
    for (const l of lines.slice(lines.indexOf('=net') + 1, lines.indexOf('=who'))) {
      const [name, rest = ''] = l.split(/:(.*)/);
      // Virtual interfaces would count the same traffic twice
      if (/^\s*(lo|veth|docker|br-|virbr|tun|tap)/.test(name)) continue;
      const v = rest.trim().split(/\s+/).map(Number);
      rx += v[0] || 0;
      tx += v[8] || 0;
    }
    const at = performance.now() / 1000,
      p = last;
    last = { busy, all, rx, tx, at };
    const up = Number(lines[1].split(' ')[0]);
    return {
      cpu: p && all > p.all ? ((busy - p.busy) / (all - p.all)) * 100 : null,
      load: lines[0].split(' ').slice(0, 3).join(' '),
      memory: (used / total) * 100,
      used,
      total,
      swap: mem('SwapTotal') ? (1 - mem('SwapFree') / mem('SwapTotal')) * 100 : 0,
      disk: parseInt(disk[4]) || 0,
      diskText: disk.length > 3 ? `${size(Number(disk[2]) * 1024)} / ${size(Number(disk[1]) * 1024)}` : '',
      down: p ? Math.max(0, (rx - p.rx) / (at - p.at)) : 0,
      up: p ? Math.max(0, (tx - p.tx) / (at - p.at)) : 0,
      days: Math.floor(up / 86400),
      hours: Math.floor((up % 86400) / 3600),
      users: Number(lines[lines.indexOf('=who') + 1]) || 0
    };
  }

  $effect(() => {
    if (!visible || missing) return;
    let timer = 0,
      stopped = false;
    (async function poll() {
      try {
        s = parse(await invoke<string>('ssh_stats', { tab: tab.id }));
      } catch {
        if (!s) missing = true;
      } // not Linux
      if (!stopped && !missing) timer = window.setTimeout(poll, last && s?.cpu === null ? 1000 : 3000);
    })();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });
</script>

{#snippet bar(label: string, value: number | null, title: string)}
  <span class="gauge" {title}>
    {label}<meter min="0" max="100" low={70} high={90} optimum={0} value={value ?? 0}></meter><b>
      {value === null ? '–' : Math.round(value) + '%'}
    </b>
  </span>
{/snippet}

{#if s}
  <div class="monitor">
    <strong title={t('These numbers are about the server, not about this computer')}>
      {t('Server {0}', tab.title ?? tab.node.Name)}
    </strong>
    {@render bar(t('CPU'), s.cpu, t('Load: {0}', s.load))}
    {@render bar(
      t('Memory'),
      s.memory,
      `${size(s.used)} / ${size(s.total)}${s.swap ? `\nSwap ${Math.round(s.swap)}%` : ''}`
    )}
    {@render bar(t('Disk'), s.disk, '/  ' + s.diskText)}
    <span title={t('Network traffic of the server')}>
      ↓ <b>{size(Math.round(s.down))}/s</b>&ensp;↑ <b>{size(Math.round(s.up))}/s</b>
    </span>
    <span class="end">
      <span title={t('Time since the server was last started')}>{t('Running for {0} d {1} h', s.days, s.hours)}</span>
      &ensp;·&ensp;
      <span title={t('Terminals signed in to the server right now, yours included. One person can have several.')}>
        {t('{0} terminals signed in', s.users)}
      </span>
    </span>
  </div>
{/if}

<style>
  .monitor {
    display: flex;
    gap: 20px;
    padding: 4px 12px;
    background: var(--bar);
    border-top: 1px solid var(--line);
    color: var(--dim);
    font-size: 12px;
    overflow: hidden;
    white-space: nowrap;
  }
  .gauge {
    display: flex;
    align-items: center;
    gap: 7px;
  }
  b {
    color: var(--ink);
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .gauge b {
    min-width: 32px;
  }
  meter {
    width: 64px;
    height: 8px;
  }
  .end {
    margin-left: auto;
  }
</style>
