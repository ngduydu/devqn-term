<script lang="ts">
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { basicSetup } from 'codemirror';
  import { LanguageDescription } from '@codemirror/language';
  import { languages } from '@codemirror/language-data';
  import { Compartment, EditorState } from '@codemirror/state';
  import { EditorView, keymap } from '@codemirror/view';
  import { oneDark } from '@codemirror/theme-one-dark';
  import Modal from './Modal.svelte';
  import { ui } from './app.svelte';
  import { t } from './i18n.svelte';
  let {
    tab,
    path,
    text,
    onclose,
    onsaved
  }: { tab: string; path: string; text: string; onclose: () => void; onsaved: () => void } = $props();
  let el: HTMLDivElement,
    view: EditorView,
    dirty = $state(false),
    busy = $state(false),
    note = $state('');
  // Keep the line endings of the original file
  // svelte-ignore state_referenced_locally
  const crlf = text.includes('\r\n');
  async function save() {
    if (busy) return;
    busy = true;
    note = t('Saving...');
    const doc = view.state.doc;
    try {
      await invoke('fs_write', { tab, path, content: view.state.sliceDoc().replace(/\n/g, crlf ? '\r\n' : '\n') });
      dirty = !doc.eq(view.state.doc);
      note = t('Saved.');
      onsaved();
    } catch (e) {
      note = t('Not saved: {0}', String(e));
    } finally {
      busy = false;
    }
  }
  async function close() {
    if (
      dirty &&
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
  const syntax = new Compartment();
  onMount(() => {
    view = new EditorView({
      parent: el,
      state: EditorState.create({
        doc: text,
        extensions: [
          keymap.of([
            {
              key: 'Mod-s',
              preventDefault: true,
              run: () => {
                save();
                return true;
              }
            }
          ]),
          basicSetup,
          syntax.of([]),
          ...(document.documentElement.dataset.theme === 'light' ? [] : [oneDark]),
          EditorView.updateListener.of(u => {
            if (u.docChanged) {
              dirty = true;
              note = '';
            }
          })
        ]
      })
    });
    view.focus();
    const name = path.split(/[\\/]/).pop() ?? '';
    LanguageDescription.matchFilename(languages, name)
      ?.load()
      .then(x => view.dispatch({ effects: syntax.reconfigure(x) }))
      .catch(() => {});
    return () => view.destroy();
  });
</script>

<Modal title={path} width={1000} onclose={close}>
  <div class="ed" bind:this={el}></div>
  <footer>
    <span>{note || (dirty ? t('Not saved yet') : '')}</span><button onclick={close}>{t('Close')}</button><button
      class="main"
      onclick={save}
      disabled={busy || !dirty}
    >
      {tab ? t('Save to server') : t('Save')}
    </button>
  </footer>
</Modal>

<style>
  .ed {
    height: 64vh;
    border: 1px solid var(--line);
    border-radius: 6px;
    overflow: hidden;
    user-select: text;
  }
  .ed :global(.cm-editor) {
    height: 100%;
    font-size: 13.5px;
  }
  footer {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 14px;
  }
  span {
    flex: 1;
    color: var(--dim);
  }
</style>
