<script lang="ts">
  import Modal from './Modal.svelte';
  import { size, when } from './state.svelte';
  import { t } from './i18n.svelte';
  import { act, resolve, transfers } from './transfers.svelte';
  import type { Rule } from './types';

  const asking = $derived(transfers().filter(x => x.state === 'asking'));
  const x = $derived(asking[0]);
  const others = $derived(asking.length - 1);
  let every = $state(false),
    sent = $state(0);

  async function answer(rule: Rule) {
    if (!x || sent === x.id) return;
    sent = x.id;
    await resolve(every ? asking.map(y => y.id) : [x.id], rule);
  }
  function stop() {
    act(
      'stop',
      asking.map(y => y.id)
    );
  }
</script>

{#if x?.old}
  <Modal title={t('"{0}" already exists', x.name)} width={560} onclose={stop}>
    <table>
      <tbody>
        <tr>
          <th>{t('New file')}</th>
          <td class="path">{x.source}</td>
          <td class={{ big: x.size > x.old.size }}>{size(x.size)}</td>
          <td class={{ big: x.modified > x.old.modified }}>{when(x.modified)}</td>
        </tr>
        <tr>
          <th>{t('Existing file')}</th>
          <td class="path">{x.target}</td>
          <td class={{ big: x.size < x.old.size }}>{size(x.old.size)}</td>
          <td class={{ big: x.modified < x.old.modified }}>{when(x.old.modified)}</td>
        </tr>
      </tbody>
    </table>
    {#if others}<label>
        <input type="checkbox" bind:checked={every} />
        {t('Do the same for the rest ({0})', others)}
      </label>{/if}
    <div class="actions">
      <button onclick={() => answer('skip')}>{t('Skip')}</button>
      <button onclick={() => answer('rename')}>{t('Keep both')}</button>
      {#if every || x.size > x.old.size}<button
          onclick={() => answer('resume')}
          title={t('Adds only the missing end of the file')}
        >
          {t('Resume')}
        </button>{/if}
      <button onclick={() => answer('newer')}>{t('Replace if newer')}</button>
      <button class="main" onclick={() => answer('replace')}>{t('Replace')}</button>
    </div>
  </Modal>
{/if}

<style>
  table {
    width: 100%;
    border-spacing: 0 6px;
  }
  th {
    font-weight: 400;
    color: var(--dim);
    text-align: left;
    white-space: nowrap;
    padding-right: 12px;
  }
  td {
    white-space: nowrap;
    padding-left: 12px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .path {
    white-space: normal;
    overflow-wrap: anywhere;
    text-align: left;
    padding-left: 0;
    width: 100%;
  }
  .big {
    font-weight: 600;
  }
  label {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 10px;
  }
  .actions {
    flex-wrap: wrap;
  }
</style>
