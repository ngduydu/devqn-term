<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import Modal from './Modal.svelte';
  import { app, chain, walk } from './app.svelte';
  import { t } from './i18n.svelte';

  let { onclose }: { onclose: () => void } = $props();
  interface Row {
    state: 'wait' | 'run' | 'ok' | 'bad';
    output: string;
    open: boolean;
  }
  const hosts = [...walk(app.sessions)].filter(n => n.Kind === 'Ssh');
  let picked = $state<string[]>([]),
    command = $state(''),
    rows = $state<Record<string, Row>>({}),
    busy = $state(false);
  const id = crypto.randomUUID();
  let stopped = false;
  const done = $derived(Object.values(rows).filter(r => r.state === 'ok' || r.state === 'bad').length);

  async function run(e: Event) {
    e.preventDefault();
    if (!picked.length || !command.trim() || busy) return;
    busy = true;
    rows = Object.fromEntries(picked.map(p => [p, { state: 'wait', output: '', open: false }]));
    const queue = hosts.filter(n => picked.includes(n.Id));
    const worker = async () => {
      for (let n = queue.shift(); n && !stopped; n = queue.shift()) {
        const row = rows[n.Id];
        row.state = 'run';
        try {
          const r = await invoke<{ output: string; code: number | null }>('run_command', {
            tab: `${id}-${n.Id}`,
            node: { ...$state.snapshot(n), User: n.User || 'root' },
            via: chain(n),
            command
          });
          row.output = r.output.trimEnd() || t('(no output)');
          row.state = r.code === 0 ? 'ok' : 'bad';
          if (r.code) row.output += `\n[${t('exit code {0}', r.code)}]`;
        } catch (x) {
          row.output = String(x);
          row.state = 'bad';
        }
        row.open = row.state === 'bad' || picked.length <= 3;
      }
    };
    await Promise.all(Array.from({ length: 8 }, worker));
    busy = false;
  }
  const labels = { wait: 'Waiting', run: 'Running', ok: 'Done', bad: 'Failed' };
</script>

<Modal
  title={t('Run a command on many servers')}
  width={820}
  onclose={() => {
    stopped = true;
    onclose();
  }}
>
  <form class="form" onsubmit={run}>
    <label>
      {t('Command')}<input class="mono" bind:value={command} spellcheck="false" placeholder="uptime; df -h /" />
    </label>
    <div class="hosts">
      <div class="head">
        <label class="check">
          <input
            type="checkbox"
            checked={picked.length === hosts.length && hosts.length > 0}
            onchange={e => (picked = e.currentTarget.checked ? hosts.map(h => h.Id) : [])}
          />
          {t('All SSH servers')}
        </label><span>{busy || done ? `${done} / ${Object.keys(rows).length}` : t('{0} selected', picked.length)}</span>
      </div>
      {#each hosts as n (n.Id)}
        {const r = $derived(rows[n.Id])}
        <div class="host">
          <label class="check">
            <input type="checkbox" value={n.Id} bind:group={picked} disabled={busy} /> <b>{n.Name}</b>
            <span>{n.Host}</span>
          </label>
          {#if r}<button
              type="button"
              class={['flat', r.state]}
              disabled={!r.output}
              aria-expanded={r.open}
              onclick={() => (r.open = !r.open)}
            >
              {t(labels[r.state])}
            </button>{/if}
        </div>
        {#if r?.open && r.output}<pre class="mono">{r.output}</pre>{/if}
      {:else}<p>{t('Add SSH sessions first.')}</p>{/each}
    </div>
    <p>{t('The command runs without a terminal, so programs that ask questions will not work.')}</p>
    <div class="actions">
      <button
        type="button"
        onclick={() => {
          stopped = true;
          onclose();
        }}
      >
        {t('Close')}
      </button><button class="main" disabled={busy || !picked.length || !command.trim()}>
        {busy ? t('Working...') : t('Run')}
      </button>
    </div>
  </form>
</Modal>

<style>
  .hosts {
    max-height: 48vh;
    overflow: auto;
    background: var(--side);
    border-radius: 8px;
    padding: 4px 12px;
  }
  .head,
  .host {
    display: flex;
    align-items: center;
    min-height: 32px;
  }
  .head {
    border-bottom: 1px solid var(--line);
    position: sticky;
    top: -4px;
    background: var(--side);
  }
  .head span {
    margin-left: auto;
    color: var(--dim);
  }
  .host label {
    flex: 1;
  }
  b {
    color: var(--ink);
    font-weight: 500;
  }
  span {
    color: var(--dim);
  }
  .ok {
    color: #3fae7a;
  }
  .bad {
    color: var(--red);
  }
  pre {
    margin: 0 0 8px 24px;
    padding: 8px 12px;
    background: var(--term);
    border-radius: 6px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    max-height: 240px;
    overflow: auto;
  }
  .actions {
    margin-top: 0;
  }
</style>
