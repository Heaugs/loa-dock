<!-- Add or edit one website: identity, icon, auto-sync files and custom CSS, saved together by `save_app_entry`. -->
<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { toast } from "svelte-sonner";
  import ImagePlusIcon from "@lucide/svelte/icons/image-plus";
  import LoaderIcon from "@lucide/svelte/icons/loader-circle";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import { invoke, listen, type EditorContext } from "$lib/tauri";
  import { cn } from "$lib/utils.js";
  import AppearancePanel from "./appearance-panel.svelte";
  import FormShell from "./form-shell.svelte";
  import { addReadFiles, httpsOrigin, NERIA_ORIGIN, parseUrl, websiteTabs } from "./read-files";
  import type { EditorSession } from "./session.svelte";
  import SyncPanel from "./sync-panel.svelte";

  const MAX_UPLOAD_BYTES = 2 * 1024 * 1024;
  const MAX_CSS_BYTES = 64 * 1024;
  const AUTO_FETCH_DELAY_MS = 650;

  interface IconResult {
    icon: string;
    previewUrl: string;
  }

  let {
    context,
    session,
    close,
  }: {
    context: EditorContext;
    session: EditorSession;
    close: (savedEditorGeneration?: number | null) => void;
  } = $props();

  // The shell remounts this form for every context, so the props only seed it.
  // svelte-ignore state_referenced_locally
  const { app, editorGeneration, canDelete, loaLogsSync, previewUrl } = context;
  // Textareas normalize line endings, so do the same before comparing.
  const savedCss = (app?.customCss ?? "").replace(/\r\n?/g, "\n");

  let tab = $state("app");
  let url = $state(app?.url ?? "");
  let name = $state(app?.name ?? "");
  let keepAlive = $state(Boolean(app?.keepAlive));
  let css = $state(savedCss);
  let cssOpened = $state(false);
  let files = $state.raw(app?.persistentReadFiles ?? []);
  let icon = $state.raw<IconResult>({ icon: app?.icon ?? "", previewUrl: previewUrl ?? "" });
  let iconManual = $state(Boolean(app?.icon));
  let iconStatus = $state(
    app ? (app.icon ? "Current icon" : "Using initials") : "Fetches icon directly from site",
  );
  let iconBusy = $state(false);
  let iconDragging = $state(false);
  let filesDragging = $state(false);
  let armed = $state<"delete" | "reset" | null>(null);
  let urlInput = $state<HTMLInputElement | null>(null);
  let fileInput: HTMLInputElement;
  let lastFetchedUrl = app?.url.trim() ?? "";
  let fetchTimer: ReturnType<typeof setTimeout>;

  const tabs = $derived(websiteTabs(app?.url ?? null, url));
  const syncAvailable = $derived(tabs.some(({ value }) => value === "sync"));
  const initials = $derived.by(() => {
    if (name.trim()) return name.trim().slice(0, 2).toUpperCase();
    const host = parseUrl(url)?.hostname.replace(/^www\./, "");
    return host ? host.slice(0, 2).toUpperCase() : "?";
  });

  $effect(() => {
    if (!tabs.some(({ value }) => value === tab)) tab = "app";
  });
  $effect(() => {
    if (tab === "css") cssOpened = true;
  });
  $effect(() => {
    session.cssDirty = css !== savedCss;
  });

  function looksFetchable(raw: string) {
    if (raw.trim().includes(" ")) return false;
    const parsed = parseUrl(raw);
    return Boolean(parsed && /^https?:$/.test(parsed.protocol) && parsed.hostname.includes("."));
  }

  function fetchIcon(rawUrl: string) {
    return invoke<IconResult>("fetch_website_icon", { url: rawUrl, nameHint: name.trim() || rawUrl });
  }

  async function autoFetchIcon(force: boolean) {
    clearTimeout(fetchTimer);
    const rawUrl = url.trim();
    if (!rawUrl) {
      if (force) session.error = "Enter a website URL first.";
      return;
    }
    if (!force && (iconManual || rawUrl === lastFetchedUrl || !looksFetchable(rawUrl))) return;

    session.error = "";
    iconStatus = "Fetching icon...";
    iconBusy = true;
    try {
      const result = await fetchIcon(rawUrl);
      if (!force && url.trim() !== rawUrl) return;
      icon = result;
      if (force) iconManual = false;
      iconStatus = "Icon fetched from site";
    } catch (error) {
      iconStatus = "No icon found — using initials";
      if (force) session.error = String(error);
    } finally {
      lastFetchedUrl = rawUrl;
      iconBusy = false;
    }
  }

  async function uploadIcon(file: File | undefined) {
    if (!file) return;
    session.error = "";
    if (!/^image\/(png|jpe?g)$/.test(file.type) && !/\.(png|jpe?g)$/i.test(file.name)) {
      session.error = "Only PNG and JPEG images are supported.";
      return;
    }
    if (file.size > MAX_UPLOAD_BYTES) {
      session.error = "Image is too large (maximum 2 MB).";
      return;
    }
    iconStatus = "Saving custom icon...";
    iconBusy = true;
    try {
      const hint = (name.trim() || url.trim() || "custom")
        .replace(/[^a-z0-9]/gi, "-")
        .replace(/^-+|-+$/g, "")
        .slice(0, 24);
      icon = await invoke<IconResult>("upload_custom_icon", await file.arrayBuffer(), {
        headers: { "x-icon-name": hint || "site" },
      });
      iconManual = true;
      iconStatus = "Custom icon uploaded";
    } catch (error) {
      session.error = String(error);
      iconStatus = "Upload failed";
    } finally {
      iconBusy = false;
      fileInput.value = "";
    }
  }

  function useInitials() {
    icon = { icon: "", previewUrl: "" };
    iconManual = true;
    iconStatus = "Using initials";
  }

  function linkFile(command: "link_loa_logs_db" | "pick_persistent_read_file") {
    session.run(async () => {
      const path = await invoke<string | null>(command, { editorGeneration });
      if (!path) return;
      files = addReadFiles(files, [path]);
      toast.success("File linked. Save to apply.");
    });
  }

  function save() {
    clearTimeout(fetchTimer);
    const rawUrl = url.trim();
    if (!rawUrl) {
      tab = "app";
      session.error = "Please enter a website URL.";
      urlInput?.focus();
      return;
    }
    const persist = async () => {
      // Enter can beat the delayed auto-fetch on a new website.
      if (!app && !icon.icon && !iconManual && looksFetchable(rawUrl)) {
        iconStatus = "Fetching icon...";
        icon = await fetchIcon(rawUrl).catch(() => icon);
      }
      await invoke("save_app_entry", {
        existingId: app?.id ?? null,
        name: name.trim(),
        url: rawUrl,
        icon: icon.icon,
        keepAlive,
        editorGeneration,
        persistentReadFiles: httpsOrigin(rawUrl) === NERIA_ORIGIN ? files : [],
        customCss: css,
      });
    };
    session.save(persist, editorGeneration, close);
  }

  async function confirm(action: "delete" | "reset") {
    if (armed !== action) {
      armed = action;
      return;
    }
    const done = await session.run(() =>
      action === "delete"
        ? invoke("delete_app_entry", { id: app?.id })
        : invoke("reset_default_apps"),
    );
    if (!done) armed = null;
  }

  onMount(() => {
    urlInput?.focus();
    urlInput?.select();
    const listeners = [
      listen<{ editorGeneration: number; hovering: boolean }>(
        "editor-drag-state",
        ({ payload }) => {
          if (payload.editorGeneration !== editorGeneration || session.busy) return;
          filesDragging = payload.hovering && syncAvailable;
          if (filesDragging) tab = "sync";
        },
      ),
      listen<{ editorGeneration: number; files: string[] }>(
        "editor-read-files-dropped",
        ({ payload }) => {
          filesDragging = false;
          if (payload.editorGeneration !== editorGeneration || !syncAvailable || session.busy) return;
          tab = "sync";
          files = addReadFiles(files, payload.files);
          if (!payload.files.length) {
            session.error =
              "Drop a regular file using its full Windows path (up to 8 files). System aliases and folders are not supported.";
          }
        },
      ),
    ];
    return () => listeners.forEach((listener) => listener.then((unlisten) => unlisten()));
  });
  onDestroy(() => clearTimeout(fetchTimer));
