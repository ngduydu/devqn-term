<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { basicSetup } from 'codemirror';
  import { LanguageDescription } from '@codemirror/language';
  import { languages } from '@codemirror/language-data';
  import { MergeView } from '@codemirror/merge';
  import { EditorState } from '@codemirror/state';
  import { EditorView } from '@codemirror/view';
  import { oneDark } from '@codemirror/theme-one-dark';
  import Modal from './Modal.svelte';
  import { decode, ui } from './state.svelte';
  import { t } from './i18n.svelte';

  interface Side {
    tab: string;
    path: string;
    label: string;
    /** Another source than the file itself. Such a side cannot be saved. */
    load?: () => Promise<ArrayBuffer>;
  }
  let { a, b, onclose, onsaved }: { a: Side; b: Side; onclose: () => void; onsaved: () => void } = $props();
  let el: HTMLDivElement, view: MergeView | undefined;
  let note = $state(t('Opening...')),
    dirtyA = $state(false),
    dirtyB = $state(false);
  let files: ReturnType<typeof decode>[] = [];

  const read = async (s: Side) =>
    decode(await (s.load?.() ?? invoke<ArrayBuffer>('fs_read', { tab: s.tab, path: s.path })));
  async function save(left: boolean) {
    if (!view) return;
    const s = left ? a : b;
    const text = (left ? view.a : view.b).state.sliceDoc();
    note = t('Saving...');
    try {
      await invoke('fs_write', {
        tab: s.tab,
        path: s.path,
        content: files[left ? 0 : 1].encode(text)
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
        files = await Promise.all([read(a), read(b)]);
        const name = b.path.split(/[\\/]/).pop() ?? '';
        const syntax = await LanguageDescription.matchFilename(languages, name)
          ?.load()
          .catch(() => null);
        if (gone) return;
        const setup = (s: Side, mark: () => void) => [
          EditorState.readOnly.of(!!s.load),
          basicSetup,
          ...(syntax ? [syntax] : []),
          ...(document.documentElement.dataset.theme === 'light' ? [] : [oneDark]),
          EditorView.updateListener.of(u => {
            if (u.docChanged) mark();
          })
        ];
        view = new MergeView({
          parent: el,
          a: { doc: files[0].text, extensions: setup(a, () => (dirtyA = true)) },
          b: { doc: files[1].text, extensions: setup(b, () => (dirtyB = true)) },
          revertControls: a.load ? undefined : 'a-to-b',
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
    {#if !a.load}<button onclick={() => save(true)} disabled={!dirtyA}>{t('Save the left file')}</button>{/if}
    {#if !b.load}<button onclick={() => save(false)} disabled={!dirtyB}>{t('Save the right file')}</button>{/if}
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
