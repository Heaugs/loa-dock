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
  import MoonStarIcon from "@lucide/svelte/icons/moon-star";
  import PinIcon from "@lucide/svelte/icons/pin";
  import XIcon from "@lucide/svelte/icons/x";
  import AppIcon from "$lib/app-icon.svelte";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { invoke, listen, type RailState, type UpdateInfo } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import ModeToggle from "./mode-toggle.svelte";

  const SLEEP_HINT = "Click to sleep all inactive tabs";

  let appName = $state("");
  let rail = $state.raw<RailState | null>(null);
  let focused = $state(true);
  let maximized = $state(false);
  let pinned = $state(false);
  let updateVersion = $state("");
  let feedback = $state("");
  let copyLabel = $state("Copy URL");
  let power = $state<{ message: string; warning: boolean } | null>(null);
  let powerHint = $state(SLEEP_HINT);
  let sleeping = false;
  let copyTimer: ReturnType<typeof setTimeout>;
  let powerTimer: ReturnType<typeof setTimeout>;

  const tab = $derived(rail?.tabs.find((tab) => tab.id === rail?.activeId));
  const tabId = $derived(tab?.id);

  $effect(() => {
    document.title = tab ? `${tab.name} — ${appName}` : appName;
  });
  $effect(() => {
    void tabId;
    clearTimeout(copyTimer);
    copyLabel = "Copy URL";
  });

  function applyRail(state: RailState | null) {
    if (!state) return;
    rail = state;
    applyAccent(state.accentColor);
  }

  function action(name: "drag" | "minimize" | "toggle-maximize" | "close") {
    invoke("titlebar_action", { action: name });
  }

  function onMouseDown(event: MouseEvent) {
    if (event.button !== 0 || (event.target as Element).closest("button")) return;
    event.preventDefault();
    action(event.detail === 2 ? "toggle-maximize" : "drag");
  }

  async function refreshWorkingSet() {
    const mb = await invoke<number | null>("get_working_set_mb").catch(() => null);
    powerHint = mb === null ? SLEEP_HINT : `Working set: ${mb} MB — ${SLEEP_HINT}`;
  }

  function showPower(message: string, duration: number, warning = false) {
    clearTimeout(powerTimer);
    power = { message, warning };
    feedback = message;
    powerTimer = setTimeout(() => (power = null), duration);
  }

  async function sleepInactiveTabs() {
    if (sleeping) return;
    sleeping = true;
    const count = await invoke<number | null>("sleep_all_inactive_tabs").catch(() => null);
    sleeping = false;
    showPower(
      count === null
        ? "Could not sleep tabs"
        : count === 0
          ? "No inactive tabs to sleep"
          : `Put ${count} ${count === 1 ? "tab" : "tabs"} to sleep`,
      1600,
    );
  }

  async function copyUrl() {
    const id = tabId;
    const copied = await invoke<boolean>("copy_active_app_url").catch(() => false);
    feedback = copied ? "Copied" : "Copy failed";
    if (id !== tabId) return;
    clearTimeout(copyTimer);
    copyLabel = feedback;
    copyTimer = setTimeout(() => (copyLabel = "Copy URL"), 1600);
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
      listen<string>("settings-warning", ({ payload }) => {
        if (typeof payload === "string") showPower(`Settings saved. ${payload}`, 9000, true);
      }),
      listen<UpdateInfo>("update-available", ({ payload }) => {
        if (payload?.updateAvailable) updateVersion = payload.latestVersion;
      }),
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
        class="max-sm:bg-rail pointer-events-none h-5.5 opacity-0 max-sm:absolute max-sm:right-0 group-focus-within/title:pointer-events-auto group-focus-within/title:opacity-100 group-hover/title:pointer-events-auto group-hover/title:opacity-100"
        aria-label="Copy active app URL"
        onclick={copyUrl}>{copyLabel}</Button
      >
    {/if}
  </div>

  {#if updateVersion && !power?.warning}
    <Badge
      variant="outline"
      class="animate-pop-in ml-2"
      title="Update v{updateVersion} is available. Install it from the download button in the sidebar."
    >
      <span class="bg-success size-1.5 rounded-full" aria-hidden="true"></span>
      v{updateVersion}
    </Badge>
  {/if}
  <Button
    variant="ghost"
    size="xs"
    class={cn(
      "text-muted-foreground mx-1.5 h-5.5 rounded-full tabular-nums",
      power?.warning && "text-warning max-w-[55%] min-w-0 shrink",
    )}
    title={power?.warning ? power.message : powerHint}
    disabled={!rail}
    onpointerenter={refreshWorkingSet}
    onfocus={refreshWorkingSet}
    onclick={sleepInactiveTabs}
  >
    {#if !power}<MoonStarIcon data-icon="inline-start" />{/if}
    <span class="truncate">
      {power?.message ??
        (rail ? `${rail.power.awake} awake · ${rail.power.sleeping} sleeping` : "—")}
    </span>
  </Button>
  <span class="sr-only" role="status">{feedback}</span>

  <Separator orientation="vertical" class="my-2" />
  <div
    class={cn("flex h-full shrink-0 items-center transition-opacity", !focused && "opacity-60")}
    role="group"
    aria-label="Window controls"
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
        title={pinned ? "Unpin from top (Ctrl+Shift+P)" : "Pin on top (Ctrl+Shift+P)"}
        aria-label="Always on top"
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
      title="Minimize"
      aria-label="Minimize"
      tabindex={-1}
      onclick={() => action("minimize")}
    >
      <MinusIcon class="size-3.5" />
    </Button>
    <Button
      variant="ghost"
      class="h-full w-11 rounded-none"
      title={maximized ? "Restore" : "Maximize"}
      aria-label={maximized ? "Restore" : "Maximize"}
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
      title="Close"
      aria-label="Close"
      tabindex={-1}
      onclick={() => action("close")}
    >
      <XIcon class="size-3.5" />
    </Button>
  </div>
</header>
