<script lang="ts">
  import Modal from './Modal.svelte';
  import { asks, focused, type Answer, type Ask } from './state.svelte';
  import { t } from './i18n.svelte';

  let { ask }: { ask: Ask } = $props();
  // svelte-ignore state_referenced_locally
  let text = $state(ask.value ?? '');
  let save = $state(false);
  const input = $derived(ask.kind === 'text' || ask.kind === 'password');

  function end(r: Answer | null) {
    const a = ask; // removing it from the list makes `ask` point at the next one
    const i = asks.indexOf(a);
    if (i >= 0) asks.splice(i, 1);
    a.done(r);
  }
</script>

<Modal title={ask.title} onclose={() => end(null)}>
  <form
    onsubmit={e => {
      e.preventDefault();
      end({ text, save });
    }}
  >
    {#if ask.text}<p>{ask.text}</p>{/if}
    {#if input}<input
        type={ask.kind === 'password' ? 'password' : 'text'}
        bind:value={text}
        {@attach focused}
        aria-label={ask.title}
        autocomplete="off"
      />{/if}
    {#if ask.save}<label><input type="checkbox" bind:checked={save} /> {t('Save in the system keychain')}</label>{/if}
    <div class="actions">
      {#if ask.kind === 'danger'}
        <button type="button" {@attach focused} onclick={() => end(null)}>{t('Cancel')}</button>
        <button class="danger">{ask.ok ?? t('Continue anyway')}</button>
      {:else if ask.kind === 'alert'}
        <button class="main" {@attach focused}>{t('Close')}</button>
      {:else}
        <button type="button" onclick={() => end(null)}>{t('Cancel')}</button>
        {#if input}<button class="main">{t('Continue')}</button>{:else}<button class="main" {@attach focused}>
            {ask.ok ?? t('Trust and connect')}
          </button>{/if}
      {/if}
    </div>
  </form>
</Modal>

<style>
  p {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--soft);
    margin: 0 0 14px;
    user-select: text;
    max-height: 50vh;
    overflow: auto;
  }
  label {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 12px;
  }
</style>
