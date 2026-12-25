<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { basicSetup } from 'codemirror';
  import { LanguageDescription } from '@codemirror/language';
  import { languages } from '@codemirror/language-data';
  import { MergeView } from '@codemirror/merge';
  import { EditorView } from '@codemirror/view';
  import { oneDark } from '@codemirror/theme-one-dark';
  import Modal from './Modal.svelte';
  import { ui } from './app.svelte';
  import { t } from './i18n.svelte';

  interface Side {
    tab: string;
    path: string;
    label: string;
  }
  let { a, b, onclose, onsaved }: { a: Side; b: Side; onclose: () => void; onsaved: () => void } = $props();
  let el: HTMLDivElement, view: MergeView | undefined;
  let note = $state(t('Opening...')),
    dirtyA = $state(false),
    dirtyB = $state(false);
  let crlfA = false,
    crlfB = false;

  const read = async (s: Side) =>
    new TextDecoder().decode(await invoke<ArrayBuffer>('fs_read', { tab: s.tab, path: s.path }));
  async function save(left: boolean) {
    if (!view) return;
    const s = left ? a : b;
    const text = (left ? view.a : view.b).state.sliceDoc();
    note = t('Saving...');
    try {
      await invoke('fs_write', {
        tab: s.tab,
        path: s.path,
        content: (left ? crlfA : crlfB) ? text.replace(/\n/g, '\r\n') : text
      });
      if (left) dirtyA = false;
      else dirtyB = false;
      note = t('Saved.');
      onsaved();
    } catch (e) {
      note = t('Not saved: {0}', String(e));
    }
  }
  async function close() {
    if (
      (dirtyA || dirtyB) &&
      !(await ui.confirm(
        t('Close without saving?'),
        t('Your changes to this file will be lost.'),
        t('Discard changes'),
        true
      ))
    )
      return;
    onclose();
  }
  onMount(() => {
    let gone = false;
    (async () => {
      try {
        const [x, y] = await Promise.all([read(a), read(b)]);
        const name = b.path.split(/[\\/]/).pop() ?? '';
        const syntax = await LanguageDescription.matchFilename(languages, name)
          ?.load()
          .catch(() => null);
        if (gone) return;
        [crlfA, crlfB] = [x.includes('\r\n'), y.includes('\r\n')];
        const setup = (mark: () => void) => [
          basicSetup,
          ...(syntax ? [syntax] : []),
          ...(document.documentElement.dataset.theme === 'light' ? [] : [oneDark]),
          EditorView.updateListener.of(u => {
            if (u.docChanged) mark();
          })
        ];
        view = new MergeView({
          parent: el,
          a: { doc: x, extensions: setup(() => (dirtyA = true)) },
          b: { doc: y, extensions: setup(() => (dirtyB = true)) },
          revertControls: 'a-to-b',
          collapseUnchanged: { margin: 4, minSize: 8 }
        });
        note = view.chunks.length ? t('Differences: {0}', view.chunks.length) : t('Both files are the same.');
      } catch (e) {
        note = String(e);
      }
    })();
    return () => {
      gone = true;
      view?.destroy();
    };
  });
</script>

<Modal title={t('Compare files')} width={1300} onclose={close}>
  <div class="names">
    <span>{a.label}: {a.path}</span><span>{b.label}: {b.path}</span>
  </div>
  <div class="ed" bind:this={el}></div>
  <footer>
    <span>{note}</span>
    <button onclick={() => save(true)} disabled={!dirtyA}>{t('Save the left file')}</button>
    <button onclick={() => save(false)} disabled={!dirtyB}>{t('Save the right file')}</button>
    <button onclick={close}>{t('Close')}</button>
  </footer>
</Modal>

<style>
  .names {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 40px;
    color: var(--dim);
    margin-bottom: 6px;
    overflow-wrap: anywhere;
  }
  .ed {
    height: 66vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    user-select: text;
    font-size: 13px;
  }
  footer {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 14px;
  }
  footer span {
    flex: 1;
    color: var(--dim);
  }
</style>
