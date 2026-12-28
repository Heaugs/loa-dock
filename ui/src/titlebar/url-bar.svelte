<!--
  Back, forward, reload and the editable address of the active sub-tab. Rust validates what is typed and only opens
  http:// and https:// addresses; a rejected one stays in the field with the reason as its tooltip.
-->
<script lang="ts">
  import ArrowLeftIcon from "@lucide/svelte/icons/arrow-left";
  import ArrowRightIcon from "@lucide/svelte/icons/arrow-right";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import GlobeIcon from "@lucide/svelte/icons/globe";
  import LockIcon from "@lucide/svelte/icons/lock";
  import RotateIcon from "@lucide/svelte/icons/rotate-cw";
  import { Button } from "$lib/components/ui/button/index.js";
  import { fromRust, t } from "$lib/i18n/index.svelte";
  import { invoke } from "$lib/tauri";
  import { cn } from "$lib/utils.js";

  let {
    url,
    tabId,
    canGoBack,
    canGoForward,
    loading,
    announce,
  }: {
    url: string;
    tabId: string;
    canGoBack: boolean;
    canGoForward: boolean;
    loading: boolean;
    announce: (message: string) => void;
  } = $props();

  let input = $state<HTMLInputElement | null>(null);
  /** Text being edited; null while the field shows the page's own address. */
  let draft = $state<string | null>(null);
  let error = $state.raw<unknown>(null);
  let copyStatus = $state<"titlebar.copyUrl" | "common.copied" | "common.copyFailed">("titlebar.copyUrl");
  let copyTimer: ReturnType<typeof setTimeout>;

  const shown = $derived(draft ?? url.replace(/^https?:\/\//, "").replace(/^([^/?#]+)\/$/, "$1"));
  const invalid = $derived(error !== null);

  $effect(() => {
    void tabId;
    input?.blur();
    clearTimeout(copyTimer);
    copyStatus = "titlebar.copyUrl";
  });

  /** Also bound to Ctrl+L, which Rust forwards from any WebView. */
  export function focus() {
    draft ??= url;
    input?.focus();
    // The full address replaces the shortened one first.
    requestAnimationFrame(() => input?.select());
  }

  /** The whole pill acts as the field, icon included. */
  function onPillMouseDown(event: MouseEvent) {
    const target = event.target as Element;
    if (event.button !== 0 || target.closest("button")) return;
    const editing = document.activeElement === input;
    // The first click selects everything; later ones place the caret.
    if (editing && target === input) return;
    event.preventDefault();
    if (!editing) focus();
  }

  function reset() {
    draft = null;
    error = null;
    // Leaving the window blurs the field but keeps it as the active element.
    input?.blur();
  }

  async function submit() {
    if (draft === null) return;
    try {
      await invoke("navigate_active_tab", { url: draft });
      reset();
    } catch (reason) {
      error = reason;
      announce(fromRust(reason));
    }
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === "Enter") submit();
    else if (event.key === "Escape") reset();
  }

  async function copyUrl() {
    const id = tabId;
    const copied = await invoke<boolean>("copy_active_app_url").catch(() => false);
    const status = copied ? "common.copied" : "common.copyFailed";
    announce(t(status));
    if (id !== tabId) return;
    clearTimeout(copyTimer);
    copyStatus = status;
    copyTimer = setTimeout(() => (copyStatus = "titlebar.copyUrl"), 1600);
  }
</script>

<!-- Tabs scroll, so they give up their space first. Tiny windows drop reload, which the sidebar also has. -->
<div
  class="flex min-w-0 shrink-0 items-center gap-0.5"
  role="group"
  aria-label={t("titlebar.navigation")}
>
  <Button
    variant="ghost"
    size="icon-sm"
    class="text-muted-foreground size-7 max-md:size-6"
    title={t("titlebar.backHint")}
    aria-label={t("titlebar.back")}
    disabled={!canGoBack}
    onclick={() => invoke("go_back_active_tab")}
  >
    <ArrowLeftIcon class="size-4" />
  </Button>
  <Button
    variant="ghost"
    size="icon-sm"
    class="text-muted-foreground size-7 max-md:size-6"
    title={t("titlebar.forwardHint")}
    aria-label={t("titlebar.forward")}
    disabled={!canGoForward}
    onclick={() => invoke("go_forward_active_tab")}
  >
    <ArrowRightIcon class="size-4" />
  </Button>
  <Button
    variant="ghost"
    size="icon-sm"
    class="text-muted-foreground size-7 max-md:size-6 max-[30rem]:hidden"
    title={t("sidebar.reloadHint")}
    aria-label={t("sidebar.reload")}
    aria-busy={loading}
    onclick={() => invoke("reload_active_tab")}
  >
    <RotateIcon class={cn("size-4", loading && "text-dock-accent animate-spin")} />
  </Button>
  <div
    class={cn(
      "bg-muted/60 has-[input:focus]:border-ring has-[input:focus]:ring-ring/40 has-[input:focus]:bg-background ml-1 flex h-7 w-60 min-w-0 items-center gap-1.5 overflow-hidden rounded-full border pr-0.5 pl-2.5 transition-[width,background-color,border-color,box-shadow] duration-200 ease-out has-[input:focus]:w-96 has-[input:focus]:ring-2 max-lg:w-44 max-lg:has-[input:focus]:w-72 max-md:w-32 max-md:has-[input:focus]:w-48 max-[30rem]:w-24 max-[30rem]:has-[input:focus]:w-32",
      invalid && "border-destructive! ring-destructive/30!",
    )}
    data-slot="input-group"
    data-no-drag
    role="presentation"
    onmousedown={onPillMouseDown}
  >
    {#if url.startsWith("https://")}
      <LockIcon class="text-muted-foreground size-3 shrink-0" aria-hidden="true" />
    {:else}
      <GlobeIcon class="text-muted-foreground size-3 shrink-0" aria-hidden="true" />
    {/if}
    <input
      bind:this={input}
      type="text"
      inputmode="url"
      class="placeholder:text-muted-foreground h-full min-w-0 flex-1 cursor-text truncate bg-transparent text-xs outline-none select-text"
      value={shown}
      title={invalid ? fromRust(error) : draft === null ? url : t("titlebar.addressHint")}
      placeholder={t("titlebar.addressHint")}
      aria-label={t("titlebar.address")}
      aria-invalid={invalid || undefined}
      aria-keyshortcuts="Control+L"
      autocomplete="off"
      autocapitalize="off"
      spellcheck={false}
      onfocus={() => (draft ??= url)}
      oninput={(event) => {
        draft = event.currentTarget.value;
        error = null;
      }}
      onblur={reset}
      onkeydown={onKeydown}
    />
    <Button
      variant="ghost"
      size="xs"
      class={cn(
        "text-muted-foreground h-5.5 min-w-5.5 rounded-full px-1",
        copyStatus === "common.copied" && "text-success px-2",
        copyStatus === "common.copyFailed" && "text-destructive px-2",
      )}
      title={t("titlebar.copyUrlLabel")}
      aria-label={t("titlebar.copyUrlLabel")}
      onclick={copyUrl}
    >
      {#if copyStatus === "titlebar.copyUrl"}
        <CopyIcon class="size-3" />
      {:else}
        <span class="animate-pop-in">{t(copyStatus)}</span>
      {/if}
    </Button>
  </div>
</div>
