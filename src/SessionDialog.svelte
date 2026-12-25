<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open } from '@tauri-apps/plugin-dialog';
  import Modal from './Modal.svelte';
  import { app, focused, isSession, ui, walk } from './app.svelte';
  import { t } from './i18n.svelte';
  import { colors, kindNames, ports, type Kind, type Node } from './types';

  let { node, isNew, onclose, onsave }: { node: Node; isNew: boolean; onclose: () => void; onsave: (n: Node) => void } =
    $props();
  // svelte-ignore state_referenced_locally
  let n = $state({ ...$state.snapshot(node), Children: [] } as Node);
  let password = $state(''),
    saved = $state(false),
    forget = $state(false),
    error = $state('');
  // svelte-ignore state_referenced_locally
  let command = $state(node.Opt.cmd.map(quote).join(' '));
  let serial = $state<string[]>([]);

  const kinds: Kind[] = ['Ssh', 'Rdp', 'Sftp', 'Ftp', 'Vnc', 'Telnet', 'Serial', 'Shell'];
  const remote = $derived(n.Kind in ports);
  const overSsh = $derived(n.Kind === 'Ssh' || n.Kind === 'Sftp');
  const jumps = $derived([...walk(app.sessions)].filter(x => isSession(x) && x.Kind === 'Ssh' && x.Id !== n.Id));

  // svelte-ignore state_referenced_locally
  if (!isNew) invoke<boolean>('has_password', { id: node.Id }).then(v => (saved = v));
  invoke<string[]>('list_serial').then(v => (serial = v));

  function quote(a: string) {
    return /\s/.test(a) ? `"${a}"` : a;
  }
  function setKind(k: Kind) {
    if (!n.Port || n.Port === ports[n.Kind]) n.Port = ports[k] ?? 0;
    if (k === 'Serial' && !n.Opt.baud) n.Opt.baud = 115200;
    n.Kind = k;
  }
  async function submit(e: Event) {
    e.preventDefault();
    n.Host = n.Host.trim();
    n.User = n.User.trim();
    n.Port = Number(n.Port);
    if (n.Kind === 'Shell') {
      n.Opt.cmd = [...command.matchAll(/"([^"]*)"|(\S+)/g)].map(m => m[1] ?? m[2]);
      if (!n.Opt.cmd.length) return void (error = t('Enter a command.'));
    } else if (!n.Host) return void (error = t('Enter a host.'));
    if (remote && !(Number.isInteger(n.Port) && n.Port > 0 && n.Port < 65536))
      return void (error = t('The port must be a number from 1 to 65535.'));
    n.Name = n.Name.trim() || n.Host || n.Opt.cmd[0];
    if (!overSsh) n.KeyPath = '';
    try {
      if (password) await invoke('set_password', { id: n.Id, password });
      else if (forget) await invoke('delete_password', { id: n.Id });
    } catch (x) {
      await ui.alert(
        t('The password was not saved'),
        `${x}\n\n${t('The session is saved. You will be asked for the password when connecting.')}`
      );
    }
    onsave($state.snapshot(n) as Node);
  }
  async function browse() {
    const f = await open({ title: t('Choose a private key'), multiple: false });
    if (f) n.KeyPath = f;
  }
</script>

