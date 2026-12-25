<script lang="ts">
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import { address, app, byId, newNode, save, toast, ui } from './state.svelte';
  import { t } from './i18n.svelte';
  import { carriers, refresh, running, start, stop } from './tunnels.svelte';
  import type { Node, Tunnel } from './types';

  /** `from` is the session to suggest for a new tunnel. */
  let { from = '', onclose }: { from?: string; onclose: () => void } = $props();
  const OTHER = 'other';
  const servers = $derived(carriers());
  const list = $derived(servers.flatMap(node => node.Opt.tunnels.map(x => ({ node, x }))));
  refresh();

  type Draft = Omit<Tunnel, 'port' | 'hostPort'> & { port: number | null; hostPort: number | null };
  const empty = (): Draft => ({
    id: crypto.randomUUID(),
    name: '',
    kind: 'L',
    bind: '',
    port: null,
    host: '127.0.0.1',
    hostPort: null,
    auto: false,
    launch: false
  });
  let draft = $state<Draft | null>(null),
    server = $state(''),
    other = $state({ host: '', port: 22, user: 'root' }),
    error = $state(''),
    busy = $state('');

  function create() {
    const known = (id: string) => servers.some(n => n.Id === id);
    server = known(from) ? from : known(app.selected) ? app.selected : (servers[0]?.Id ?? OTHER);
    draft = empty();
    error = '';
  }
  function change(node: Node, x: Tunnel) {
    draft = { ...empty(), ...($state.snapshot(x) as Tunnel) };
    server = node.Id;
    error = '';
  }
  // svelte-ignore state_referenced_locally
  if (!list.length) create();

  const near = (x: { bind: string; port: number | null }) =>
    `${!x.bind || x.bind === '0.0.0.0' ? '127.0.0.1' : x.bind}:${x.port || '…'}`;
  const far = (x: { host: string; hostPort: number | null }) => `${x.host || '…'}:${x.hostPort || '…'}`;
  const kinds = [
    {
      id: 'L',
      name: 'Into the server',
      about: 'Reach a service behind the server from this computer, such as a database.'
    },
    { id: 'R', name: 'Out of the server', about: 'Let the server reach a service of this computer.' },
    { id: 'D', name: 'SOCKS5 proxy', about: 'Let a browser or other program go out through the server.' }
  ] as const;
  const result = $derived.by(() => {
    if (!draft) return '';
    // The same port on both sides is used when one is left empty
    const x = { ...draft, port: draft.port || (draft.kind === 'D' ? null : draft.hostPort) };
    return x.kind === 'L'
      ? t('Programs on this computer connect to {0}', near(x))
      : x.kind === 'R'
        ? t('Programs on the server connect to {0}', near(x))
        : t('Set the SOCKS5 proxy of the program to {0}', near(x));
  });

  async function run(node: Node, x: Tunnel) {
    busy = x.id;
    error = '';
    try {
      await start(node, x);
    } catch (e) {
      error = String(e);
    }
    busy = '';
  }
  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!draft) return;
    const go = (e.submitter as HTMLButtonElement | null)?.value !== 'save';
    const ok = (p: number | null) => Number.isInteger(p) && p! > 0 && p! < 65536;
    const x = { ...$state.snapshot(draft), host: draft.host.trim(), bind: draft.bind.trim(), name: draft.name.trim() };
    if (x.kind === 'D') x.hostPort = 0;
    else x.port ||= x.hostPort;
    if (x.kind !== 'D' && !x.host) return void (error = t('Enter a host.'));
    if (!ok(x.port) || (x.kind !== 'D' && !ok(x.hostPort)))
      return void (error = t('The port must be a number from 1 to 65535.'));
    let node = servers.find(n => n.Id === server);
    if (server === OTHER) {
      const Host = other.host.trim(),
        User = other.user.trim();
      if (!Host) return void (error = t('Enter a host.'));
      if (!ok(other.port)) return void (error = t('The port must be a number from 1 to 65535.'));
      node = servers.find(n => n.Host === Host && n.Port === other.port && n.User === User);
      if (!node) {
        const made = newNode('Ssh', { Name: Host, Host, Port: other.port, User });
        app.sessions.push(made);
        node = byId(made.Id)!;
      }
    }
    if (!node) return;
    const done = x as Tunnel;
    if (running.all[done.id]) await stop(done);
    // In place if it stays with its server, otherwise at the end of the other one
    for (const n of servers) {
      const i = n.Opt.tunnels.findIndex(y => y.id === done.id);
      if (i >= 0 && n.Id !== node.Id) n.Opt.tunnels.splice(i, 1);
    }
    const i = node.Opt.tunnels.findIndex(y => y.id === done.id);
    if (i >= 0) node.Opt.tunnels[i] = done;
    else node.Opt.tunnels.push(done);
    save();
    draft = null;
    if (go) await run(node, done);
  }
  async function remove(node: Node, x: Tunnel) {
    if (!(await ui.confirm(t('Delete this tunnel?'), x.name || `${near(x)} → ${far(x)}`, t('Delete'), true))) return;
    await stop(x);
    node.Opt.tunnels = node.Opt.tunnels.filter(y => y.id !== x.id);
    save();
  }
  function copy(x: Tunnel) {
    writeText(near(x));
    toast(t('Copied: {0}', near(x)));
  }
