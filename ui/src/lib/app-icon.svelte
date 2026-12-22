<script lang="ts">
  import { cn } from "$lib/utils.js";

  let { icon, name, class: className }: { icon: string; name: string; class?: string } = $props();

  let failed = $state<string | null>(null);
  const src = $derived.by(() => {
    if (/^icons\/[a-zA-Z0-9._-]+$/.test(icon)) return icon;
    const custom = icon.match(/^custom-icons\/([a-zA-Z0-9._-]+)$/);
    return custom ? `http://appicon.localhost/${custom[1]}` : null;
  });
  const initials = $derived(
    name
      .trim()
      .split(/\s+/)
      .map((word) => word[0] ?? "")
      .join("")
      .slice(0, 2)
      .toUpperCase(),
  );
</script>

{#if src && failed !== src}
  <img
    {src}
    alt=""
    decoding="async"
    draggable="false"
    class={cn("pointer-events-none object-contain", className)}
    onerror={() => (failed = src)}
  />
{:else}
  {initials}
{/if}
