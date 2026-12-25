import type { IDecoration, Terminal } from '@xterm/xterm';

// Later rules win over earlier ones only where nothing was matched yet
const rules: [RegExp, string][] = [
  [/\b(?:\d{1,3}\.){3}\d{1,3}(?:[:/]\d{1,5})?\b/g, 'ip'],
  [/\b(?:fatal|error|errors|failed|failure|critical|denied|refused|panic|segfault|unreachable|emerg|alert)\b/gi, 'bad'],
  [/\b(?:warning|warn|deprecated|timeout|timed out|retrying|skipped)\b/gi, 'warn'],
  [
    /\b(?:success|successful|successfully|succeeded|active \(running\)|enabled|passed|completed|connected|started)\b/gi,
    'good'
  ]
];
const colors: Record<'dark' | 'light', Record<string, string>> = {
  dark: { ip: '#7cbcf5', bad: '#ff8a8c', warn: '#f5c26b', good: '#7ddc9a' },
  light: { ip: '#1c66b3', bad: '#b3262e', warn: '#8a5a00', good: '#1d7a3a' }
};
/** Lines looked at in one go. A flood of output is not colored, so it stays fast. */
const MOST = 300;
const KEEP = 4000;

export function matches(text: string) {
  const out: { start: number; end: number; kind: string }[] = [];
  for (const [re, kind] of rules)
    for (const m of text.matchAll(re)) {
      const start = m.index,
        end = start + m[0].length;
      if (!out.some(x => start < x.end && end > x.start)) out.push({ start, end, kind });
    }
  return out;
}

/** Colors addresses and words such as "error" where the program itself used no color. */
export function highlighter(term: Terminal, light: () => boolean) {
  let done = 0; // absolute number of the first line not looked at yet
  let list: IDecoration[] = [];
  const clear = () => {
    for (const d of list) d.dispose();
    list = [];
  };
  function scan() {
    const b = term.buffer.active;
    if (b.type !== 'normal') return;
    const end = b.baseY + b.cursorY; // the line with the cursor is still being written
    if (done > end) done = Math.max(0, b.baseY); // the screen was cleared
    const cell = b.getNullCell();
    const palette = colors[light() ? 'light' : 'dark'];
    for (let y = Math.max(done, end - MOST); y < end; y++) {
      const line = b.getLine(y);
      if (!line || line.isWrapped) continue;
      const text = line.translateToString(true);
      // Wide characters would shift the columns
      if (!text || text.length > term.cols || /[^\u0000-\u1eff\u2000-\u20ff]/.test(text)) continue;
      for (const m of matches(text)) {
        if (!line.getCell(m.start, cell)?.isFgDefault() || cell.isInverse()) continue;
        const marker = term.registerMarker(y - end);
        const d =
          marker &&
          term.registerDecoration({ marker, x: m.start, width: m.end - m.start, foregroundColor: palette[m.kind] });
        if (d) list.push(d);
      }
    }
    done = end;
    if (list.length > KEEP) for (const d of list.splice(0, list.length - KEEP)) d.dispose();
  }
  let timer = 0;
  const parsed = term.onWriteParsed(() => {
    timer ||= window.setTimeout(() => {
      timer = 0;
      scan();
    }, 60);
  });
  return () => {
    clearTimeout(timer);
    parsed.dispose();
    clear();
  };
}
