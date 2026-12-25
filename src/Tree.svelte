<script lang="ts">
  import Self from './Tree.svelte';
  import Icon from './Icon.svelte';
  import KindIcon from './KindIcon.svelte';
  import { address, app, openTab, pickOne, pickTo, save } from './state.svelte';
  import { colors, type Node } from './types';

  let {
    list,
    depth = 0,
    over,
    onmenu,
    ongrab
  }: {
    list: Node[];
    depth?: number;
    over: string;
    onmenu: (e: MouseEvent, n: Node) => void;
    ongrab: (e: PointerEvent, n: Node) => void;
  } = $props();

  function activate(n: Node) {
    if (n.Kind !== 'Folder') return void openTab(n);
    n.IsExpanded = !n.IsExpanded;
    save();
  }
</script>

{#each list as n (n.Id)}
  <div
    class={['item', { sel: app.picked.includes(n.Id), over: over === n.Id }]}
    data-node={n.Id}
    style:padding-left="{8 + depth * 15}px"
    role="treeitem"
    tabindex="0"
    aria-selected={app.picked.includes(n.Id)}
    title={n.Kind === 'Folder' ? n.Name : address(n) + (n.Note ? '\n' + n.Note : '')}
    onclick={e => {
      if (e.shiftKey) return pickTo(n.Id);
      if (e.ctrlKey || e.metaKey) {
        app.selected = n.Id;
        app.picked = app.picked.includes(n.Id) ? app.picked.filter(x => x !== n.Id) : [...app.picked, n.Id];
        return;
      }
      pickOne(n.Id);
      if (n.Kind === 'Folder') activate(n);
    }}
    ondblclick={e => n.Kind !== 'Folder' && !e.ctrlKey && !e.shiftKey && !e.metaKey && activate(n)}
    oncontextmenu={e => {
      if (!app.picked.includes(n.Id)) pickOne(n.Id);
      onmenu(e, n);
    }}
    onpointerdown={e => ongrab(e, n)}
    onkeydown={e => {
      if (e.key === 'Enter') {
        e.preventDefault();
        activate(n);
      }
    }}
  >
    <span class={['chev', { down: n.IsExpanded }]}>
      {#if n.Kind === 'Folder'}<Icon name="chevron" size={12} />{/if}
    </span>
    <KindIcon kind={n.Kind} />
    <span class="name">{n.Name}</span>
    {#if n.Opt.color}<i style:background={colors[n.Opt.color]}></i>{/if}
  </div>
  {#if n.Kind === 'Folder' && n.IsExpanded}<Self list={n.Children} depth={depth + 1} {over} {onmenu} {ongrab} />{/if}
{/each}

<style>
  .item {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 4px 8px;
    border-radius: 6px;
  }
  .item:hover {
    background: var(--bar);
  }
  .sel,
  .sel:hover {
    background: var(--raise);
  }
  .over {
    box-shadow: inset 0 0 0 2px var(--teal);
  }
  .item:focus-visible {
    outline-offset: -2px;
  }
  .chev {
    width: 12px;
    display: grid;
    color: var(--dim);
  }
  .down {
    transform: rotate(90deg);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    margin-left: auto;
    flex: none;
  }
</style>
