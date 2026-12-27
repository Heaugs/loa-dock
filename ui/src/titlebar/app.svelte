<!--
  Custom window caption, 32px high. Dragging and double-click run on mousedown because the native move
  loop swallows the second click.
-->
<script lang="ts">
  import { onMount } from "svelte";
  import { ModeWatcher } from "mode-watcher";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import MaximizeIcon from "@lucide/svelte/icons/square";
  import MinusIcon from "@lucide/svelte/icons/minus";
  import PinIcon from "@lucide/svelte/icons/pin";
  import XIcon from "@lucide/svelte/icons/x";
  import { Announcer } from "$lib/announcer.svelte";
  import AppIcon from "$lib/app-icon.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { applyLanguage, fromRust, t } from "$lib/i18n/index.svelte";
  import { invoke, listen, type RailState } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import GitHubButton from "./github-button.svelte";
  import ModeToggle from "./mode-toggle.svelte";
  import { UpdateController } from "./update.svelte";

  let appName = $state("");
  let rail = $state.raw<RailState | null>(null);
  let focused = $state(true);
  let maximized = $state(false);
  let pinned = $state(false);
  const announcer = new Announcer();
  let copyStatus = $state<"titlebar.copyUrl" | "common.copied" | "common.copyFailed">("titlebar.copyUrl");
  let warnings = $state.raw<string[]>([]);
  const update = new UpdateController((message) => announcer.say(message));
  let copyTimer: ReturnType<typeof setTimeout>;
  let warningTimer: ReturnType<typeof setTimeout>;

  const tab = $derived(rail?.tabs.find((tab) => tab.id === rail?.activeId));
  const tabId = $derived(tab?.id);
  const zoom = $derived(rail?.zoomPercent ?? 100);
  const warning = $derived(
    warnings.length
      ? t("titlebar.settingsSaved", { warning: warnings.map(fromRust).join(" ") })
      : "",
  );

  $effect(() => {
    document.title = tab ? `${tab.name} — ${appName}` : appName;
  });
  $effect(() => {
    void tabId;
    clearTimeout(copyTimer);
    copyStatus = "titlebar.copyUrl";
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
    if (event.button !== 0 || (event.target as Element).closest("button")) return;
    event.preventDefault();
    action(event.detail === 2 ? "toggle-maximize" : "drag");
  }

  function showWarnings(messages: string[]) {
    clearTimeout(warningTimer);
    warnings = messages;
    announcer.say(warning);
    warningTimer = setTimeout(() => (warnings = []), 9000);
  }

  async function copyUrl() {
    const id = tabId;
    const copied = await invoke<boolean>("copy_active_app_url").catch(() => false);
    const status = copied ? "common.copied" : "common.copyFailed";
    announcer.say(t(status));
    if (id !== tabId) return;
    clearTimeout(copyTimer);
    copyStatus = status;
    copyTimer = setTimeout(() => (copyStatus = "titlebar.copyUrl"), 1600);
  }

  onMount(async () => {
    let focusReceived = false;
    let pinReceived = false;
    await Promise.all([
      listen<RailState>("rail-state-changed", ({ payload }) => applyRail(payload)),
      listen<string>("active-app-changed", ({ payload }) => {
        if (rail && typeof payload === "string") rail = { ...rail, activeId: payload };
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
        if (Array.isArray(payload)) showWarnings(payload);
      }),
      update.start(),
    ]);

    const state = await invoke<{
      appName: string;
      rail: RailState;
      maximized: boolean;
      focused: boolean;
      alwaysOnTop: boolean;
    } | null>("get_titlebar_state");
    if (!state) return;
    appName = state.appName || "";
    if (!rail) applyRail(state.rail);
    maximized = state.maximized;
    if (!focusReceived) focused = state.focused;
    if (!pinReceived) pinned = state.alwaysOnTop;
  });
</script>

<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<header class="bg-rail flex h-full items-center border-b text-xs" onmousedown={onMouseDown}>
  <!-- The icon sits centered over the 64px rail below. -->
  <div
    class={cn(
      "group/title relative flex h-full min-w-10 flex-1 items-center gap-2 pl-6 transition-opacity",
      !focused && "opacity-60",
    )}
  >
    <span
      class="text-muted-foreground flex size-4 shrink-0 items-center justify-center overflow-hidden rounded-sm text-[8px] font-semibold"
      aria-hidden="true"
    >
      {#if tab}<AppIcon icon={tab.icon} name={tab.name} class="size-4" />{/if}
    </span>
    <span class="truncate pl-4">
      {#if tab}{tab.name}<span class="text-muted-foreground mx-1" aria-hidden="true">—</span>{/if}<span
        class="text-muted-foreground">{appName}</span
      >
    </span>
    {#if tab}
      <Button
        variant="outline"
        size="xs"
        class={cn(
          "max-sm:bg-rail h-5.5 max-sm:absolute max-sm:right-0",
          copyStatus === "titlebar.copyUrl"
            ? "pointer-events-none opacity-0 group-focus-within/title:pointer-events-auto group-focus-within/title:opacity-100 group-hover/title:pointer-events-auto group-hover/title:opacity-100"
            : "pointer-events-auto opacity-100",
        )}
        aria-label={t("titlebar.copyUrlLabel")}
        onclick={copyUrl}>{t(copyStatus)}</Button
      >
    {/if}
  </div>

  {#if tab && zoom !== 100}
    <Button
      variant="ghost"
      size="xs"
      class="text-muted-foreground h-5.5 shrink-0 px-1.5 tabular-nums"
      title={t("titlebar.resetZoom", { zoom })}
      aria-label={t("titlebar.resetZoom", { zoom })}
      onclick={() => invoke("reset_active_zoom").catch(() => {})}>{zoom}%</Button
    >
  {/if}
  {#if warning}
    <span class="text-warning mx-3 max-w-[55%] truncate" title={warning}>{warning}</span>
  {:else if update.version}
    <GitHubButton {update} />
  {/if}
  <span class="sr-only" role="status">{announcer.message}</span>

  <Separator orientation="vertical" class="my-2" />
  <div
    class={cn("flex h-full shrink-0 items-center transition-opacity", !focused && "opacity-60")}
    role="group"
    aria-label={t("titlebar.controls")}
  >
    <div class="flex gap-0.5 px-1">
      <ModeToggle />
      <Button
        variant="ghost"
        size="icon-xs"
        class={cn(
          "text-muted-foreground",
          pinned &&
            "text-foreground bg-[color-mix(in_srgb,var(--dock-accent)_24%,transparent)] hover:bg-[color-mix(in_srgb,var(--dock-accent)_32%,transparent)] dark:hover:bg-[color-mix(in_srgb,var(--dock-accent)_32%,transparent)]",
        )}
        title={t(pinned ? "titlebar.unpin" : "titlebar.pin")}
        aria-label={t("titlebar.alwaysOnTop")}
        aria-pressed={pinned}
        aria-keyshortcuts="Control+Shift+P"
        onclick={() => invoke("toggle_always_on_top").catch(() => {})}
      >
        <PinIcon class={cn("size-3.5 transition-transform duration-200", !pinned && "rotate-45")} />
      </Button>
    </div>
    <Separator orientation="vertical" class="my-2" />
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
