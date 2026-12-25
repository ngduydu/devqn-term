<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import KindIcon from './KindIcon.svelte';
  import { address, app, asOverlay, focused, fold, isSession, openTab, show, walk } from './state.svelte';
  import { t } from './i18n.svelte';
  import type { Kind } from './types';

  export interface Action {
    name: string;
    icon: string;
    run: () => void;
    hint?: string;
  }
  let { actions, onclose }: { actions: Action[]; onclose: () => void } = $props();
  onMount(asOverlay);
  let query = $state(''),
    index = $state(0);
  interface Item {
    name: string;
    detail: string;
    icon?: string;
    kind?: Kind;
    run: () => void;
  }

  const items = $derived<Item[]>([
    ...app.tabs.map(x => ({
      name: x.title ?? x.node.Name,
      detail: t('Open tab'),
      kind: x.node.Kind,
      run: () => show(x.id)
    })),
    ...[...walk(app.sessions)].filter(isSession).map(n => ({
      name: n.Name,
      detail: address(n) + (n.Note ? '  ' + n.Note : ''),
      kind: n.Kind,
      run: () => void openTab(n)
    })),
    ...actions.map(a => ({ name: a.name, detail: a.hint ?? '', icon: a.icon, run: a.run }))
  ]);
  /** Every word has to appear; earlier and shorter matches come first. */
  const found = $derived.by(() => {
    const words = fold(query).split(/\s+/).filter(Boolean);
    if (!words.length) return items.slice(0, 60);
    return items
      .map(item => {
        const name = fold(item.name),
          all = name + ' ' + fold(item.detail);
        return {
          item,
          score: words.every(w => all.includes(w))
            ? words.reduce(
                (s, w) => s + (name.startsWith(w) ? 0 : name.includes(w) ? 10 + name.indexOf(w) : 200),
                name.length / 100
              )
            : -1
        };
      })
      .filter(x => x.score >= 0)
      .sort((a, b) => a.score - b.score)
      .slice(0, 60)
      .map(x => x.item);
  });
  function pick(item?: Item) {
    if (item) {
      onclose();
      item.run();
    }
  }
  function key(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key === 'ArrowDown') index = Math.min(found.length - 1, index + 1);
    else if (e.key === 'ArrowUp') index = Math.max(0, index - 1);
    else if (e.key === 'Enter') pick(found[index]);
    else if (e.key === 'Escape') onclose();
    else return;
    e.preventDefault();
  }
</script>

<div class="palette" role="presentation" onclick={e => e.target === e.currentTarget && onclose()}>
  <div class="box" role="dialog" aria-label={t('Command palette')}>
    <input
      bind:value={query}
      {@attach focused}
      oninput={() => (index = 0)}
      onkeydown={key}
      placeholder={t('Search sessions, tabs and commands')}
      spellcheck="false"
    />
    <div class="list" role="listbox">
      {#each found as item, i}
        <div
          class={['row', { on: i === index }]}
          role="option"
          tabindex="-1"
          aria-selected={i === index}
          onclick={() => pick(item)}
          onkeydown={() => {}}
          {@attach i === index && (el => el.scrollIntoView({ block: 'nearest' }))}
        >
          {#if item.kind}<KindIcon kind={item.kind} />{:else}<Icon name={item.icon!} color="var(--dim)" />{/if}<span>
            {item.name}
          </span><small>{item.detail}</small>
        </div>
      {:else}<p>{t('Nothing found.')}</p>{/each}
    </div>
  </div>
</div>

<style>
  .palette {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: var(--shade);
    display: grid;
    justify-items: center;
    align-items: start;
    padding-top: 10vh;
  }
  .box {
    width: min(620px, 92vw);
    background: var(--bar);
    border: 1px solid var(--line);
    border-radius: 12px;
    overflow: hidden;
    box-shadow: 0 18px 60px #0008;
  }
  input {
    border: 0;
    border-bottom: 1px solid var(--line);
    border-radius: 0;
    padding: 13px 16px;
    font-size: 15px;
    background: none;
  }
  input:focus-visible {
    outline: none;
  }
  .list {
    max-height: 55vh;
    overflow: auto;
    padding: 6px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 10px;
    border-radius: 7px;
  }
  .row:hover {
    background: var(--side);
  }
  .on,
  .on:hover {
    background: var(--pick);
  }
  span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  small {
    margin-left: auto;
    color: var(--dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 50%;
  }
  p {
    color: var(--dim);
    padding: 8px 10px;
    margin: 0;
  }
</style>
