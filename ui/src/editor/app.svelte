<!--
  Overlay shell for the on-demand `app-editor` WebView, which Rust creates parked off-screen and destroys on
  close. Order matters: load context -> paint the page snapshot -> `overlay_ready` (Rust reveals the view)
  -> slide the sheet in. Closing plays the exit first and only then asks Rust to destroy the WebView.
-->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ModeWatcher } from "mode-watcher";
  import * as Sheet from "$lib/components/ui/sheet/index.js";
  import { Toaster } from "$lib/components/ui/sonner/index.js";
  import { applyLanguage, t } from "$lib/i18n/index.svelte";
  import { invoke, listen, type EditorContext, type SettingsState } from "$lib/tauri";
  import { applyAccent } from "$lib/theme";
  import { cn } from "$lib/utils.js";
  import { accent } from "./accent.svelte";
  import { EditorSession } from "./session.svelte";
  import SettingsForm from "./settings-form.svelte";
  import WebsiteForm from "./website-form.svelte";

  const BACKDROP_WAIT_MS = 135;
  const EXIT_FALLBACK_MS = 300;

  let view = $state.raw<{
    context: EditorContext;
    settings: SettingsState | string | null;
  } | null>(null);
  let session = $state.raw(new EditorSession());
  let open = $state(false);
  let backdropUrl = $state<string | null>(null);
  let backdropReady = $state(false);

  $effect(() => {
    document.title = t(
      !view || view.context.settings
        ? "settings.title"
        : view.context.app
          ? "website.editTitle"
          : "website.addTitle",
    );
  });

  let contextRequest = 0;
  let overlayGeneration = 0;
  let clearedGeneration = 0;
  let backdropWait = Promise.resolve();
  let finishBackdropWait: (() => void) | null = null;
  let exitTimer: ReturnType<typeof setTimeout>;

  function waitForBackdrop() {
    finishBackdropWait?.();
    backdropWait = new Promise((resolve) => {
      const finish = () => {
        clearTimeout(timer);
        finishBackdropWait = null;
        resolve();
      };
      const timer = setTimeout(finish, BACKDROP_WAIT_MS);
      finishBackdropWait = finish;
    });
  }

  function clearBackdrop() {
    if (!backdropUrl) return;
    URL.revokeObjectURL(backdropUrl);
    backdropUrl = null;
    backdropReady = false;
  }

  function discardBackdrop(generation: number, keepPainted = false) {
    if (!Number.isSafeInteger(generation)) return;
    clearedGeneration = Math.max(clearedGeneration, generation);
    if (overlayGeneration <= clearedGeneration) {
      overlayGeneration = 0;
      finishBackdropWait?.();
      if (!keepPainted) clearBackdrop();
    }
  }

  async function loadBackdrop(generation: number) {
    const stale = () => !generation || generation !== overlayGeneration;
    if (stale() || backdropUrl) return;
    const bytes = await invoke<ArrayBuffer | null>("get_overlay_backdrop", {
      overlayGeneration: generation,
    }).catch(() => null);
    if (!bytes || stale() || backdropUrl) return;
    const data = new Uint8Array(bytes);
    if (!data.byteLength) return;

    const url = URL.createObjectURL(new Blob([data], { type: "image/jpeg" }));
    backdropUrl = url;
    const image = new Image();
    image.src = url;
    const decoded = await image.decode().then(
      () => true,
      () => false,
    );
    if (backdropUrl !== url || stale()) return;
    if (decoded) backdropReady = true;
    else clearBackdrop();
    await tick();
    finishBackdropWait?.();
  }

  async function loadContext() {
    const request = ++contextRequest;
    const context = await invoke<EditorContext | null>("get_editor_context");
    if (!context || request !== contextRequest || context.overlayGeneration <= clearedGeneration) {
      return;
    }
    if (context.overlayGeneration !== overlayGeneration) {
      clearBackdrop();
      overlayGeneration = context.overlayGeneration;
      waitForBackdrop();
      loadBackdrop(overlayGeneration);
    }
    applyAccent(context.accentColor);
    applyLanguage(context.language);
    accent.reset(context.accentColor);
    const settings = context.settings
      ? await invoke<SettingsState>("get_settings_state").catch(String)
      : null;
    const current = () =>
      request === contextRequest && context.overlayGeneration === overlayGeneration;
    if (!current()) return;
    clearTimeout(exitTimer);
    session = new EditorSession();
    view = { context, settings };

    await backdropWait;
    if (!current()) return;
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve)),
    );
    if (!current()) return;
    await invoke("overlay_ready", {
      overlayGeneration: context.overlayGeneration,
      editorGeneration: context.editorGeneration,
    }).catch(() => {});
    if (current()) open = true;
  }

  /**
   * Pass the generation after a save, while the session is still busy; Rust finishes a pending website save
   * once the WebView is gone.
   */
  function close(savedEditorGeneration: number | null = null) {
    if (!session.beginClose(savedEditorGeneration)) return;
    ++contextRequest;
    discardBackdrop(overlayGeneration, true);
    exitTimer = setTimeout(finishClose, EXIT_FALLBACK_MS);
    if (open) open = false;
    else finishClose();
  }

  async function finishClose() {
    const closing = session.takeClose();
    if (!closing) return;
    clearTimeout(exitTimer);
    await accent.flush();
    invoke("close_app_editor", closing).catch(() => {});
  }

  function dismiss(event: Event) {
    event.preventDefault();
    if ((event.target as Element | null)?.closest?.("[data-sonner-toaster]")) return;
    if (session.canDismiss(t("css.unsaved"))) close();
  }

  onMount(async () => {
    window.addEventListener("pagehide", () => {
      ++contextRequest;
      discardBackdrop(overlayGeneration);
    });
    window.chrome?.webview?.addEventListener("message", (event) => {
      const { data } = event as MessageEvent<{ event?: string; generation: number } | null>;
      if (data?.event === "overlay-backdrop-ready") loadBackdrop(data.generation);
      else if (data?.event === "overlay-backdrop-cleared") discardBackdrop(data.generation);
    });
    await listen("editor-context-changed", () => loadContext().catch(() => {}));
    await loadContext();
  });
