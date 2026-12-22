<script lang="ts">
  import { isLinux } from "$lib/platform";
  import { cn } from "$lib/utils.js";

  // WebView2 serves custom schemes from http://<scheme>.localhost.
  const CUSTOM_ICONS = isLinux ? "appicon://localhost" : "http://appicon.localhost";

  let { icon, name, class: className }: { icon: string; name: string; class?: string } = $props();

  let failed = $state<string | null>(null);
  const src = $derived.by(() => {
    if (/^icons\/[a-zA-Z0-9._-]+$/.test(icon)) return icon;
    const custom = icon.match(/^custom-icons\/([a-zA-Z0-9._-]+)$/);
    return custom ? `${CUSTOM_ICONS}/${custom[1]}` : null;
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
