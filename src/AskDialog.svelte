<script lang="ts">
  import Modal from './Modal.svelte';
  import { asks, focused, type Ask } from './lib.svelte';
  let { ask }: { ask: Ask } = $props();
  // svelte-ignore state_referenced_locally
  let text = $state(ask.value ?? '');
  let save = $state(false);
  // Giữ lại câu hỏi trước khi gỡ: gỡ xong thì `ask` trỏ sang câu khác hoặc rỗng
  const end = (r: { text: string; save: boolean } | null) => { const a = ask, i = asks.indexOf(a); if (i >= 0) asks.splice(i, 1); a.done(r); };
  const input = $derived(ask.kind === 'text' || ask.kind === 'password');
</script>
<Modal title={ask.title} onclose={() => end(null)}>
  <form onsubmit={e => { e.preventDefault(); end({ text, save }); }}>
    {#if ask.text}<p>{ask.text}</p>{/if}
    {#if input}<input type={ask.kind === 'password' ? 'password' : 'text'} bind:value={text} {@attach focused} aria-label={ask.title} autocomplete="off" />{/if}
    {#if ask.save}<label><input type="checkbox" bind:checked={save} /> Lưu vào kho mật khẩu của máy này</label>{/if}
    <footer>
      {#if ask.kind === 'danger'}
        <button type="button" {@attach focused} onclick={() => end(null)}>Hủy</button><button class="danger">{ask.ok ?? 'Vẫn tiếp tục'}</button>
      {:else if ask.kind === 'alert'}<button class="main" {@attach focused}>Đóng</button>
      {:else}
        <button type="button" onclick={() => end(null)}>Hủy</button>
        {#if input}<button class="main">Tiếp tục</button>{:else}<button class="main" {@attach focused}>{ask.ok ?? 'Tin và kết nối'}</button>{/if}
      {/if}
    </footer>
  </form>
</Modal>
<style>
  p { white-space: pre-wrap; overflow-wrap: anywhere; color: #c5d2d6; margin: 0 0 14px; user-select: text; max-height: 50vh; overflow: auto; }
  label { display: flex; gap: 8px; align-items: center; margin-top: 12px; }
  footer { display: flex; justify-content: end; gap: 8px; margin-top: 20px; }
</style>