</script>

<FormShell
  title={app ? "Edit website" : "Add website"}
  description={app ? app.name : "Pin any website to the sidebar"}
  {tabs}
  bind:tab
  {session}
  saveLabel={app ? "Save" : "Add website"}
  {close}
  onsubmit={save}
>
  <Tabs.Content value="app" class="data-active:animate-reveal flex-none">
    <Field.Group class="gap-5">
      <div class="flex items-start gap-3">
        <button
          type="button"
          class={cn(
            "bg-muted group/icon focus-visible:ring-ring/50 relative flex size-15 shrink-0 items-center justify-center overflow-hidden rounded-xl border text-lg font-semibold transition-[transform,border-color] outline-none focus-visible:ring-3 active:scale-95",
            iconDragging && "border-dock-accent",
          )}
          title="Click or drop a PNG/JPEG to set a custom icon"
          aria-label="Website icon preview. Click or drop a PNG or JPEG image to upload a custom icon."
          onclick={() => fileInput.click()}
          ondragover={(event) => {
            event.preventDefault();
            iconDragging = true;
          }}
          ondragleave={() => (iconDragging = false)}
          ondrop={(event) => {
            event.preventDefault();
            iconDragging = false;
            uploadIcon(event.dataTransfer?.files[0]);
          }}
        >
          {#if icon.previewUrl}
            {#key icon.previewUrl}
              <img src={icon.previewUrl} alt="" class="animate-pop-in size-9 object-contain" />
            {/key}
          {:else}
            {initials}
          {/if}
          <span
            class="bg-card/85 absolute inset-0 flex items-center justify-center opacity-0 transition-opacity group-hover/icon:opacity-100"
            aria-hidden="true"
          >
            <ImagePlusIcon class="size-5" />
          </span>
        </button>
        <input
          bind:this={fileInput}
          type="file"
          accept="image/png,image/jpeg,.png,.jpg,.jpeg"
          hidden
          onchange={() => uploadIcon(fileInput.files?.[0])}
        />
        <Field.Field class="gap-2">
          <Field.Label for="url-input">Website URL</Field.Label>
          <Input
            id="url-input"
            type="url"
            bind:ref={() => urlInput, (element) => (urlInput = element as HTMLInputElement | null)}
            bind:value={url}
            placeholder="https://example.com"
            autocomplete="off"
            spellcheck={false}
            oninput={() => {
              clearTimeout(fetchTimer);
              if (!iconManual && looksFetchable(url)) {
                fetchTimer = setTimeout(() => autoFetchIcon(false), AUTO_FETCH_DELAY_MS);
              }
            }}
            onblur={() => autoFetchIcon(false)}
          />
        </Field.Field>
      </div>

      <div class="flex flex-wrap items-center gap-1.5">
        <span
          class="text-muted-foreground flex flex-1 items-center gap-1.5 text-xs"
          aria-live="polite"
        >
          {#if iconBusy}<LoaderIcon class="size-3 animate-spin" />{/if}{iconStatus}
        </span>
        <Button
          variant="outline"
          size="xs"
          disabled={session.busy || iconBusy}
          onclick={() => autoFetchIcon(true)}>Fetch icon</Button
        >
        <Button
          variant="outline"
          size="xs"
          disabled={session.busy || iconBusy}
          onclick={() => fileInput.click()}>Upload PNG/JPG</Button
        >
        {#if icon.previewUrl}
          <Button variant="ghost" size="xs" onclick={useInitials}>Use initials</Button>
        {/if}
      </div>

      <Field.Field class="gap-2">
        <Field.Label for="name-input">
          Display name <span class="text-muted-foreground font-normal">(optional)</span>
        </Field.Label>
        <Input
          id="name-input"
          bind:value={name}
          maxlength={40}
          placeholder="Auto-filled from URL"
          autocomplete="off"
        />
      </Field.Field>

      <Field.Field orientation="horizontal">
        <Field.Content>
          <Field.Label for="keep-alive-input">Keep alive in background</Field.Label>
          <Field.Description>Stays loaded instead of going to sleep. Uses more memory.</Field.Description>
        </Field.Content>
        <Switch id="keep-alive-input" bind:checked={keepAlive} />
      </Field.Field>

      <Card.Root size="sm">
        <Card.Content class="flex-row flex-wrap justify-end gap-2">
          <Button
            variant={armed === "reset" ? "destructive" : "ghost"}
            size="sm"
            disabled={session.busy}
            title="Replace every website in the sidebar with the default list"
            onclick={() => confirm("reset")}
            >{armed === "reset" ? "Confirm reset" : "Reset all to defaults"}</Button
          >
          {#if canDelete}
            <Button
              variant="destructive"
              size="sm"
              disabled={session.busy}
              onclick={() => confirm("delete")}
              >{armed === "delete" ? "Confirm remove" : "Remove website"}</Button
            >
          {/if}
        </Card.Content>
      </Card.Root>
    </Field.Group>
  </Tabs.Content>

  {#if app}
    {#if syncAvailable}
      <Tabs.Content value="sync" class="data-active:animate-reveal flex-none">
        <div class="flex flex-col gap-3">
          <SyncPanel
            bind:files
            sync={loaLogsSync}
            dragging={filesDragging}
            busy={session.busy}
            link={linkFile}
          />
        </div>
      </Tabs.Content>
    {/if}

    <Tabs.Content value="css" class="data-active:animate-reveal min-h-48">
      <div class="flex h-full flex-col gap-2">
        <Field.Label for="custom-css-input">Custom CSS for this website</Field.Label>
        {#if cssOpened}
          <!-- Shiki is the largest chunk, so it loads only when this tab opens. -->
          {#await import("$lib/components/ui/code-editor/css-editor.svelte") then { default: CssEditor }}
            <CssEditor
              id="custom-css-input"
              bind:value={css}
              maxBytes={MAX_CSS_BYTES}
              disabled={session.busy}
              class="flex-1"
              placeholder={".ad-banner { display: none !important; }"}
              aria-describedby="custom-css-hint"
            />
          {/await}
        {/if}
        <p id="custom-css-hint" class="text-muted-foreground text-xs">
          Applied every time this website opens. Use !important if a style does not take effect;
          @import is not supported. Only paste CSS you trust.
        </p>
      </div>
    </Tabs.Content>

    <Tabs.Content value="appearance" class="data-active:animate-reveal flex-none">
      <div class="flex flex-col gap-3"><AppearancePanel /></div>
    </Tabs.Content>
  {/if}
</FormShell>
