<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import { asOverlay } from './state.svelte';
  let {
    title,
    width = 440,
    onclose,
    children
  }: { title: string; width?: number; onclose: () => void; children: Snippet } = $props();
  let box: HTMLDialogElement;
  $effect(() => {
    box.showModal();
  });
  onMount(asOverlay);
  // The keyboard goes back to where it was, for example to the file list
  const before = document.activeElement;
  onMount(() => () => {
    if (before instanceof HTMLElement && before.isConnected) before.focus();
  });
</script>

<dialog
  bind:this={box}
  style:width="min({width}px, 94vw)"
  oncancel={e => {
    e.preventDefault();
    onclose();
  }}
  onkeydown={e => e.stopPropagation()}
>
  <h2>{title}</h2>
  {@render children()}
</dialog>

<style>
  dialog {
    background: var(--bar);
    color: var(--ink);
    border: 1px solid var(--line);
    border-radius: 12px;
    padding: 20px 22px;
    box-shadow: 0 18px 60px #0008;
    max-height: 92vh;
    overflow: auto;
  }
  dialog::backdrop {
    background: var(--shade);
  }
  h2 {
    font-size: 16px;
    font-weight: 600;
    margin: 0 0 12px;
    text-wrap: balance;
    overflow-wrap: anywhere;
  }
</style>
