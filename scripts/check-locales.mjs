// Lists strings that a language file lacks, or no longer needs. Run: npm run locales
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const files = dir =>
  readdirSync(dir, { withFileTypes: true }).flatMap(f =>
    f.isDirectory() ? files(join(dir, f.name)) : join(dir, f.name)
  );
const used = new Set();
const unquote = s => s.replace(/\\(n|.)/gs, (_, c) => (c === 'n' ? '\n' : c));

for (const f of files('src').filter(f => /\.(svelte|ts)$/.test(f)))
  for (const m of readFileSync(f, 'utf8').matchAll(/\bt\(\s*(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)")/g))
    used.add(unquote(m[1] ?? m[2]));
for (const f of files('src-tauri/src').filter(f => f.endsWith('.rs')))
  for (const m of readFileSync(f, 'utf8').matchAll(/\bt!\(\s*"((?:[^"\\]|\\.)*)"/g)) used.add(unquote(m[1]));
// Strings passed to t() through a variable
for (const s of [
  'Network',
  'File servers',
  'Download in a browser, or with curl and wget',
  'For FTP programs. Any user name works',
  'For routers, switches and network boot',
  'SSH key',
  'Wake on LAN',
  'Waiting',
  'Running',
  'Done',
  'Failed',
  'Local',
  'Serial',
  'Default shell',
  'Into the server',
  'Out of the server',
  'SOCKS5 proxy',
  'Reach a service behind the server from this computer, such as a database.',
  'Let the server reach a service of this computer.',
  'Let a browser or other program go out through the server.'
])
  used.add(s);

let bad = false;
for (const f of files('src/locales')) {
  const table = JSON.parse(readFileSync(f, 'utf8'));
  const missing = [...used].filter(k => !(k in table));
  const extra = Object.keys(table).filter(k => k !== '_language' && !used.has(k));
  const args = s =>
    [...s.matchAll(/\{\d+\}/g)]
      .map(m => m[0])
      .sort()
      .join();
  const wrong = Object.entries(table)
    .filter(([k, v]) => args(k) !== args(v))
    .map(([k]) => k);
  for (const [name, list] of [
    ['missing', missing],
    ['unused', extra],
    ['placeholders differ', wrong]
  ])
    if (list.length) {
      bad = true;
      console.log(`${f}: ${name}\n${list.map(k => '  ' + JSON.stringify(k)).join('\n')}`);
    }
}
if (bad) process.exitCode = 1;
else console.log(`${used.size} strings, every language is complete.`);
