<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open as openFile, save as saveFile } from '@tauri-apps/plugin-dialog';
  import { writeText } from '@tauri-apps/plugin-clipboard-manager';
  import Modal from './Modal.svelte';
  import Servers from './Servers.svelte';
  import { app, byId, openShell, save, ui } from './state.svelte';
  import { t } from './i18n.svelte';

  let { onclose }: { onclose: () => void } = $props();
  type Tool = 'network' | 'servers' | 'key' | 'wake';
  let tool = $state<Tool>('network'),
    busy = $state(false),
    result = $state(''),
    error = $state('');
  // svelte-ignore state_referenced_locally
  const tab = app.tabs.find(x => x.id === app.active);
  let host = $state(tab?.node.Host ?? ''),
    ports = $state(
      '21-25,53,80,110,139,143,443,445,1433,1521,2222,3306,3389,5432,5672,5900,6379,8080,8443,9200,15672,27017'
    ),
    mac = $state('');
  let comment = $state('devqn-term'),
    pass = $state(''),
    publicKey = $state(''),
    keyPath = $state('');
  const windows = navigator.userAgent.includes('Windows');

  async function run(f: () => Promise<string>) {
    busy = true;
    result = error = '';
    try {
      result = await f();
    } catch (e) {
      error = String(e);
    }
    busy = false;
  }
  const names: Record<number, string> = {
    21: 'FTP',
    22: 'SSH',
    23: 'Telnet',
    25: 'SMTP',
    53: 'DNS',
    80: 'HTTP',
    443: 'HTTPS',
    445: 'SMB',
    1433: 'SQL Server',
    1521: 'Oracle',
    3306: 'MySQL',
    3389: 'RDP',
    5432: 'PostgreSQL',
    5672: 'RabbitMQ',
    5900: 'VNC',
    6379: 'Redis',
    8080: 'HTTP',
    9200: 'Elasticsearch',
    15672: 'RabbitMQ',
    27017: 'MongoDB'
  };
  const scan = () =>
    run(async () => {
      const open = await invoke<number[]>('scan_ports', { host, ports });
      return open.length
        ? t('Open ports: {0}', '\n' + open.map(p => `${p}${names[p] ? '  ' + names[p] : ''}`).join('\n'))
        : t('No open ports found.');
    });
  const enter = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && host.trim() && !busy) scan();
  };
  // The host is passed as one argument, never through a shell
  function command(name: string, cmd: string[]) {
    if (!host.trim() || host.trim().startsWith('-')) return;
    onclose();
    openShell(`${name} ${host.trim()}`, [...cmd, host.trim()]);
  }
  async function makeKey() {
    const path = await saveFile({ defaultPath: 'id_ed25519', title: t('Save the private key') });
    if (path)
      await run(async () => {
        publicKey = await invoke<string>('make_key', { path, comment, passphrase: pass });
        keyPath = path;
        return t('Private key saved to {0}. Never share it. Public key:', path) + '\n\n' + publicKey;
      });
  }
  /** Takes a key that exists already. The public half lies next to it, with the ending .pub. */
  async function pickKey() {
    const f = await openFile({ title: t('Choose a public key (.pub)'), multiple: false });
    if (!f) return;
    await run(async () => {
      const path = f.endsWith('.pub') ? f : f + '.pub';
      const text = new TextDecoder().decode(await invoke<ArrayBuffer>('fs_read', { tab: '', path })).trim();
      if (!/^(ssh|ecdsa|sk-)\S* \S+/.test(text)) throw t('This is not a public key.');
      [publicKey, keyPath] = [text, path.slice(0, -4)];
      return text;
    });
  }
  const install = () =>
    run(async () => {
      await invoke('install_key', { tab: tab!.id, public: publicKey });
      const n = tab!.stored ? byId(tab!.node.Id) : null;
      if (
        n &&
        n.KeyPath !== keyPath &&
        (await ui.confirm(t('Sign in with this key from now on?'), `${n.Name}\n${keyPath}`, t('Use this key')))
      ) {
        n.KeyPath = keyPath;
        save();
      }
      return t('Added to {0}. You can now sign in with this key.', tab!.node.Name);
    });
  const tabs: [Tool, string][] = [
    ['network', 'Network'],
    ['servers', 'File servers'],
    ['key', 'SSH key'],
    ['wake', 'Wake on LAN']
  ];
