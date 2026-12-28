<!--
  Custom window caption, 44px high: sub-tabs of the active website, its address and the window controls.
  Dragging and double-click run on mousedown because the native move loop swallows the second click. The empty
  area does not use `data-tauri-drag-region`: that script needs window permissions this WebView is denied.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { mode, ModeWatcher } from "mode-watcher";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import MaximizeIcon from "@lucide/svelte/icons/square";
  import MinusIcon from "@lucide/svelte/icons/minus";
  import PinIcon from "@lucide/svelte/icons/pin";
  import XIcon from "@lucide/svelte/icons/x";
  import { Announcer } from "$lib/announcer.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { applyLanguage, fromRust, t } from "$lib/i18n/index.svelte";
  import { invoke, listen, type RailState, type SiteTabsState } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import GitHubButton from "./github-button.svelte";
  import ModeToggle from "./mode-toggle.svelte";
  import SiteTabs from "./site-tabs.svelte";
  import { UpdateController } from "./update.svelte";
  import UrlBar from "./url-bar.svelte";

  let appName = $state("");
  let rail = $state.raw<RailState | null>(null);
  let siteTabs = $state.raw<SiteTabsState | null>(null);
  let urlBar = $state<UrlBar>();
  let focused = $state(true);
  let maximized = $state(false);
  let pinned = $state(false);
  const announcer = new Announcer();
  let notice = $state.raw<{ messages: string[]; saved: boolean } | null>(null);
  const update = new UpdateController((message) => announcer.say(message));
  let warningTimer: ReturnType<typeof setTimeout>;

  const tab = $derived(rail?.tabs.find((tab) => tab.id === rail?.activeId));
  const page = $derived(siteTabs?.tabs.find(({ id }) => id === siteTabs?.activeTabId));
  const zoom = $derived(rail?.zoomPercent ?? 100);
  const warning = $derived.by(() => {
    if (!notice) return "";
    const text = notice.messages.map(fromRust).join(" ");
    return notice.saved ? t("titlebar.settingsSaved", { warning: text }) : text;
  });

  $effect(() => {
    const name = rail?.home ? t("home.title") : tab?.name;
    document.title = name ? `${name} — ${appName}` : appName;
  });

  // Rust paints the window behind the rounded page corner. Follows the system theme too.
  $effect(() => {
    if (mode.current) invoke("set_chrome_theme", { light: mode.current === "light" });
  });

  function applyRail(state: RailState | null) {
    if (!state) return;
    rail = state;
    applyAccent(state.accentColor);
    applyLanguage(state.language);
  }

  function action(name: "drag" | "minimize" | "toggle-maximize" | "close") {
    invoke("titlebar_action", { action: name });
  }

  function onMouseDown(event: MouseEvent) {
    if (event.button !== 0 || (event.target as Element).closest("button, input, [data-no-drag]")) return;
    event.preventDefault();
    (document.activeElement as HTMLElement | null)?.blur();
    action(event.detail === 2 ? "toggle-maximize" : "drag");
  }

  function showWarning(messages: string[], saved: boolean) {
    clearTimeout(warningTimer);
    notice = { messages, saved };
    announcer.say(warning);
    warningTimer = setTimeout(() => (notice = null), 9000);
  }

  onMount(async () => {
    let focusReceived = false;
    let pinReceived = false;
    await Promise.all([
      listen<RailState>("rail-state-changed", ({ payload }) => applyRail(payload)),
      listen<SiteTabsState>("site-tabs-changed", ({ payload }) => (siteTabs = payload)),
      listen("focus-url-bar", () => urlBar?.focus()),
      listen<string>("active-app-changed", ({ payload }) => {
        if (rail && typeof payload === "string") rail = { ...rail, home: false, activeId: payload };
      }),
      listen<boolean>("titlebar-focused", ({ payload }) => {
        focusReceived = true;
        focused = payload === true;
      }),
      listen<boolean>("titlebar-maximized", ({ payload }) => (maximized = payload === true)),
      listen<boolean>("always-on-top-changed", ({ payload }) => {
        pinReceived = true;
        pinned = payload === true;
      }),
      listen<string[]>("settings-warning", ({ payload }) => {
        if (Array.isArray(payload) && payload.length) showWarning(payload, true);
      }),
      listen<string>("tab-warning", ({ payload }) => {
        if (typeof payload === "string") showWarning([payload], false);
      }),
      update.start(),
    ]);

    const state = await invoke<{
      appName: string;
      rail: RailState;
      siteTabs: SiteTabsState;
      maximized: boolean;
      focused: boolean;
      alwaysOnTop: boolean;
    } | null>("get_titlebar_state");
    if (!state) return;
    appName = state.appName || "";
    if (!rail) applyRail(state.rail);
    siteTabs ??= state.siteTabs;
    maximized = state.maximized;
    if (!focusReceived) focused = state.focused;
    if (!pinReceived) pinned = state.alwaysOnTop;
  });
