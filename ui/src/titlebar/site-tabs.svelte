<!--
  Sub-tabs of the active website. Rust owns the list and pushes it through `site-tabs-changed`; switching,
  opening and closing only ask Rust. Arrow keys move the focus and Enter switches, because every switch can
  wake a sleeping WebView.
-->
<script lang="ts">
  import { tick } from "svelte";
  import LoaderIcon from "@lucide/svelte/icons/loader-circle";
  import PlusIcon from "@lucide/svelte/icons/plus";
  import XIcon from "@lucide/svelte/icons/x";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as UnderlineTabs from "$lib/components/ui/underline-tabs/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { invoke, type SiteTabsState } from "$lib/tauri";
  import { cn } from "$lib/utils.js";

  let {
    site,
    state: tabs,
    onselect,
    onerror,
  }: {
    site: string;
    state: SiteTabsState;
    onselect: (tabId: string) => void;
    onerror: (error: unknown) => void;
  } = $props();

  let list = $state<HTMLElement | null>(null);
  const closable = $derived(tabs.tabs.length > 1);

  $effect(() => {
    void tabs.activeTabId;
    void tabs.tabs.length;
    tick().then(() =>
      list
        ?.querySelector('[role="tab"][data-state="active"]')
        ?.scrollIntoView({ block: "nearest", inline: "nearest" }),
    );
  });

  function select(tabId: string) {
    if (tabId === tabs.activeTabId) return;
    onselect(tabId);
    invoke("switch_site_tab", { tabId }).catch(onerror);
  }

  function close(tabId: string) {
    if (closable) invoke("close_site_tab", { tabId }).catch(onerror);
  }
</script>

<UnderlineTabs.Root
  bind:value={() => tabs.activeTabId, select}
  activationMode="manual"
  class="h-full min-w-0 gap-0"
>
  <UnderlineTabs.List
    bind:ref={list}
    class="h-full"
    aria-label={t("titlebar.tabs", { site })}
    onwheel={(event) => {
      event.currentTarget.scrollLeft += event.deltaX || event.deltaY;
    }}
  >
    {#each tabs.tabs as tab (tab.id)}
      <UnderlineTabs.Trigger
        value={tab.id}
        class={cn("h-full max-w-[180px] text-xs", closable && "pr-7")}
        title={`${tab.title}\n${tab.url}`}
        aria-busy={tab.loading || undefined}
        aria-keyshortcuts={closable ? "Delete" : undefined}
        onkeydown={(event) => {
          if (event.key === "Delete") close(tab.id);
        }}
        onauxclick={(event) => {
          if (event.button === 1) close(tab.id);
        }}
      >
        {#if tab.loading}<LoaderIcon class="text-dock-accent size-3 animate-spin" />{/if}
        <span class="truncate">{tab.label}</span>
        {#snippet action()}
          {#if closable}
            <!-- Out of the Tab order: with the keyboard, Delete on the tab closes it. -->
            <button
              type="button"
              tabindex={-1}
              class="text-muted-foreground hover:text-foreground hover:bg-foreground/10 absolute top-1/2 right-1.5 z-3 flex size-4.5 -translate-y-1/2 items-center justify-center rounded-sm transition-colors"
              title={t("titlebar.closeTabHint")}
              aria-label={t("titlebar.closeTab", { title: tab.title })}
              onclick={() => close(tab.id)}
            >
              <XIcon class="size-3" />
            </button>
          {/if}
        {/snippet}
      </UnderlineTabs.Trigger>
    {/each}
  </UnderlineTabs.List>
</UnderlineTabs.Root>
<Button
  variant="ghost"
  size="icon-sm"
  class="text-muted-foreground mx-1 size-7 max-md:size-6"
  title={t(tabs.canCreate ? "titlebar.newTabHint" : "titlebar.tabLimit")}
  aria-label={t("titlebar.newTab")}
  aria-keyshortcuts="Control+T"
  disabled={!tabs.canCreate}
  onclick={() => invoke("create_site_tab").catch(onerror)}
>
  <PlusIcon class="size-4" />
</Button>
