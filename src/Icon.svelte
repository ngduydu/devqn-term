<script lang="ts">
  const paths: Record<string, string> = {
    ssh: 'M4 6l5 5-5 5M11 17h8',
    rdp: 'M3 5h18v11H3zM9 20h6M12 16v4',
    folder: 'M3 7V5h6l2 2h10v12H3z',
    open: 'M3 19V5h6l2 2h8v3M3 19l3-9h16l-3 9z',
    file: 'M6 3h8l4 4v14H6zM14 3v4h4',
    link: 'M9 15l6-6M8 12l-2 2a3.5 3.5 0 005 5l2-2M16 12l2-2a3.5 3.5 0 00-5-5l-2 2',
    plus: 'M12 5v14M5 12h14',
    close: 'M6 6l12 12M18 6L6 18',
    up: 'M12 19V6M6 11l6-6 6 6',
    refresh: 'M20 11a8 8 0 10-2 6M20 5v6h-6',
    upload: 'M12 16V4M7 9l5-5 5 5M4 20h16',
    download: 'M12 4v12M7 11l5 5 5-5M4 20h16',
    trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13',
    edit: 'M4 20l1-4L16 5l3 3L8 19z',
    chevron: 'M9 6l6 6-6 6',
    multi: 'M3 6h12v8H3zM9 18h12v-8',
    import: 'M12 4v10M8 10l4 4 4-4M4 15v5h16v-5',
    home: 'M4 11l8-7 8 7v9H4z',
    full: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
    side: 'M3 5h18v14H3zM9 5v14',
    vnc: 'M4 4h16v12H4zM8 20h8M9 10l2 2 4-4',
    serial: 'M3 8h18l-2 8H5zM8 11h.01M12 11h.01M16 11h.01M10 13.5h.01M14 13.5h.01',
    gear: 'M12 9a3 3 0 100 6 3 3 0 000-6zM12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1',
    split: 'M3 5h18v14H3zM12 5v14',
    tunnel: 'M3 17a9 9 0 0118 0M8 17a4 4 0 018 0M2 17h20',
    snippet: 'M8 7l-5 5 5 5M16 7l5 5-5 5',
    tools: 'M14 6a4 4 0 015 5l-9 9-4-4 9-9M5 5l4 4',
    search: 'M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l5 5',
    follow: 'M12 4a8 8 0 100 16 8 8 0 000-16zM12 9v3l2 2',
    run: 'M6 4l13 8-13 8z',
    record: 'M12 7a5 5 0 100 10 5 5 0 000-10z',
    left: 'M19 12H5M11 6l-6 6 6 6',
    right: 'M5 12h14M13 6l6 6-6 6',
    pause: 'M8 5v14M16 5v14',
    star: 'M12 4l2.5 5.2 5.7.8-4.1 4 1 5.7-5.1-2.7-5.1 2.7 1-5.7-4.1-4 5.7-.8z',
    sync: 'M4 9h14M14 5l4 4-4 4M20 15H6M10 11l-4 4 4 4',
    compare: 'M4 5h6v14H4zM14 5h6v14h-6zM16 9h2M16 13h2M6 9h2',
    chain: 'M9 12h6M10 8H7a4 4 0 000 8h3M14 8h3a4 4 0 010 8h-3',
    pc: 'M4 5h16v11H4zM2 20h20',
    down: 'M6 9l6 6 6-6',
    undo: 'M9 6L4 11l5 5M4 11h10a5 5 0 010 10h-3',
    warn: 'M12 4l9 16H3zM12 10v4M12 17h.01',
    check: 'M5 12l5 5 9-10',
    dots: 'M5 12h.01M12 12h.01M19 12h.01',
    eye: 'M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 9a3 3 0 100 6 3 3 0 000-6z'
  };
  let { name, size = 15, color = 'currentColor' }: { name: string; size?: number; color?: string } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke={color}
  stroke-width="2"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={paths[name]} />
</svg>
