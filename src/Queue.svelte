<script lang="ts">
  import Icon from './Icon.svelte';
  import { app, drag, saveSettings, settings, size } from './state.svelte';
  import { t } from './i18n.svelte';
  import { act, queue, remaining, setup, transfers, unfinished } from './transfers.svelte';
  import type { Transfer } from './types';

  let picked = $state<number | null>(null);
  const rank = { active: 0, asking: 1, failed: 2, stopped: 3, waiting: 4, skipped: 5, done: 6 };
  const all = $derived(transfers());
  const sum = $derived.by(() => {
    const s = { total: 0, done: 0, left: 0, open: 0, failed: 0, finished: 0 };
    for (const x of all) {
      if (unfinished(x)) {
        s.open++;
        s.left += x.size - x.done;
      }
      if (x.state === 'failed') s.failed++;
      if (x.state === 'done' || x.state === 'skipped') s.finished++;
      if (x.state !== 'skipped') {
        s.total += x.size;
        s.done += x.state === 'done' ? x.size : x.done;
      }
    }
    return s;
  });
  // Finished files are listed newest first
  const rows = $derived(
    [...all]
      .sort((a, b) => rank[a.state] - rank[b.state] || (a.state === 'done' ? b.id - a.id : a.id - b.id))
      .slice(0, 300)
  );
  const names: Record<Transfer['state'], () => string> = {
    waiting: () => t('Waiting'),
    asking: () => t('Already exists'),
    active: () => '',
    done: () => t('Done'),
    skipped: () => t('Skipped'),
    stopped: () => t('Stopped'),
    failed: () => t('Failed')
  };
  const place = (id: string) =>
    id ? (app.tabs.find(x => x.id === id)?.node.Name ?? t('Closed tab')) : t('This computer');
  const ids = (...states: Transfer['state'][]) => all.filter(x => states.includes(x.state)).map(x => x.id);
  const percent = (x: Transfer) => (x.state === 'done' ? 100 : x.size ? (x.done / x.size) * 100 : 0);
</script>

