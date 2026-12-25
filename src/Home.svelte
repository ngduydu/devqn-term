<script lang="ts">
  import Icon from './Icon.svelte';
  import KindIcon from './KindIcon.svelte';
  import { address, app, byId, openTab, settings } from './state.svelte';
  import { t } from './i18n.svelte';
  import { colors } from './types';

  let {
    oncreate,
    onshell,
    onimport,
    onsearch
  }: { oncreate: () => void; onshell: () => void; onimport: () => void; onsearch: () => void } = $props();
  const recent = $derived(settings.recent.map(byId).filter(n => n !== null));
</script>

<div class="home">
  <div class="in">
    <div class="big">
      <button class="main" onclick={oncreate}><Icon name="plus" size={18} /> {t('New session')}</button>
      <button onclick={onshell}><Icon name="ssh" size={18} /> {t('Terminal on this computer')}</button>
      <button onclick={onsearch}>
        <Icon name="search" size={18} />
        {t('Search everything')} <kbd>Ctrl+Shift+P</kbd>
      </button>
      {#if !app.sessions.length}<button onclick={onimport}>
          <Icon name="import" size={18} />
          {t('Import sessions')}
        </button>{/if}
    </div>
    {#if recent.length}
      <h2>{t('Used recently')}</h2>
      <div class="list">
        {#each recent as n (n.Id)}
          <button class="flat" onclick={() => openTab(n)} style:--mark={colors[n.Opt.color] ?? 'transparent'}>
            <KindIcon kind={n.Kind} size={16} /><span><b>{n.Name}</b><small>{address(n)}</small></span>
          </button>
        {/each}
      </div>
    {:else if app.sessions.length}<p>{t('Double-click a session on the left to connect.')}</p>{/if}
  </div>
</div>

<style>
  .home {
    height: 100%;
    overflow: auto;
    display: grid;
    padding: 24px;
    container-type: inline-size;
  }
  .in {
    margin: auto;
    width: min(720px, 100%);
  }
  .big {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  .big button {
    padding: 11px 18px;
  }
  kbd {
    font: inherit;
    font-size: 12px;
    color: var(--dim);
  }
  h2 {
    font-size: 14px;
    font-weight: 600;
    margin: 28px 0 8px;
  }
  .list {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
    gap: 6px;
  }
  .list button {
    background: var(--side);
    border-left: 3px solid var(--mark);
    padding: 8px 12px;
    text-align: left;
    gap: 11px;
  }
  span {
    display: grid;
    min-width: 0;
  }
  b {
    font-weight: 500;
  }
  b,
  small {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  small,
  p {
    color: var(--dim);
  }
  p {
    margin-top: 24px;
  }
</style>
