<script lang="ts">
  import Self from './Tree.svelte';
  import Icon from './Icon.svelte';
  import { app, openTab, save, type Node } from './lib.svelte';
  let { list, depth = 0, over, onmenu, ongrab }: { list: Node[]; depth?: number; over: string; onmenu: (e: MouseEvent, n: Node) => void; ongrab: (e: PointerEvent, n: Node) => void } = $props();
  const act = (n: Node) => { if (n.Kind === 'Folder') { n.IsExpanded = !n.IsExpanded; save(); } else openTab(n); };
</script>
{#each list as n (n.Id)}
  <div class="item" class:sel={app.selected?.Id === n.Id} class:over={over === n.Id} data-node={n.Id} style:padding-left="{8 + depth * 15}px" role="treeitem" tabindex="0" aria-selected={app.selected?.Id === n.Id}
    title={n.Kind === 'Folder' ? n.Name : `${n.User ? n.User + '@' : ''}${n.Host}:${n.Port}${n.Note ? '\n' + n.Note : ''}`}
    onclick={() => { app.selected = n; if (n.Kind === 'Folder') act(n); }} ondblclick={() => n.Kind !== 'Folder' && act(n)}
    onfocus={() => app.selected = n} oncontextmenu={e => { app.selected = n; onmenu(e, n); }} onpointerdown={e => ongrab(e, n)}
    onkeydown={e => { if (e.key === 'Enter') { e.preventDefault(); act(n); } }}>
    {#if n.Kind === 'Folder'}<span class="chev" class:down={n.IsExpanded}><Icon name="chevron" size={12} /></span><Icon name={n.IsExpanded ? 'open' : 'folder'} color="var(--apricot)" />
    {:else}<span class="chev"></span><Icon name={n.Kind === 'Rdp' ? 'rdp' : 'ssh'} color={n.Kind === 'Rdp' ? 'var(--blue)' : 'var(--teal)'} />{/if}
    <span class="name">{n.Name}</span>
  </div>
  {#if n.Kind === 'Folder' && n.IsExpanded}<Self list={n.Children} depth={depth + 1} {over} {onmenu} {ongrab} />{/if}
{/each}
<style>
  .item { display: flex; align-items: center; gap: 7px; padding: 4px 8px; border-radius: 6px; }
  .item:hover { background: #222d32; } .sel, .sel:hover { background: var(--raise); }
  .over { box-shadow: inset 0 0 0 2px var(--teal); }
  .item:focus-visible { outline-offset: -2px; }
  .chev { width: 12px; display: grid; color: var(--dim); } .down { transform: rotate(90deg); }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
