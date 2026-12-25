<script lang="ts">
  const paths: Record<string, string> = {
    ssh: 'M4 6l5 5-5 5M11 17h8', rdp: 'M3 5h18v11H3zM9 20h6M12 16v4', folder: 'M3 7V5h6l2 2h10v12H3z', open: 'M3 19V5h6l2 2h8v3M3 19l3-9h16l-3 9z',
    file: 'M6 3h8l4 4v14H6zM14 3v4h4', link: 'M9 15l6-6M8 12l-2 2a3.5 3.5 0 005 5l2-2M16 12l2-2a3.5 3.5 0 00-5-5l-2 2', plus: 'M12 5v14M5 12h14', close: 'M6 6l12 12M18 6L6 18',
    up: 'M12 19V6M6 11l6-6 6 6', refresh: 'M20 11a8 8 0 10-2 6M20 5v6h-6', upload: 'M12 16V4M7 9l5-5 5 5M4 20h16', download: 'M12 4v12M7 11l5 5 5-5M4 20h16',
    trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13', edit: 'M4 20l1-4L16 5l3 3L8 19z', chevron: 'M9 6l6 6-6 6', multi: 'M3 6h12v8H3zM9 18h12v-8', import: 'M12 4v10M8 10l4 4 4-4M4 15v5h16v-5', home: 'M4 11l8-7 8 7v9H4z', full: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5', side: 'M3 5h18v14H3zM9 5v14'
  };
  let { name, size = 15, color = 'currentColor' }: { name: string; size?: number; color?: string } = $props();
</script>
<svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={paths[name]} /></svg>
