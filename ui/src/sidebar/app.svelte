<!--
  Icon rail. Rust owns the tab list, active tab and accent, and pushes them through `rail-state-changed`.
  The WebView is only 64px wide, so hints use native `title` tooltips; popovers would be clipped.
-->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { flip } from "svelte/animate";
  import { prefersReducedMotion } from "svelte/motion";
  import { ModeWatcher } from "mode-watcher";
  import ArrowLeftIcon from "@lucide/svelte/icons/chevron-left";
  import ArrowRightIcon from "@lucide/svelte/icons/chevron-right";
  import DownloadIcon from "@lucide/svelte/icons/download";
  import LoaderIcon from "@lucide/svelte/icons/loader-circle";
  import PlusIcon from "@lucide/svelte/icons/plus";
  import RotateIcon from "@lucide/svelte/icons/rotate-cw";
  import SettingsIcon from "@lucide/svelte/icons/settings";
  import AppIcon from "$lib/app-icon.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { invoke, listen, type RailState, type Tab } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import { UpdateController } from "./update.svelte";

  const ITEM_STRIDE = 52; // 44px button + 8px gap

  let tabs = $state.raw<Tab[]>([]);
  let activeId = $state<string | null>(null);
  let canGoBack = $state(false);
  let canGoForward = $state(false);
  let announcement = $state("");
  let draggedId = $state<string | null>(null);
  let drop = $state<{ id: string; after: boolean } | null>(null);
  let list: HTMLUListElement;

  const activeIndex = $derived(tabs.findIndex((tab) => tab.id === activeId));
  const activeLoading = $derived(Boolean(tabs[activeIndex]?.loading));
  const update = new UpdateController(announce);

  function announce(message: string) {
    announcement = "";
    requestAnimationFrame(() => (announcement = message));
  }

  function describe(tab: Tab, index: number) {
    const details = [
      tab.loading && "Loading",
      tab.keepAlive
        ? "Keep-alive"
        : tab.status === "hibernated"
          ? "Sleeping"
          : tab.status === "suspended" && "Suspended",
    ].filter(Boolean);
    return (
      tab.name +
      (details.length ? ` — ${details.join(", ")}` : "") +
      (index < 9 ? ` (Ctrl+${index + 1})` : "")
    );
  }

  async function applyRailState(state: RailState | null) {
    if (!state || !Array.isArray(state.tabs)) return;
    const focusedId = (document.activeElement as HTMLElement | null)?.dataset.id;
    tabs = state.tabs;
    activeId = state.activeId || (state.tabs[0]?.id ?? null);
    canGoBack = state.canGoBack;
    canGoForward = state.canGoForward;
    applyAccent(state.accentColor);
    // Moving a node while reordering drops its focus.
    await tick();
    if (focusedId && document.activeElement === document.body) focusApp(focusedId);
  }

  function focusApp(id: string) {
    list.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`)?.focus();
  }

  function selectApp(id: string) {
    activeId = id;
    invoke("switch_app", { id });
  }

  function commitReorder(targetId: string) {
    const sourceId = draggedId;
    const after = drop?.after ?? false;
    drop = null;
    if (!sourceId || sourceId === targetId) return;
    const current = tabs.map((tab) => tab.id);
    const next = current.filter((id) => id !== sourceId);
    const target = next.indexOf(targetId);
    if (target === -1) return;
    next.splice(after ? target + 1 : target, 0, sourceId);
    if (next.every((id, index) => id === current[index])) return;
    invoke("reorder_apps", { orderedIds: next });
  }

  function onDragOver(event: DragEvent & { currentTarget: HTMLElement }, id: string) {
    if (!draggedId || draggedId === id) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    const rect = event.currentTarget.getBoundingClientRect();
    const after = event.clientY > rect.top + rect.height / 2;
    if (drop?.id !== id || drop.after !== after) drop = { id, after };
  }

  function onAppKeydown(event: KeyboardEvent, id: string, index: number) {
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      invoke("show_app_context_menu", { id });
    } else if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      invoke("move_app", { id, direction: event.key === "ArrowUp" ? -1 : 1 });
    } else {
      const next = {
        ArrowDown: (index + 1) % tabs.length,
        ArrowUp: (index - 1 + tabs.length) % tabs.length,
        Home: 0,
        End: tabs.length - 1,
      }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      focusApp(tabs[next].id);
    }
  }

  onMount(async () => {
    let received = false;
    await Promise.all([
      listen<RailState>("rail-state-changed", ({ payload }) => {
        received = true;
        applyRailState(payload);
      }),
      listen<string>("active-app-changed", ({ payload }) => {
        if (typeof payload === "string") activeId = payload;
      }),
      listen<string>("rail-announcement", ({ payload }) => {
        if (typeof payload === "string") announce(payload);
      }),
    ]);
    const initial = await invoke<RailState | null>("get_rail_state");
    if (!received) applyRailState(initial);
    await update.start();
  });
</script>

<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />

<nav
  class="bg-rail flex h-full flex-col items-center gap-2 border-r py-3"
  aria-label="App navigation"
>
  <div class="flex gap-1" role="group" aria-label="History navigation">
    <Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground"
      title="Go back (Alt+Left)"
      aria-label="Go back"
      disabled={!canGoBack}
      onclick={() => activeId && invoke("go_back", { id: activeId })}
    >
      <ArrowLeftIcon class="size-4" />
    </Button>
    <Button
      variant="ghost"
      size="icon-xs"
      class="text-muted-foreground"
      title="Go forward (Alt+Right)"
      aria-label="Go forward"
      disabled={!canGoForward}
      onclick={() => activeId && invoke("go_forward", { id: activeId })}
    >
      <ArrowRightIcon class="size-4" />
    </Button>
  </div>

  <Separator class="w-7!" />

  <div class="relative min-h-0 w-full flex-1 overflow-y-auto py-1 [scrollbar-width:none]">
    <span
      class={cn(
        "bg-dock-accent absolute top-4 left-0 h-5 w-1 rounded-r-full transition-[transform,opacity] duration-200 ease-out forced-colors:bg-[Highlight]",
        activeIndex < 0 && "opacity-0",
      )}
      style:transform="translateY({Math.max(activeIndex, 0) * ITEM_STRIDE}px)"
      aria-hidden="true"
    ></span>
    <ul bind:this={list} class="flex flex-col items-center gap-2" aria-label="Apps">
      {#each tabs as tab, index (tab.id)}
        {const active = $derived(tab.id === activeId)}
        {const label = $derived(describe(tab, index))}
        <li
          class="relative flex w-full justify-center"
          animate:flip={{ duration: prefersReducedMotion.current ? 0 : 200 }}
          ondragover={(event) => onDragOver(event, tab.id)}
          ondragleave={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget as Node | null)) drop = null;
          }}
          ondrop={(event) => {
            event.preventDefault();
            commitReorder(tab.id);
          }}
        >
          <button
            type="button"
            class={cn(
              "focus-visible:ring-ring relative flex size-11 items-center justify-center rounded-lg border text-sm font-semibold transition-[transform,background-color,border-color,opacity] outline-none focus-visible:ring-2 active:scale-95",
              active
                ? "border-dock-accent bg-[color-mix(in_srgb,var(--dock-accent)_20%,transparent)] hover:bg-[color-mix(in_srgb,var(--dock-accent)_28%,transparent)] forced-colors:border-[Highlight]"
                : "bg-secondary/60 hover:bg-secondary border-transparent hover:scale-105",
              !active && tab.status === "awake" && "border-input",
              !active && tab.status === "hibernated" && "border-border bg-transparent border-dashed",
              draggedId === tab.id && "opacity-40",
            )}
            draggable="true"
            data-id={tab.id}
            title="{label} — Drag to reorder, right-click for options"
            aria-label={label}
            aria-current={active ? "page" : undefined}
            aria-busy={tab.loading || undefined}
            onclick={() => selectApp(tab.id)}
            oncontextmenu={() => invoke("show_app_context_menu", { id: tab.id })}
            onkeydown={(event) => onAppKeydown(event, tab.id, index)}
            ondragstart={(event) => {
              draggedId = tab.id;
              if (event.dataTransfer) {
                event.dataTransfer.effectAllowed = "move";
                event.dataTransfer.setData("text/plain", tab.id);
              }
            }}
            ondragend={() => {
              draggedId = null;
              drop = null;
            }}
          >
            <span
              class={cn(
                "flex transition-opacity",
                !active && tab.status === "hibernated" && "opacity-55",
                !active && tab.status === "suspended" && "opacity-80",
              )}
            >
              <AppIcon icon={tab.icon} name={tab.name} class="size-6 rounded-sm" />
            </span>
            {#if tab.loading}
              <span class="bg-rail absolute -right-1 -bottom-1 rounded-full p-px">
                <LoaderIcon class="text-dock-accent size-3 animate-spin" />
              </span>
            {:else if tab.keepAlive || active || tab.status === "hibernated"}
              <span
                class={cn(
                  "ring-rail absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2",
                  tab.keepAlive
                    ? "bg-success"
                    : active
                      ? "bg-dock-accent"
                      : "border-muted-foreground bg-rail border-[1.5px]",
                )}
              ></span>
            {/if}
          </button>
          {#if drop?.id === tab.id}
            <span
              class={cn(
                "bg-dock-accent pointer-events-none absolute inset-x-2.5 h-0.5 rounded-full",
                drop.after ? "-bottom-[5px]" : "-top-[5px]",
              )}
            ></span>
          {/if}
        </li>
      {/each}
    </ul>
  </div>

  <Separator class="w-7!" />

  <div
    class="text-muted-foreground flex flex-col items-center gap-1"
    role="group"
    aria-label="App actions"
  >
    <Button
      variant="ghost"
      size="icon"
      title="Add website"
      aria-label="Add website"
      onclick={() => invoke("open_app_editor", { editId: null })}
    >
      <PlusIcon class="size-4.5" />
    </Button>
    <Button
      variant="ghost"
      size="icon"
      title="Reload active app (F5 or Ctrl+R)"
      aria-label="Reload active app"
      aria-busy={activeLoading}
      onclick={() => activeId && invoke("reload_app", { id: activeId })}
    >
      <RotateIcon class={cn("size-4.5", activeLoading && "text-dock-accent animate-spin")} />
    </Button>
    {#if update.version}
      <Button
        variant="ghost"
        size="icon"
        class={cn(
          "relative",
          update.status === "error" && "text-destructive",
          update.status === "current" && "text-success",
        )}
        title={update.title}
        aria-label={update.title}
        aria-busy={update.busy}
        onclick={() => update.run()}
      >
        {#if update.busy}
          <LoaderIcon class="text-dock-accent size-4.5 animate-spin" />
        {:else}
          <DownloadIcon class="size-4.5" />
        {/if}
        {#if update.pending}
          <span class="bg-success ring-rail absolute top-1.5 right-1.5 size-2 rounded-full ring-2"
          ></span>
        {/if}
      </Button>
    {/if}
    <Button
      variant="ghost"
      size="icon"
      title="Settings"
      aria-label="Settings"
      onclick={() => invoke("open_settings_overlay").catch((error) => announce(String(error)))}
    >
      <SettingsIcon
        class="size-4.5 transition-transform duration-200 group-hover/button:rotate-45"
      />
    </Button>
  </div>

  <div class="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</div>
</nav>