<Modal title={isNew ? t('New session') : t('Edit session')} width={560} {onclose}>
  <form class="form" onsubmit={submit}>
    <div class="kinds" role="radiogroup" aria-label={t('Type')}>
      {#each kinds as k}<button
          type="button"
          role="radio"
          aria-checked={n.Kind === k}
          class={{ main: n.Kind === k }}
          onclick={() => setKind(k)}
        >
          {t(kindNames[k])}
        </button>{/each}
    </div>
    {#if remote}
      <div class="row">
        <label>{t('Host or IP')}<input bind:value={n.Host} {@attach focused} spellcheck="false" /></label>
        <label class="port">{t('Port')}<input bind:value={n.Port} inputmode="numeric" /></label>
      </div>
    {:else if n.Kind === 'Serial'}
      <div class="row">
        <label>
          {t('Device')}<input bind:value={n.Host} list="serial" placeholder="COM3, /dev/ttyUSB0" /><datalist
            id="serial"
          >
            {#each serial as s}<option value={s}></option>{/each}
          </datalist>
        </label>
        <label class="port">{t('Baud rate')}<input type="number" min="50" bind:value={n.Opt.baud} /></label>
      </div>
    {:else}
      <label>
        {t('Command')}<input
          class="mono"
          bind:value={command}
          spellcheck="false"
          placeholder="powershell.exe -NoLogo"
        />
      </label>
    {/if}
    <label>{t('Name')}<input bind:value={n.Name} placeholder={t('Uses the host if empty')} /></label>
    {#if remote && n.Kind !== 'Vnc' && n.Kind !== 'Telnet'}
      <label>
        {t('User name')}<input
          bind:value={n.User}
          spellcheck="false"
          placeholder={n.Kind === 'Rdp' ? 'Administrator, DOMAIN\\user' : n.Kind === 'Ftp' ? 'anonymous' : 'root'}
        />
      </label>
    {/if}
    {#if remote && n.Kind !== 'Telnet'}
      <label>
        {overSsh ? t('Password or key passphrase') : t('Password')}<input
          type="password"
          bind:value={password}
          autocomplete="new-password"
          placeholder={saved ? t('Saved. Leave empty to keep it') : t('Leave empty to be asked when connecting')}
        />
      </label>
      {#if saved && !password}<label class="check">
          <input type="checkbox" bind:checked={forget} />
          {t('Delete the saved password')}
        </label>{/if}
    {/if}
    {#if overSsh}
      <label>
        {t('Private key file')}<span class="row">
          <input bind:value={n.KeyPath} placeholder={t('Optional')} spellcheck="false" /><button
            class="fit"
            type="button"
            onclick={browse}
          >
            {t('Choose')}
          </button>
        </span>
      </label>
    {/if}

    <details open={!isNew && JSON.stringify(n.Opt).includes('true')}>
      <summary>{t('More options')}</summary>
      <div class="form">
        {#if remote}
          <label>
            {t('Connect through (jump host)')}
            <select bind:value={n.Opt.jump}>
              <option value="">{t('Directly')}</option>{#each jumps as j}<option value={j.Id}>
                  {j.Name} ({j.Host})
                </option>{/each}
            </select>
          </label>
        {/if}
        {#if n.Kind === 'Ssh'}
          <label>
            {t('Run after sign-in')}<input
              class="mono"
              bind:value={n.Opt.startup}
              spellcheck="false"
              placeholder="cd /var/www && ls"
            />
          </label>
          <label class="check">
            <input type="checkbox" bind:checked={n.Opt.x11} />
            {t('Show graphical programs of the server (X11)')}
          </label>
          <label class="check">
            <input type="checkbox" bind:checked={() => !n.Opt.noMonitor, v => (n.Opt.noMonitor = !v)} />
            {t('Show CPU, memory and network usage')}
          </label>
        {/if}
        {#if ['Ssh', 'Telnet', 'Serial', 'Shell'].includes(n.Kind)}<label class="check">
            <input type="checkbox" bind:checked={n.Opt.log} />
            {t('Write everything on screen to a log file')}
          </label>{/if}
        {#if ['Ssh', 'Sftp', 'Telnet'].includes(n.Kind)}<label class="check">
            <input type="checkbox" bind:checked={n.Opt.auto} />
            {t('Reconnect automatically when the connection drops')}
          </label>{/if}
        {#if n.Kind === 'Ftp'}<label class="check">
            <input type="checkbox" bind:checked={n.Opt.tls} />
            {t('Encrypt with TLS (FTPS)')}
          </label>{/if}
        {#if n.Kind === 'Rdp'}
          <label class="check">
            <input type="checkbox" bind:checked={n.Opt.drives} />
            {t('Share the drives of this computer')}
          </label>
          <label class="check"><input type="checkbox" bind:checked={n.Opt.printers} /> {t('Share printers')}</label>
          <label class="check">
            <input type="checkbox" bind:checked={n.Opt.admin} />
            {t('Administrative session')}
          </label>
          <label class="check">
            <input type="checkbox" bind:checked={n.Opt.mute} />
            {t('Do not play remote sound')}
          </label>
          <label class="check">
            <input
              type="checkbox"
              bind:checked={() => n.Opt.engine === 'windows', v => (n.Opt.engine = v ? 'windows' : '')}
            />
            {t('Use the Remote Desktop control of Windows (needed for drives and printers)')}
          </label>
        {/if}
        <div class="colors" role="radiogroup" aria-label={t('Color')}>
          <span>{t('Color')}</span>
          {#each ['', ...Object.keys(colors)] as c}<button
              type="button"
              role="radio"
              aria-checked={n.Opt.color === c}
              aria-label={c || t('None')}
              class={['dot', { none: !c }]}
              style:background={colors[c]}
              onclick={() => (n.Opt.color = c)}
            ></button>{/each}
        </div>
      </div>
    </details>
    <label>{t('Note')}<input bind:value={n.Note} /></label>
    {#if error}<p class="bad" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" onclick={onclose}>{t('Cancel')}</button><button class="main">{t('Save')}</button>
    </div>
  </form>
</Modal>

<style>
  .kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .form .row > .port {
    flex: 0 0 110px;
  }
  .actions {
    margin-top: 4px;
  }
  summary {
    color: var(--soft);
    padding: 2px 0;
  }
  details .form {
    padding-top: 12px;
  }
  .colors {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--soft);
  }
  .dot {
    width: 20px;
    height: 20px;
    padding: 0;
    border-radius: 50%;
  }
  .dot[aria-checked='true'] {
    box-shadow:
      0 0 0 2px var(--bar),
      0 0 0 4px var(--teal);
  }
  .none {
    background: none;
    border: 1px dashed var(--dim);
  }
</style>
