<!--
  Main page behind the sidebar's Home button. Rust creates this WebView when Home opens and destroys it when a
  website replaces it. It has no IPC at all: the other pages keep theme, accent and language in localStorage,
  and changes arrive here as `storage` events.
-->
<script lang="ts">
  import { ModeWatcher } from "mode-watcher";
  import { prefersReducedMotion } from "svelte/motion";
  import { applyLanguage, LANGUAGE_KEY, t } from "$lib/i18n/index.svelte";
  import { ACCENT_KEY, applyAccent } from "$lib/theme";

  /** An animated image cannot be paused with CSS, so reduced motion gets a drawing of its first frame. */
  let still = $state<HTMLCanvasElement | null>(null);

  $effect(() => {
    const canvas = still;
    if (!canvas) return;
    const image = new Image();
    image.onload = () => canvas.getContext("2d")?.drawImage(image, 0, 0, canvas.width, canvas.height);
    image.src = "/cat-dance.webp";
    return () => (image.onload = null);
  });

  function onStorage({ key, newValue }: StorageEvent) {
    if (key === ACCENT_KEY && newValue) applyAccent(newValue);
    else if (key === LANGUAGE_KEY) applyLanguage(newValue);
  }

  $effect(() => {
    document.title = t("home.title");
  });
</script>

<svelte:window onstorage={onStorage} />
<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />

<!-- Windows also clips the WebView just outside this corner, see `round_content_corner` in platform.rs. -->
<main
  class="bg-background relative flex h-full flex-col items-center justify-center gap-6 overflow-hidden rounded-tl-[16px] border-t border-l p-8 text-center"
>
  <div class="relative flex items-center justify-center">
    <div
      class="absolute size-72 rounded-full bg-[radial-gradient(closest-side,color-mix(in_srgb,var(--dock-accent)_18%,transparent),transparent)]"
      aria-hidden="true"
    ></div>
    {#if prefersReducedMotion.current}
      <canvas
        bind:this={still}
        width="248"
        height="256"
        class="relative h-40"
        aria-label={t("home.cat")}
      ></canvas>
    {:else}
      <img src="/cat-dance.webp" alt={t("home.cat")} draggable="false" class="relative h-40" />
    {/if}
  </div>
  <h1
    class="animate-reveal bg-linear-to-br from-[var(--foreground)] from-35% to-[color-mix(in_srgb,var(--dock-accent)_75%,var(--foreground))] bg-clip-text pb-1 font-[Segoe_UI_Variable_Display,Segoe_UI,system-ui,sans-serif] text-3xl font-semibold tracking-tight text-balance text-transparent sm:text-4xl forced-colors:text-[CanvasText]"
  >
    {t("home.message")}
  </h1>
</main>