</script>

<Modal title={t('Tunnels')} width={760} {onclose}>
  {#if draft}
    <form class="form" onsubmit={submit}>
      <div class="kinds" role="radiogroup" aria-label={t('Type')}>
        {#each kinds as k}<button
            type="button"
            role="radio"
            aria-checked={draft.kind === k.id}
            class={{ main: draft.kind === k.id }}
            onclick={() => (draft!.kind = k.id)}
          >
            {t(k.name)}
          </button>{/each}
      </div>
      <p>{t(kinds.find(k => k.id === draft!.kind)!.about)}</p>
      {#snippet port(label: string)}<label>
          {label}<input
            type="number"
            min="1"
            max="65535"
            bind:value={draft!.port}
            placeholder={draft!.kind !== 'D' && draft!.hostPort ? String(draft!.hostPort) : '15432'}
          />
        </label>{/snippet}
      {#snippet target()}
        <label>{t('Address of the service')}<input bind:value={draft!.host} spellcheck="false" /></label>
        <label>
          {t('Port of the service')}<input
            type="number"
            min="1"
            max="65535"
            bind:value={draft!.hostPort}
            placeholder="5432"
          />
        </label>
      {/snippet}
      <div class={['way', { back: draft.kind === 'R' }]}>
        <section>
          <h3><Icon name="pc" /> {t('This computer')}</h3>
          {#if draft.kind === 'R'}{@render target()}{:else}{@render port(t('Port to open here'))}{/if}
        </section>
        <Icon name={draft.kind === 'R' ? 'left' : 'right'} size={20} color="var(--teal)" />
        <section>
          <h3><Icon name="ssh" /> {t('SSH server')}</h3>
          <label>
            {t('Go through')}<select bind:value={server}>
              {#each servers as n (n.Id)}<option value={n.Id}>{n.Name} ({n.Host})</option>{/each}
              <option value={OTHER}>{t('Another server...')}</option>
            </select>
          </label>
          {#if server === OTHER}
            <label>{t('Host or IP')}<input bind:value={other.host} spellcheck="false" /></label>
            <div class="row">
              <label>{t('User name')}<input bind:value={other.user} spellcheck="false" /></label>
              <label class="port">{t('Port')}<input type="number" min="1" max="65535" bind:value={other.port} /></label>
            </div>
          {/if}
        </section>
        <Icon name={draft.kind === 'R' ? 'left' : 'right'} size={20} color="var(--teal)" />
        <section>
          {#if draft.kind === 'R'}
            <h3><Icon name="serial" /> {t('On the server')}</h3>
            {@render port(t('Port to open there'))}
          {:else if draft.kind === 'L'}
            <h3><Icon name="serial" /> {t('Service, seen from the server')}</h3>
            {@render target()}
          {:else}
            <h3><Icon name="serial" /> {t('Everything the server can reach')}</h3>
          {/if}
        </section>
      </div>
      <p class="result">{result}</p>
      <label>
        {t('Name')}<input bind:value={draft.name} placeholder={t('Optional, for example: test database')} />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={draft.launch} />
        {t('Start when the app starts')}
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={draft.auto} />
        {t('Start when this session is opened')}
      </label>
      <details open={!!draft.bind}>
        <summary>{t('More options')}</summary>
        <label>
          {t('Listen on')}<input
            bind:value={draft.bind}
            placeholder={t('127.0.0.1, or 0.0.0.0 to let other computers in')}
            spellcheck="false"
          />
        </label>
      </details>
      {#if error}<p class="bad" role="alert">{error}</p>{/if}
      <div class="actions">
        <button type="button" onclick={() => (list.length ? ((draft = null), (error = '')) : onclose())}>
          {list.length ? t('Back') : t('Close')}
        </button>
        <button value="save">{t('Save')}</button><button class="main">{t('Save and start')}</button>
      </div>
    </form>
  {:else}
    {#each list as { node, x } (x.id)}
      {const r = $derived(running.all[x.id])}
      {const wait = $derived(busy === x.id || r?.state === 'connecting')}
      <div class="item">
        <i class={r?.state}></i>
        <div class="text">
          {#if x.name}<b>{x.name}</b>{/if}
          <span class="mono">
            {near(x)}
            {x.kind === 'R' ? '←' : '→'}
            {x.kind === 'D' ? 'SOCKS5' : far(x)}
          </span>
          <small>
            {x.kind === 'R' ? t('Opened on {0}', node.Name) : t('Through {0}', node.Name)} ({address(node)})
          </small>
          {#if wait}<small>{t('Connecting...')}</small>
          {:else if r?.state === 'waiting'}<small class="bad">{r.error} {t('Trying again...')}</small>{/if}
        </div>
        {#if x.kind !== 'R'}<button
            class="flat"
            title={t('Copy {0}', near(x))}
            aria-label={t('Copy {0}', near(x))}
            onclick={() => copy(x)}
          >
            <Icon name="file" />
          </button>{/if}
        <button class="flat" aria-label={t('Edit')} title={t('Edit')} onclick={() => change(node, x)}>
          <Icon name="edit" />
        </button>
        <button class="flat" title={t('Delete')} aria-label={t('Delete')} onclick={() => remove(node, x)}>
          <Icon name="trash" />
        </button>
        <button class={['go', { main: !r && !wait }]} onclick={() => (r || wait ? stop(x) : run(node, x))}>
          {r || wait ? t('Stop') : t('Start')}
        </button>
      </div>
    {/each}
    {#if error}<p class="bad" role="alert">{error}</p>{/if}
    <p>{t('Tunnels keep running after you close this window, until you stop them or quit the app.')}</p>
    <div class="actions">
      <button onclick={onclose}>{t('Close')}</button>
      <button class="main" onclick={create}><Icon name="plus" /> {t('New tunnel')}</button>
    </div>
  {/if}
</Modal>

<style>
  .kinds {
    display: flex;
    gap: 6px;
  }
  .way {
    display: grid;
    grid-template-columns: 1fr auto 1.2fr auto 1fr;
    align-items: center;
    gap: 10px;
  }
  section {
    display: grid;
    gap: 10px;
    align-self: stretch;
    align-content: start;
    padding: 12px;
    background: var(--side);
    border: 1px solid var(--line);
    border-radius: 10px;
    min-width: 0;
  }
  h3 {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0;
    font-size: 13.5px;
    font-weight: 600;
  }
  .row > .port {
    flex: 0 0 76px;
  }
  p {
    margin: 0;
    color: var(--dim);
  }
  .item ~ p {
    margin-top: 12px;
  }
  .result {
    color: var(--ink);
    font-weight: 600;
    padding: 8px 12px;
    background: var(--pick);
    border-radius: 8px;
    user-select: text;
  }
  .bad {
    color: var(--red);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  summary {
    color: var(--soft);
    padding: 2px 0;
  }
  details label {
    margin-top: 8px;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px 10px 9px 14px;
    background: var(--side);
    border-radius: 8px;
    margin-bottom: 6px;
  }
  .text {
    flex: 1;
    display: grid;
    gap: 1px;
    min-width: 0;
    margin-left: 4px;
    overflow-wrap: anywhere;
  }
  small {
    color: var(--dim);
  }
  .go {
    min-width: 72px;
    justify-content: center;
  }
  i {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--dim);
    flex: none;
  }
  i.on {
    background: #4ade80;
  }
  i.connecting,
  i.waiting {
    background: #d9a441;
  }
</style>
