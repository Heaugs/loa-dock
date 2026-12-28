<!--
  Icon rail. Rust owns the tab list, active tab and accent, and pushes them through `rail-state-changed`.
  The WebView is only 64px wide, so hints use native `title` tooltips; only the
  right-click menu widens it, and only while open. It is as tall as the window, so its empty area drags it.
-->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { flip } from "svelte/animate";
  import { prefersReducedMotion } from "svelte/motion";
  import { ModeWatcher } from "mode-watcher";
  import HomeIcon from "@lucide/svelte/icons/layout-grid";
  import LoaderIcon from "@lucide/svelte/icons/loader-circle";
  import PlusIcon from "@lucide/svelte/icons/plus";
  import RotateIcon from "@lucide/svelte/icons/rotate-cw";
  import SettingsIcon from "@lucide/svelte/icons/settings";
  import { Announcer } from "$lib/announcer.svelte";
  import AppIcon from "$lib/app-icon.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { applyLanguage, fromRust, t } from "$lib/i18n/index.svelte";
  import { invoke, listen, type RailState, type Tab } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import AppMenu from "./app-menu.svelte";

  const ITEM_STRIDE = 48; // 40px button + 8px gap

  let tabs = $state.raw<Tab[]>([]);
  /** Null while Home is showing. */
  let activeId = $state<string | null>(null);
  let home = $state(false);
  let draggedId = $state<string | null>(null);
  let drop = $state<{ id: string; after: boolean } | null>(null);
  let list = $state<HTMLUListElement | null>(null);
  let menu: AppMenu;

  const activeIndex = $derived(tabs.findIndex((tab) => tab.id === activeId));
  const activeLoading = $derived(Boolean(tabs[activeIndex]?.loading));

  const announcer = new Announcer();
  const announce = (message: string) => announcer.say(message);

  function describe(tab: Tab, index: number) {
    const details = [
      tab.loading && t("sidebar.loading"),
      tab.tabCount > 1 && t("sidebar.tabCount", { count: tab.tabCount }),
      tab.keepAlive
        ? t("sidebar.keepAlive")
        : tab.status === "hibernated"
          ? t("sidebar.sleeping")
          : tab.status === "suspended" && t("sidebar.suspended"),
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
    home = state.home;
    activeId = home ? null : state.activeId || (state.tabs[0]?.id ?? null);
    applyAccent(state.accentColor);
    applyLanguage(state.language);
    // Moving a node while reordering drops its focus.
    await tick();
    if (focusedId && document.activeElement === document.body) focusApp(focusedId);
  }

  function appButton(id: string) {
    return list?.querySelector<HTMLElement>(`[data-id="${CSS.escape(id)}"]`);
  }

  function focusApp(id: string) {
    appButton(id)?.focus();
  }

  $effect(() => {
    const id = activeId;
    if (id) tick().then(() => appButton(id)?.scrollIntoView({ block: "nearest" }));
  });

  function selectHome() {
    home = true;
    activeId = null;
    invoke("open_home");
  }

  function selectApp(id: string) {
    home = false;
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
      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
      menu.show(id, rect.right, rect.top);
    } else if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      invoke("move_app", { id, direction: event.key === "ArrowUp" ? -1 : 1 });
    } else {
      // Leaves combinations such as Alt+Home to the app shortcuts.
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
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

  /** Like the titlebar. The list keeps its own mouse handling, for reordering. */
  function onMouseDown(event: MouseEvent) {
    if (event.button !== 0 || (event.target as Element).closest("button, ul")) return;
    event.preventDefault();
    invoke("titlebar_action", { action: event.detail === 2 ? "toggle-maximize" : "drag" });
  }

  onMount(async () => {
    let received = false;
    await Promise.all([
      listen<RailState>("rail-state-changed", ({ payload }) => {
        received = true;
        applyRailState(payload);
      }),
      listen<string>("active-app-changed", ({ payload }) => {
        if (typeof payload !== "string") return;
        home = false;
        activeId = payload;
      }),
      listen<string>("rail-announcement", ({ payload }) => {
        if (typeof payload === "string") announce(fromRust(payload));
      }),
    ]);
    const initial = await invoke<RailState | null>("get_rail_state");
    if (!received) applyRailState(initial);
  });
</script>

<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />

<!-- Home is centered on the 44px titlebar; the last action is as far from the bottom edge. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<nav
  class="bg-rail relative flex h-full w-16 flex-col items-center gap-2 pb-1"
  aria-label={t("sidebar.navigation")}
  onmousedown={onMouseDown}
>
  <!-- Only beside the page: above it, sidebar and titlebar are one surface. Outer edge of the 64px rail. -->
  <div class="pointer-events-none absolute top-[43px] bottom-0 left-0 w-16 border-r" aria-hidden="true"></div>
  <div class="relative flex w-full justify-center pt-1">
    <span
      class={cn(
        "bg-dock-accent absolute top-3 left-0 h-5 w-[3px] rounded-r-full transition-opacity duration-200 ease-out forced-colors:bg-[Highlight]",
        !home && "opacity-0",
      )}
      aria-hidden="true"
    ></span>
    <button
      type="button"
      class={cn(
        "focus-visible:ring-ring flex size-9 items-center justify-center rounded-lg border transition-[transform,background-color,border-color,color] outline-none focus-visible:ring-2 active:scale-95",
        home
          ? "border-dock-accent bg-[color-mix(in_srgb,var(--dock-accent)_20%,transparent)] hover:bg-[color-mix(in_srgb,var(--dock-accent)_28%,transparent)] forced-colors:border-[Highlight]"
          : "bg-secondary/60 hover:bg-secondary text-muted-foreground hover:text-foreground border-transparent",
      )}
      title={t("home.title")}
      aria-label={t("home.title")}
      aria-current={home ? "page" : undefined}
      onclick={selectHome}
    >
      <HomeIcon class="size-4.5" />
    </button>
  </div>

  <Separator class="w-8!" />

  <!-- The padding leaves room for the first badge; the margin takes it back from the gap. -->
  <div class="relative -mt-1.5 min-h-0 w-full flex-1 overflow-y-auto pt-1.5 pb-1 [scrollbar-width:none]">
    <span
      class={cn(
        "bg-dock-accent absolute top-4 left-0 h-5 w-[3px] rounded-r-full transition-[transform,opacity] duration-200 ease-out forced-colors:bg-[Highlight]",
        activeIndex < 0 && "opacity-0",
      )}
      style:transform="translateY({Math.max(activeIndex, 0) * ITEM_STRIDE}px)"
      aria-hidden="true"
    ></span>
    <ul bind:this={list} class="flex flex-col items-center gap-2" aria-label={t("sidebar.apps")}>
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
              "focus-visible:ring-ring relative flex size-10 items-center justify-center rounded-lg border text-sm font-semibold transition-[transform,background-color,border-color,opacity] outline-none focus-visible:ring-2 active:scale-95",
              active
                ? "border-dock-accent bg-[color-mix(in_srgb,var(--dock-accent)_20%,transparent)] hover:bg-[color-mix(in_srgb,var(--dock-accent)_28%,transparent)] forced-colors:border-[Highlight]"
                : "bg-secondary/60 hover:bg-secondary border-transparent hover:scale-105",
              !active && tab.status === "awake" && "border-input",
              !active && tab.status === "hibernated" && "border-border bg-transparent border-dashed",
              draggedId === tab.id && "opacity-40",
            )}
            draggable="true"
            data-id={tab.id}
            title={t("sidebar.appHint", { app: label })}
            aria-label={label}
            aria-current={active ? "page" : undefined}
            aria-busy={tab.loading || undefined}
            onclick={() => selectApp(tab.id)}
            oncontextmenu={(event) => {
              event.preventDefault();
              menu.show(tab.id, event.clientX, event.clientY);
            }}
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
            {#if tab.tabCount > 1}
              <span
                class="bg-foreground text-background ring-rail absolute -top-1 -right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full px-1 text-[9px] leading-none font-semibold tabular-nums ring-2"
                aria-hidden="true">{tab.tabCount}</span
              >
            {/if}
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

  <Separator class="w-8!" />

  <div
    class="text-muted-foreground flex flex-col items-center gap-1"
    role="group"
    aria-label={t("sidebar.actions")}
  >
    <Button
      variant="ghost"
      size="icon"
      title={t("sidebar.add")}
      aria-label={t("sidebar.add")}
      onclick={() => invoke("open_app_editor", { editId: null })}
    >
      <PlusIcon class="size-4.5" />
    </Button>
    <Button
      variant="ghost"
      size="icon"
      title={t("sidebar.reloadHint")}
      aria-label={t("sidebar.reload")}
      aria-busy={activeLoading}
      disabled={!activeId}
      onclick={() => activeId && invoke("reload_app", { id: activeId })}
    >
      <RotateIcon class={cn("size-4.5", activeLoading && "text-dock-accent animate-spin")} />
    </Button>
    <Button
      variant="ghost"
      size="icon"
      title={t("sidebar.settings")}
      aria-label={t("sidebar.settings")}
      onclick={() => invoke("open_settings_overlay").catch((error) => announce(fromRust(error)))}
    >
      <SettingsIcon
        class="size-4.5 transition-transform duration-200 group-hover/button:rotate-45"
      />
    </Button>
  </div>

  <div class="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcer.message}</div>
</nav>

<AppMenu
  bind:this={menu}
  onclose={focusApp}
  onerror={(error) => announce(fromRust(error))}
/>