</script>

<ModeWatcher defaultMode="dark" disableHeadScriptInjection disableTransitions={false} />
<Toaster position="bottom-right" containerAriaLabel={t("common.notifications")} />

<!-- Same snapshot twice: fading only the blurred copy dissolves to and from the real page. -->
{#if backdropUrl && backdropReady}
  <img src={backdropUrl} alt="" draggable="false" class="fixed inset-0 size-full object-cover" />
  <img
    src={backdropUrl}
    alt=""
    draggable="false"
    class={cn(
      "fixed inset-0 size-full scale-[1.04] object-cover blur-md transition-opacity duration-180",
      !open && "opacity-0",
    )}
  />
{/if}

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape" && !open) dismiss(event);
  }}
/>

<Sheet.Root {open} onOpenChangeComplete={(isOpen) => !isOpen && finishClose()}>
  {#if view}
    <Sheet.Content
      side="left"
      class="gap-0 data-[side=left]:w-full data-[side=left]:sm:max-w-[600px]"
      showCloseButton={false}
      preventScroll={false}
      onOpenAutoFocus={(event) => event.preventDefault()}
      onCloseAutoFocus={(event) => event.preventDefault()}
      onEscapeKeydown={dismiss}
      onInteractOutside={dismiss}
    >
      {#key view}
        {#if view.context.settings}
          <SettingsForm
            state={view.settings}
            editorGeneration={view.context.editorGeneration}
            {session}
            {close}
          />
        {:else}
          <WebsiteForm context={view.context} {session} {close} />
        {/if}
      {/key}
    </Sheet.Content>
  {/if}
</Sheet.Root>