</script>

<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<header class="bg-rail relative isolate flex h-full items-center text-xs" onmousedown={onMouseDown}>
  <!-- Behind the tabs and buttons. On Windows the page corner continues it, see `corner.rs`. -->
  <div class="absolute inset-x-0 bottom-0 -z-1 border-b" aria-hidden="true"></div>
  <div
    class={cn("flex h-full min-w-0 items-center pl-4 transition-opacity max-md:pl-1", !focused && "opacity-60")}
  >
    {#if rail?.home}
      <span class="text-muted-foreground font-medium">{t("home.title")}</span>
    {:else if siteTabs?.tabs.length}
      {#key siteTabs.siteId}
        <SiteTabs
          site={tab?.name ?? ""}
          state={siteTabs}
          onselect={(activeTabId) => siteTabs && (siteTabs = { ...siteTabs, activeTabId })}
          onerror={(error) => announcer.say(fromRust(error))}
        />
      {/key}
    {/if}
  </div>
  <div class="h-full min-w-6 flex-1 max-[30rem]:min-w-2" data-drag-region></div>

  {#if page && !rail?.home}
    <UrlBar
      bind:this={urlBar}
      url={page.url}
      tabId={page.id}
      canGoBack={rail?.canGoBack ?? false}
      canGoForward={rail?.canGoForward ?? false}
      loading={page.loading}
      announce={(message) => announcer.say(message)}
    />
  {/if}
  {#if tab && zoom !== 100}
    <Button
      variant="ghost"
      size="xs"
      class="text-muted-foreground ml-1 h-6 shrink-0 px-1.5 tabular-nums"
      title={t("titlebar.resetZoom", { zoom })}
      aria-label={t("titlebar.resetZoom", { zoom })}
      onclick={() => invoke("reset_active_zoom").catch(() => {})}>{zoom}%</Button
    >
  {/if}
  {#if warning}
    <span class="text-warning mx-3 max-w-[30%] min-w-0 shrink-0 truncate max-sm:shrink" title={warning}>{warning}</span>
  {:else if update.version}
    <GitHubButton {update} />
  {/if}
  <span class="sr-only" role="status">{announcer.message}</span>

  <Separator orientation="vertical" class="my-3" />
  <div
    class={cn("flex h-full shrink-0 items-center transition-opacity", !focused && "opacity-60")}
    role="group"
    aria-label={t("titlebar.controls")}
  >
    <div class="flex gap-0.5 px-1">
      <!-- Settings has it too. -->
      <div class="flex max-[30rem]:hidden"><ModeToggle /></div>
      <Button
        variant="ghost"
        size="icon-sm"
        class={cn(
          "text-muted-foreground size-7 max-md:size-6",
          pinned &&
            "text-foreground bg-[color-mix(in_srgb,var(--dock-accent)_24%,transparent)] hover:bg-[color-mix(in_srgb,var(--dock-accent)_32%,transparent)] dark:hover:bg-[color-mix(in_srgb,var(--dock-accent)_32%,transparent)]",
        )}
        title={t(pinned ? "titlebar.unpin" : "titlebar.pin")}
        aria-label={t("titlebar.alwaysOnTop")}
        aria-pressed={pinned}
        aria-keyshortcuts="Control+Shift+P"
        onclick={() => invoke("toggle_always_on_top").catch(() => {})}
      >
        <PinIcon class={cn("size-4 transition-transform duration-200", !pinned && "rotate-45")} />
      </Button>
    </div>
    <Separator orientation="vertical" class="my-3" />
    <Button
      variant="ghost"
      class="h-full w-11 rounded-none"
      title={t("titlebar.minimize")}
      aria-label={t("titlebar.minimize")}
      tabindex={-1}
      onclick={() => action("minimize")}
    >
      <MinusIcon class="size-3.5" />
    </Button>
    <Button
      variant="ghost"
      class="h-full w-11 rounded-none"
      title={t(maximized ? "titlebar.restore" : "titlebar.maximize")}
      aria-label={t(maximized ? "titlebar.restore" : "titlebar.maximize")}
      tabindex={-1}
      onclick={() => action("toggle-maximize")}
    >
      {#if maximized}
        <CopyIcon class="size-3 -scale-x-100" />
      {:else}
        <MaximizeIcon class="size-3" />
      {/if}
    </Button>
    <Button
      variant="ghost"
      class="h-full w-11 rounded-none hover:bg-[#c42b1c] hover:text-white dark:hover:bg-[#c42b1c]"
      title={t("common.close")}
      aria-label={t("common.close")}
      tabindex={-1}
      onclick={() => action("close")}
    >
      <XIcon class="size-3.5" />
    </Button>
  </div>
</header>
