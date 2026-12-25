import { svelte } from '@sveltejs/vite-plugin-svelte';
export default { plugins: [svelte()], clearScreen: false, server: { port: 5199, strictPort: true }, build: { outDir: 'dist-web', target: 'es2022', chunkSizeWarningLimit: 2000 } };