</script>

<Modal title={t('Tools')} width={580} {onclose}>
  <div class="tabs" role="tablist">
    {#each tabs as [id, name]}<button
        role="tab"
        aria-selected={tool === id}
        class={['flat', { on: tool === id }]}
        onclick={() => {
          tool = id;
          result = error = '';
        }}
      >
        {t(name)}
      </button>{/each}
  </div>
  <div class="form">
    {#if tool === 'network'}
      <label>{t('Host or IP')}<input bind:value={host} spellcheck="false" onkeydown={enter} /></label>
      <label>
        {t('Ports to check')}<input class="mono" bind:value={ports} spellcheck="false" onkeydown={enter} />
      </label>
      <p>{t('Only scan computers you manage.')}</p>
      <div class="row buttons">
        <button class="main fit" disabled={busy || !host} onclick={scan}>
          {busy ? t('Working...') : t('Scan ports')}
        </button>
        <button
          class="fit"
          disabled={busy || !host}
          onclick={() => run(async () => (await invoke<string[]>('dns_lookup', { host })).join('\n'))}
        >
          {t('Look up DNS')}
        </button>
        <button class="fit" disabled={!host} onclick={() => command('Ping', windows ? ['ping.exe', '-t'] : ['ping'])}>
          Ping
        </button>
        <button
          class="fit"
          disabled={!host}
          onclick={() => command('Traceroute', [windows ? 'tracert.exe' : 'traceroute'])}
        >
          Traceroute
        </button>
      </div>
    {:else if tool === 'servers'}<Servers />
    {:else if tool === 'key'}
      <label>{t('Comment')}<input bind:value={comment} /></label>
      <label>
        {t('Passphrase')}<input
          type="password"
          bind:value={pass}
          autocomplete="new-password"
          placeholder={t('Recommended')}
        />
      </label>
      <div class="row buttons">
        <button class="main fit" disabled={busy} onclick={makeKey}>{t('Create an Ed25519 key')}</button>
        <button class="fit" disabled={busy} onclick={pickKey}>{t('Use a key I have')}</button>
        {#if publicKey}<button class="fit" onclick={() => writeText(publicKey)}>
            {t('Copy public key')}
          </button>{#if tab?.node.Kind === 'Ssh' && tab.state === 'on'}<button
              class="fit"
              disabled={busy}
              onclick={install}
            >
              {t('Install on {0}', tab.node.Name)}
            </button>{/if}{/if}
      </div>
    {:else}
      <label>{t('MAC address')}<input class="mono" bind:value={mac} placeholder="00:11:22:33:44:55" /></label>
      <div class="row buttons">
        <button
          class="main fit"
          disabled={busy || !mac}
          onclick={() =>
            run(async () => {
              await invoke('wake_on_lan', { mac });
              return t('Signal sent.');
            })}
        >
          {t('Wake up')}
        </button>
      </div>
    {/if}
    {#if error}<p class="bad" role="alert">{error}</p>{/if}
    {#if result}<pre class="mono">{result}</pre>{/if}
  </div>
  <div class="actions"><button onclick={onclose}>{t('Close')}</button></div>
</Modal>

<style>
  .tabs {
    display: flex;
    gap: 4px;
    margin-bottom: 14px;
  }
  .tabs button {
    padding: 5px 12px;
  }
  .buttons {
    flex-wrap: wrap;
  }
  pre {
    margin: 0;
    padding: 10px 12px;
    background: var(--term);
    border-radius: 8px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    max-height: 300px;
    overflow: auto;
  }
</style>
