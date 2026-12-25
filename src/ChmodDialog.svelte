<script lang="ts">
  import Modal from './Modal.svelte';
  import { t } from './i18n.svelte';
  import type { Pane } from './pane.svelte';

  let { pane, onclose }: { pane: Pane; onclose: () => void } = $props();
  // svelte-ignore state_referenced_locally
  const list = pane.sel;
  const folder = list.some(x => x.dir);
  let mode = $state(list[0]?.mode ?? 0o644),
    inside = $state<'' | 'files' | 'dirs' | 'all'>('');
  let text = $state((list[0]?.mode ?? 0o644).toString(8).padStart(3, '0'));
  const ok = $derived(/^[0-7]{3,4}$/.test(text));

  function flip(bit: number) {
    mode ^= bit;
    text = mode.toString(8).padStart(3, '0');
  }
  function save(e: SubmitEvent) {
    e.preventDefault();
    if (!ok) return;
    pane.chmod(mode, inside === 'files' || inside === 'all', inside === 'dirs' || inside === 'all');
    onclose();
  }
</script>

<Modal
  title={list.length === 1 ? t('Permissions of {0}', list[0].name) : t('Permissions of {0} items', list.length)}
  {onclose}
>
  <form class="form" onsubmit={save}>
    <table>
      <thead>
        <tr><th></th><th>{t('Read')}</th><th>{t('Write')}</th><th>{t('Execute')}</th></tr>
      </thead>
      <tbody>
        {#each [t('Owner'), t('Group'), t('Everyone')] as who, i}
          <tr>
            <th>{who}</th>
            {#each [4, 2, 1] as bit}
              {const b = $derived(bit << (6 - i * 3))}
              <td>
                <input
                  type="checkbox"
                  checked={(mode & b) !== 0}
                  onchange={() => flip(b)}
                  aria-label="{who} {bit === 4 ? t('Read') : bit === 2 ? t('Write') : t('Execute')}"
                />
              </td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
    <label>
      {t('As a number')}<input
        bind:value={text}
        class="mono"
        maxlength="4"
        oninput={() => {
          if (/^[0-7]{3,4}$/.test(text)) mode = parseInt(text, 8);
        }}
      />
    </label>
    {#if folder}<label>
        {t('Apply to')}<select bind:value={inside}>
          <option value="">{t('Only the selected items')}</option>
          <option value="all">{t('Everything inside too')}</option>
          <option value="files">{t('Only the files inside')}</option>
          <option value="dirs">{t('This folder and the folders inside')}</option>
        </select>
      </label>{/if}
    <div class="actions">
      <button type="button" onclick={onclose}>{t('Cancel')}</button><button class="main" disabled={!ok}>
        {t('Apply')}
      </button>
    </div>
  </form>
</Modal>

<style>
  table {
    border-spacing: 0 4px;
  }
  th {
    font-weight: 400;
    text-align: left;
    color: var(--soft);
  }
  thead th,
  td {
    text-align: center;
    width: 24%;
  }
</style>