<div class="queue" style:height={all.length ? `${settings.queueHeight}px` : undefined}>
  {#if all.length}<div
      class="grip"
      role="separator"
      aria-orientation="horizontal"
      onpointerdown={e => {
        const h = settings.queueHeight;
        drag(e, (_, d) => {
          settings.queueHeight = Math.min(innerHeight * 0.6, Math.max(90, h - d));
          saveSettings();
        });
      }}
    ></div>{/if}
  <div class="bar">
    <strong>{t('Transfers')}</strong>
    <span class="sum">
      {#if sum.open}
        {t('{0} files left', sum.open)} · {size(sum.done)} / {size(sum.total)}
        {#if queue.speed}· {size(queue.speed)}/s · {remaining(sum.left)}{/if}
      {:else if queue.reading}{t('Reading folders...')}
      {:else if all.length}{sum.failed ? t('{0} failed', sum.failed) : t('Everything is done.')}
      {:else}{t('Drag files to the other side to copy them.')}{/if}
    </span>
    <label title={t('Files at the same time')}>
      <Icon name="multi" size={13} /><select
        bind:value={settings.transferMax}
        onchange={() => {
          setup();
          saveSettings();
        }}
      >
        {#each [1, 2, 3, 4, 6, 8, 10] as n}<option value={n}>{n}</option>{/each}
      </select>
    </label>
    <label title={t('Speed limit')}>
      <select
        bind:value={settings.transferLimit}
        onchange={() => {
          setup();
          saveSettings();
        }}
      >
        <option value={0}>{t('No speed limit')}</option>
        {#each [100, 500, 1024, 2048, 5120, 10240, 51200] as n}<option value={n}>{size(n * 1024)}/s</option>{/each}
      </select>
    </label>
    {#if sum.open || queue.paused}<button class="flat" onclick={() => act(queue.paused ? 'resume' : 'pause')}>
        <Icon name={queue.paused ? 'run' : 'pause'} />{queue.paused ? t('Continue') : t('Pause')}
      </button>{/if}
    {#if sum.failed}<button class="flat" onclick={() => act('start', ids('failed'))}>
        <Icon name="refresh" />{t('Try the failed ones again')}
      </button>{/if}
    {#if sum.finished}<button class="flat" onclick={() => act('remove', ids('done', 'skipped'))}>
        {t('Clear finished')}
      </button>{/if}
  </div>
  {#if all.length}
    <div class="list">
      {#each rows as x (x.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div
          class={['row', x.state, { open: picked === x.id }]}
          onclick={() => (picked = picked === x.id ? null : x.id)}
        >
          <Icon
            name={x.from && x.to ? 'right' : x.to ? 'upload' : 'download'}
            size={13}
            color={x.state === 'failed' ? 'var(--red)' : 'var(--dim)'}
          />
          <span class="n" title="{x.source}\n→ {x.target}">{x.name}</span>
          <span class="to">→ {place(x.to)}: {x.target}</span>
          <span class="p"><i style:width="{percent(x)}%"></i></span>
          <span class="z">
            {x.state === 'active' || (x.done && x.state !== 'done') ? `${size(x.done)} / ` : ''}{size(x.size)}
          </span>
          <span class="st">{x.state === 'active' ? `${Math.floor(percent(x))}%` : names[x.state]()}</span>
          <button
            class="flat"
            title={x.state === 'active' || x.state === 'waiting' ? t('Stop') : t('Start')}
            style:visibility={x.state === 'done' || x.state === 'asking' ? 'hidden' : 'visible'}
            onclick={e => {
              e.stopPropagation();
              act(x.state === 'active' || x.state === 'waiting' ? 'stop' : 'start', [x.id]);
            }}
          >
            <Icon name={x.state === 'active' || x.state === 'waiting' ? 'pause' : 'run'} size={12} />
          </button>
          <button
            class="flat"
            title={t('Remove from the list')}
            onclick={e => {
              e.stopPropagation();
              act('remove', [x.id]);
            }}
          >
            <Icon name="close" size={12} />
          </button>
          {#if x.error}<p>{x.error}</p>{/if}
        </div>
      {/each}
      {#if all.length > rows.length}<p class="more">{t('and {0} more', all.length - rows.length)}</p>{/if}
    </div>
  {/if}
</div>

<style>
  .queue {
    display: flex;
    flex-direction: column;
    flex: none;
    background: var(--side);
    border-top: 1px solid var(--line);
    position: relative;
  }
  .grip {
    position: absolute;
    top: -4px;
    left: 0;
    right: 0;
    height: 7px;
    cursor: row-resize;
    touch-action: none;
    z-index: 2;
  }
  .grip:hover {
    background: var(--deep);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 3px 6px 3px 12px;
    background: var(--bar);
  }
  strong {
    font-weight: 600;
  }
  .sum {
    flex: 1;
    color: var(--dim);
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  label {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--dim);
  }
  select {
    padding: 2px 24px 2px 8px;
    width: auto;
    font-size: 12.5px;
  }
  .list {
    flex: 1;
    overflow: auto;
  }
  .row {
    display: grid;
    grid-template-columns: 15px minmax(80px, 1fr) minmax(80px, 1.4fr) 110px 140px 92px 24px 24px;
    align-items: center;
    gap: 0 8px;
    padding: 1px 6px 1px 12px;
    font-size: 12.5px;
  }
  .row:hover {
    background: var(--bar);
  }
  .row .flat {
    padding: 4px;
    justify-content: center;
  }
  .n,
  .to {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .open .n,
  .open .to {
    white-space: normal;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .to,
  .z,
  .st {
    color: var(--dim);
  }
  .z {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .p {
    height: 6px;
    border-radius: 3px;
    background: var(--raise);
    overflow: hidden;
  }
  .p i {
    display: block;
    height: 100%;
    background: var(--teal);
  }
  .done .p i {
    background: var(--deep);
  }
  .failed .st {
    color: var(--red);
  }
  .asking .st {
    color: var(--apricot);
  }
  .row p {
    grid-column: 2 / -1;
    margin: 0 0 3px;
    color: var(--red);
    user-select: text;
    overflow-wrap: anywhere;
  }
  .more {
    color: var(--dim);
    margin: 4px 36px;
  }
</style>
