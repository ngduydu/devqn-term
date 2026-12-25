<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import { save } from './app.svelte';
  import { t } from './i18n.svelte';
  import type { Tab, Tunnel } from './types';

  let { tab, onclose }: { tab: Tab; onclose: () => void } = $props();
  let running = $state<string[]>([]),
    error = $state('');
  const empty = (): Tunnel => ({
    id: crypto.randomUUID(),
    kind: 'L',
    bind: '',
    port: null as unknown as number,
    host: '127.0.0.1',
    hostPort: null as unknown as number,
    auto: true
  });
  let draft = $state(empty());
  /** The tunnel being changed, or an empty id for a new one. */
  let changing = $state('');
  const list = $derived(tab.node.Opt.tunnels);
  const refresh = async () => {
    running = await invoke<string[]>('tunnel_list');
  };
  refresh();

  const describe = (x: Tunnel) => {
    const here = `${x.bind || '127.0.0.1'}:${x.port}`,
      there = `${x.host}:${x.hostPort}`;
    return x.kind === 'L'
      ? t('This computer {0} → server side {1}', here, there)
      : x.kind === 'R'
        ? t('Server {0} → this computer {1}', here, there)
        : t('SOCKS5 proxy on {0}', here);
  };
  async function start(x: Tunnel) {
    error = '';
    try {
      await invoke('tunnel_start', { tab: tab.id, tunnel: { ...$state.snapshot(x), hostPort: x.hostPort || 0 } });
    } catch (e) {
      error = String(e);
    }
    await refresh();
    return !error;
  }
  async function stop(x: Tunnel) {
    await invoke('tunnel_stop', { id: x.id });
    await refresh();
  }
  async function remove(x: Tunnel) {
    if (changing === x.id) leave();
    await stop(x);
    list.splice(
      list.findIndex(y => y.id === x.id),
      1
    );
    if (tab.stored) save();
  }
  async function add(e: Event) {
    e.preventDefault();
    const ok = (p: number) => Number.isInteger(p) && p > 0 && p < 65536;
    // The same port on this side is what people want most of the time
    if (draft.kind !== 'D' && !draft.port) draft.port = draft.hostPort;
    if (!ok(draft.port) || (draft.kind !== 'D' && (!draft.host.trim() || !ok(draft.hostPort))))
      return void (error = t('The port must be a number from 1 to 65535.'));
    const old = list.findIndex(x => x.id === changing);
    if (old >= 0 && running.includes(changing)) await stop(list[old]);
    if (!(await start(draft))) return;
    const x = { ...($state.snapshot(draft) as Tunnel), hostPort: draft.hostPort || 0 };
    if (old >= 0) list[old] = x;
    else list.push(x);
    if (tab.stored) save();
    leave();
  }
  function change(x: Tunnel) {
    draft = $state.snapshot(x) as Tunnel;
    changing = x.id;
    error = '';
  }
  function leave() {
    draft = empty();
    changing = '';
  }
</script>

<Modal title={t('Tunnels of {0}', tab.node.Name)} width={620} {onclose}>
  {#each list as x (x.id)}
    {const on = $derived(running.includes(x.id))}
    <div class="item">
      <i class={{ on }}></i><span>{describe(x)}</span>
      <label title={t('Start together with the session')}>
        <input type="checkbox" bind:checked={x.auto} onchange={() => tab.stored && save()} />
        {t('Auto')}
      </label>
      <button onclick={() => (on ? stop(x) : start(x))}>{on ? t('Stop') : t('Start')}</button><button
        class="flat"
        aria-label={t('Edit')}
        title={t('Edit')}
        onclick={() => change(x)}
      >
        <Icon name="edit" />
      </button><button class="flat" title={t('Delete')} aria-label={t('Delete')} onclick={() => remove(x)}>
        <Icon name="trash" />
      </button>
    </div>
  {:else}<p class="empty">
      {t('No tunnels yet. A tunnel lets this computer reach a service behind the server, such as a database.')}
    </p>{/each}
  <form class="form" onsubmit={add}>
    <label>
      {t('Type')}<select bind:value={draft.kind}>
        <option value="L">{t('Local: open a service behind the server on this computer')}</option><option value="R">
          {t('Remote: open a service of this computer on the server')}
        </option><option value="D">{t('SOCKS5 proxy through the server')}</option>
      </select>
    </label>
    <div class="row">
      <label class="port">
        {draft.kind === 'R' ? t('Port on the server') : t('Port on this computer')}<input
          type="number"
          bind:value={draft.port}
          placeholder={draft.kind !== 'D' && draft.hostPort ? String(draft.hostPort) : ''}
        />
      </label>
      {#if draft.kind !== 'D'}<label>
          {t('Target host')}<input bind:value={draft.host} spellcheck="false" />
        </label><label class="port">{t('Target port')}<input type="number" bind:value={draft.hostPort} /></label>{/if}
    </div>
    <label>
      {t('Listen on')}<input
        bind:value={draft.bind}
        placeholder={t('127.0.0.1 (only this computer)')}
        spellcheck="false"
      />
    </label>
    {#if error}<p class="bad" role="alert">{error}</p>{/if}
    <div class="actions">
      {#if changing}<button type="button" onclick={leave}>{t('Cancel')}</button>
      {:else}<button type="button" onclick={onclose}>{t('Close')}</button>{/if}<button class="main">
        {changing ? t('Save and start') : t('Add and start')}
      </button>
    </div>
  </form>
</Modal>

<style>
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px 6px 12px;
    background: var(--side);
    border-radius: 8px;
    margin-bottom: 6px;
  }
  .item span {
    flex: 1;
    overflow-wrap: anywhere;
  }
  .item label {
    display: flex;
    gap: 6px;
    align-items: center;
    color: var(--dim);
  }
  i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--dim);
    flex: none;
  }
  i.on {
    background: #4ade80;
  }
  form {
    margin-top: 18px;
  }
  .form .row > .port {
    flex: 0 0 170px;
  }
  .actions {
    margin-top: 4px;
  }
</style>
