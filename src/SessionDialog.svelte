<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { open } from '@tauri-apps/plugin-dialog';
  import Modal from './Modal.svelte';
  import { focused, ui, type Node } from './lib.svelte';
  let { node, isNew, onclose, onsave }: { node: Node; isNew: boolean; onclose: () => void; onsave: (n: Node) => void } = $props();
  // svelte-ignore state_referenced_locally
  let n = $state({ ...$state.snapshot(node), Children: [] } as Node);
  let password = $state(''), saved = $state(false), forget = $state(false), error = $state('');
  // svelte-ignore state_referenced_locally
  if (!isNew) invoke<boolean>('has_password', { id: node.Id }).then(v => saved = v);
  function kind(k: 'Ssh' | 'Rdp') { if (n.Port === (k === 'Ssh' ? 3389 : 22)) n.Port = k === 'Ssh' ? 22 : 3389; n.Kind = k; }
  async function submit(e: Event) {
    e.preventDefault();
    n.Host = n.Host.trim(); n.User = n.User.trim(); n.Name = n.Name.trim() || n.Host; n.Port = Number(n.Port);
    if (!n.Host) { error = 'Chưa nhập host.'; return; }
    if (!Number.isInteger(n.Port) || n.Port < 1 || n.Port > 65535) { error = 'Port phải là số từ 1 đến 65535.'; return; }
    if (n.Kind === 'Rdp') n.KeyPath = '';
    try {
      if (password) await invoke('set_password', { id: n.Id, password });
      else if (forget) await invoke('delete_password', { id: n.Id });
    } catch (x) { await ui.alert('Mật khẩu chưa được lưu', `${x}\n\nPhiên vẫn được lưu, app sẽ hỏi mật khẩu khi kết nối.`); }
    onsave($state.snapshot(n) as Node);
  }
  async function browse() { const f = await open({ title: 'Chọn private key', multiple: false }); if (f) n.KeyPath = f; }
</script>
<Modal title={isNew ? 'Phiên mới' : 'Sửa phiên'} width={500} {onclose}>
  <form onsubmit={submit}>
    <div class="kinds"><label><input type="radio" checked={n.Kind === 'Ssh'} onchange={() => kind('Ssh')} /> SSH (Linux)</label><label><input type="radio" checked={n.Kind === 'Rdp'} onchange={() => kind('Rdp')} /> RDP (Windows)</label></div>
    <div class="row"><label>Host hoặc IP<input bind:value={n.Host} {@attach focused} spellcheck="false" /></label><label class="port">Port<input bind:value={n.Port} inputmode="numeric" /></label></div>
    <label>Tên hiển thị<input bind:value={n.Name} placeholder="Để trống thì lấy theo host" /></label>
    <label>User<input bind:value={n.User} spellcheck="false" placeholder={n.Kind === 'Rdp' ? 'Administrator hoặc DOMAIN\\user' : 'root'} /></label>
    <label>{n.Kind === 'Ssh' ? 'Mật khẩu hoặc passphrase' : 'Mật khẩu'}<input type="password" bind:value={password} autocomplete="new-password" placeholder={saved ? 'Đã lưu. Để trống nếu không đổi' : 'Để trống thì hỏi khi kết nối'} /></label>
    {#if saved && !password}<label class="check"><input type="checkbox" bind:checked={forget} /> Xóa mật khẩu đã lưu</label>{/if}
    {#if n.Kind === 'Ssh'}<label>File private key<span class="pick"><input bind:value={n.KeyPath} placeholder="Không bắt buộc" spellcheck="false" /><button type="button" onclick={browse}>Chọn</button></span></label>{/if}
    <label>Ghi chú<input bind:value={n.Note} /></label>
    {#if error}<p role="alert">{error}</p>{/if}
    <footer><button type="button" onclick={onclose}>Hủy</button><button class="main">Lưu</button></footer>
  </form>
</Modal>
<style>
  form { display: grid; gap: 12px; }
  label { display: grid; gap: 4px; color: #c5d2d6; }
  .kinds { display: flex; gap: 20px; } .kinds label, .check { display: flex; align-items: center; gap: 8px; }
  .row { display: grid; grid-template-columns: 1fr 100px; gap: 10px; }
  .pick { display: flex; gap: 8px; }
  p { color: var(--red); margin: 0; }
  footer { display: flex; justify-content: end; gap: 8px; margin-top: 6px; }
</style>
