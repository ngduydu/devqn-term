<script lang="ts">
  import Icon from './Icon.svelte';
  import type { Kind } from './types';
  let { kind, size = 15 }: { kind: Kind; size?: number } = $props();
  const look: Record<Kind, [string, string]> = {
    Folder: ['folder', 'var(--apricot)'],
    Ssh: ['ssh', 'var(--teal)'],
    Shell: ['ssh', 'var(--dim)'],
    Telnet: ['ssh', 'var(--apricot)'],
    Serial: ['serial', 'var(--apricot)'],
    Rdp: ['rdp', 'var(--blue)'],
    Vnc: ['vnc', 'var(--blue)'],
    Sftp: ['folder', 'var(--teal)'],
    Ftp: ['folder', 'var(--blue)']
  };
</script>

<Icon name={look[kind][0]} color={look[kind][1]} {size} />
