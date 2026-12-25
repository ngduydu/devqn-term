import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

// The app is a web page inside a window. Keys that mean something to a browser, above all reloading the page, would
// drop every connection. Terminals, remote screens and file lists still get them.
const browser = /^(F3|F5|F7|BrowserBack|BrowserForward|BrowserRefresh)$/;
const mac = navigator.userAgent.includes('Mac');
window.addEventListener(
  'keydown',
  e => {
    const reload = (e.ctrlKey || e.metaKey) && e.code === 'KeyR';
    const other =
      !(e.target as HTMLElement).closest?.('.cm-editor') &&
      ((e.ctrlKey && !mac && /^Key[FGHJOPSU]$/.test(e.code)) ||
        (e.altKey && !mac && /^Arrow(Left|Right)$/.test(e.code)));
    if (reload || other || browser.test(e.key)) e.preventDefault();
  },
  true
);
mount(App, { target: document.getElementById('app')! });
