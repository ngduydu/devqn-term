<script lang="ts">
  import type { Snippet } from 'svelte';
  let { title, width = 440, onclose, children }: { title: string; width?: number; onclose: () => void; children: Snippet } = $props();
  let box: HTMLDialogElement;
  $effect(() => { box.showModal(); });
</script>
<dialog bind:this={box} style:width="min({width}px, 94vw)" oncancel={e => { e.preventDefault(); onclose(); }} onkeydown={e => e.stopPropagation()}>
  <h2>{title}</h2>
  {@render children()}
</dialog>
<style>
  dialog { background: var(--bar); color: var(--ink); border: 1px solid var(--line); border-radius: 12px; padding: 20px 22px; box-shadow: 0 18px 60px #000a; max-height: 92vh; }
  dialog::backdrop { background: #0009; }
  h2 { font-size: 16px; font-weight: 600; margin: 0 0 12px; text-wrap: balance; }
</style>
