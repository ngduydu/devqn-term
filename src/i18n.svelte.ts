import { invoke } from '@tauri-apps/api/core';

type Table = Record<string, string>;
/** Every file in `locales` is a language. English is the source text, so it needs no file. */
const files = import.meta.glob<Table>('./locales/*.json', { eager: true, import: 'default' });
const tables: Record<string, Table> = Object.fromEntries(
  Object.entries(files).map(([path, table]) => [path.match(/([^/]+)\.json$/)![1], table])
);

export const languages = [
  { code: 'en', name: 'English' },
  ...Object.entries(tables).map(([code, t]) => ({ code, name: t._language ?? code }))
];
const current = $state({ code: 'en' });

export function detect() {
  for (const l of navigator.languages) {
    const code = l.split('-')[0];
    if (code === 'en' || tables[code]) return code;
  }
  return 'en';
}

/** Switches the interface and the messages that come from Rust. */
export function setLanguage(code: string) {
  current.code = code;
  document.documentElement.lang = code;
  return invoke('set_language', { table: tables[code] ?? {} });
}

/** Translates `text` and fills in `{0}`, `{1}`... */
export function t(text: string, ...args: (string | number)[]) {
  return (tables[current.code]?.[text] ?? text).replace(/\{(\d+)\}/g, (all, i) => String(args[i] ?? all));
}
