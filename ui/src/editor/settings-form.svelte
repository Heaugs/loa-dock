<script lang="ts">
  import { onMount, tick } from "svelte";
  import { toast } from "svelte-sonner";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { LanguageSwitcher } from "$lib/components/ui/language-switcher/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { applyLanguage, fromRust, i18n, LANGUAGES, t } from "$lib/i18n/index.svelte";
  import { isLinux } from "$lib/platform";
  import { invoke, listen, type SettingsState } from "$lib/tauri";
  import { accent } from "./accent.svelte";
  import AppearancePanel from "./appearance-panel.svelte";
  import { Armed } from "./armed.svelte";
  import FormShell from "./form-shell.svelte";
  import { hotkeyFromKey, isHotkeyKeyIgnored } from "./hotkey";
  import type { EditorSession } from "./session.svelte";

  const DEFAULT_HOTKEY = "Ctrl+Shift+L";
  const PRESETS = [
    { seconds: 15, label: "settings.aggressive", hint: "15 s" },
    { seconds: 60, label: "settings.balanced", hint: "60 s" },
    { seconds: 300, label: "settings.relaxed", hint: "5 min" },
  ] as const;

  let {
    state: loaded,
    editorGeneration,
    session,
    close,
  }: {
    state: SettingsState | string | null;
    editorGeneration: number;
    session: EditorSession;
    close: (savedEditorGeneration?: number | null) => void;
  } = $props();

  // The shell remounts this form for every context, so the props only seed it.
  // svelte-ignore state_referenced_locally
  const initial = typeof loaded === "object" ? loaded : null;
  const settings = initial?.settings;
  let tab = $state("general");
  let inactive = $state(settings?.hibernateAfterSecs ?? null);
  let minimized = $state(settings?.minimizedHibernateAfterSecs ?? null);
  let minimizeToTray = $state(settings?.minimizeToTray ?? false);
  let closeToTray = $state(settings?.closeToTray ?? false);
  let startWithWindows = $state(initial?.startWithWindows === true);
  let hotkeyEnabled = $state(Boolean(settings?.globalHotkey));
  let hotkey = $state(settings?.globalHotkey ?? DEFAULT_HOTKEY);
  let hotkeyInput = $state<HTMLElement | null>(null);
  let recording = $state(false);
  /** Modifiers held so far, shown while waiting for the final key. */
  let held = $state("");
  const reset = new Armed();

  const disabled = $derived(!initial || session.busy);
  const hotkeyInvalid = $derived(session.error.startsWith("Invalid global hotkey"));
  const preset = $derived(
    inactive === minimized && PRESETS.some(({ seconds }) => seconds === inactive)
      ? String(inactive)
      : "",
  );

  $effect(() => {
    void tab;
    reset.disarm();
  });

  onMount(() => {
    // svelte-ignore state_referenced_locally
    if (typeof loaded === "string") session.error = loaded;
    // The current hotkey never reaches the page as key events; Rust reports it instead.
    const listener = listen<string | null>("hotkey-pressed", ({ payload }) => {
      if (!recording || !payload) return;
      hotkey = payload;
      held = "";
      clearHotkeyError();
    });
    return () => listener.then((unlisten) => unlisten());
  });

  async function save(form: HTMLFormElement) {
    if (disabled) return;
    const timers = [...form.querySelectorAll<HTMLInputElement>("input[type=number]")];
    for (const input of timers) input.setCustomValidity("");
    if (!form.checkValidity()) {
      tab = "general";
      await tick();
      // The browser writes its own message in the system language.
      for (const input of timers) {
        if (!input.validity.valid) input.setCustomValidity(t("settings.timerInvalid"));
      }
      form.reportValidity();
      return;
    }
    setRecording(false);
    const startup = initial?.startWithWindows ?? null;
    const persist = async () => {
      // A color picked just now may still be waiting for its delayed save.
      await accent.flush();
      await invoke("save_settings", {
        settings: {
          hibernateAfterSecs: inactive,
          minimizedHibernateAfterSecs: minimized,
          minimizeToTray,
          closeToTray,
          globalHotkey: hotkeyEnabled ? hotkey : null,
        },
        startWithWindows:
          startup !== null && startWithWindows !== startup ? startWithWindows : null,
      });
    };
    if (await session.save(persist, editorGeneration, close)) return;
    if (hotkeyInvalid) {
      tab = "general";
      await tick();
      hotkeyInput?.focus();
    }
  }

  /** Rust closes this WebView when it opens the first default website. */
  function resetWebsites() {
    if (!reset.confirm()) return;
    session.run(async () => {
      await accent.flush();
      await invoke("reset_default_apps");
    });
  }

  /** Shown and saved at once, without waiting for Save. */
  async function setLanguage(language: string) {
    const previous = i18n.language;
    applyLanguage(language);
    try {
      await invoke("set_language", { language });
    } catch (error) {
      if (i18n.language === language) applyLanguage(previous);
      toast.error(fromRust(error));
    }
  }

  function setRecording(value: boolean) {
    held = "";
    if (recording === value) return;
    recording = value;
    invoke("set_hotkey_recording", { recording: value });
  }

  function onHotkeyKey(event: KeyboardEvent) {
    if (!recording || isHotkeyKeyIgnored(event)) return;
    event.preventDefault();
    // Releasing the keys of a finished combination changes nothing.
    if (event.type === "keyup" && !held) return;
    const result = hotkeyFromKey(event);
    held = result.held;
    if (!result.hotkey) return;
    hotkey = result.hotkey;
    clearHotkeyError();
  }

  function clearHotkeyError() {
    if (hotkeyInvalid) session.error = "";
  }
</script>

{#snippet toggle(
  id: string,
  label: string,
  description: string,
  get: () => boolean,
  set: (value: boolean) => void,
  unavailable = false,
)}
  <Field.Field orientation="horizontal" data-disabled={disabled || unavailable || undefined}>
    <Field.Content>
      <Field.Label for={id}>{label}</Field.Label>
      {#if description}<Field.Description>{description}</Field.Description>{/if}
    </Field.Content>
    <Switch {id} disabled={disabled || unavailable} bind:checked={get, set} />
  </Field.Field>
{/snippet}

<FormShell
  title={t("settings.title")}
  description={t(isLinux ? "settings.descriptionLinux" : "settings.description")}
  tabs={[
    { value: "general", label: t("settings.general") },
    { value: "appearance", label: t("settings.appearance") },
  ]}
  bind:tab
  {session}
  saveLabel={t("common.save")}
  saveDisabled={!initial}
  {close}
  onsubmit={save}
>
  <Tabs.Content value="general" class="data-active:animate-reveal flex-none">
    <div class="flex flex-col gap-3">
    <Card.Root size="sm">
      <Card.Header>
        <Card.Title id="language-label">{t("settings.language")}</Card.Title>
        <Card.Description id="language-hint">{t("settings.languageHint")}</Card.Description>
        <Card.Action>
          <LanguageSwitcher
            id="language-switcher"
            aria-labelledby="language-label language-switcher"
            aria-describedby="language-hint"
            languages={LANGUAGES}
            disabled={session.busy}
            bind:value={() => i18n.language, setLanguage}
          />
        </Card.Action>
      </Card.Header>
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header>
        <Card.Title>{t("settings.sleepTimers")}</Card.Title>
        <Card.Description>{t("settings.sleepTimersHint")}</Card.Description>
      </Card.Header>
      <Card.Content>
        <Field.Group class="gap-4">
          <ToggleGroup.Root
            type="single"
            variant="outline"
            class="w-full"
            aria-label={t("settings.presets")}
            {disabled}
            bind:value={
              () => preset,
              (value) => {
                if (value) inactive = minimized = Number(value);
              }
            }
          >
            {#each PRESETS as { seconds, label, hint } (seconds)}
              <ToggleGroup.Item value={String(seconds)} class="flex-1">
                {t(label)}<span class="text-muted-foreground text-xs font-normal">{hint}</span>
              </ToggleGroup.Item>
            {/each}
          </ToggleGroup.Root>
          <div class="grid grid-cols-2 gap-3">
            <Field.Field>
              <Field.Label for="inactive-seconds">{t("settings.inactive")}</Field.Label>
              <Input
                id="inactive-seconds"
                type="number"
                min="0"
                max="86400"
                step="1"
                required
                aria-describedby="timer-hint"
                {disabled}
                bind:value={inactive}
              />
            </Field.Field>
            <Field.Field>
              <Field.Label for="minimized-seconds">{t("settings.minimized")}</Field.Label>
              <Input
                id="minimized-seconds"
                type="number"
                min="0"
                max="86400"
                step="1"
                required
                aria-describedby="timer-hint"
                {disabled}
                bind:value={minimized}
              />
            </Field.Field>
          </div>
          <Field.Description id="timer-hint">
            {t("settings.timerHint")}
          </Field.Description>
        </Field.Group>
      </Card.Content>
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header><Card.Title>{t(isLinux ? "settings.system" : "settings.windows")}</Card.Title></Card.Header>
      <Card.Content>
        <Field.Group class="gap-4">
          {@render toggle(
            "minimize-to-tray",
            t("settings.minimizeToTray"),
            "",
            () => minimizeToTray,
            (value) => (minimizeToTray = value),
          )}
          {@render toggle(
            "close-to-tray",
            t("settings.closeToTray"),
            "",
            () => closeToTray,
            (value) => (closeToTray = value),
          )}
          {@render toggle(
            "start-with-windows",
            t(isLinux ? "settings.startAtLogin" : "settings.startWithWindows"),
            fromRust(initial?.startupError ?? ""),
            () => startWithWindows,
            (value) => (startWithWindows = value),
            initial?.startWithWindows === null,
          )}
        </Field.Group>
      </Card.Content>
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header>
        <Card.Title>{t("settings.hotkey")}</Card.Title>
        {#if isLinux}
          <Card.Description>{t("settings.hotkeyWindowsOnly")}</Card.Description>
        {/if}
      </Card.Header>
      {#if !isLinux}
      <Card.Content>
        <Field.Group class="gap-4">
          {@render toggle(
            "hotkey-enabled",
            t("settings.hotkeyToggle"),
            "",
            () => hotkeyEnabled,
            (value) => {
              hotkeyEnabled = value;
              clearHotkeyError();
            },
          )}
          <Field.Field data-invalid={hotkeyInvalid || undefined}>
            <Field.Label for="global-hotkey">{t("settings.shortcut")}</Field.Label>
            <Input
              id="global-hotkey"
              bind:ref={hotkeyInput}
              value={held || hotkey}
              readonly
              class="cursor-pointer font-mono"
              aria-describedby="hotkey-hint"
              disabled={disabled || !hotkeyEnabled}
              aria-invalid={hotkeyInvalid}
              onfocus={() => setRecording(true)}
              onblur={() => setRecording(false)}
              onkeydown={onHotkeyKey}
              onkeyup={onHotkeyKey}
            />
            <Field.Description id="hotkey-hint">
              {t(recording ? "settings.shortcutRecording" : "settings.shortcutHint")}
            </Field.Description>
          </Field.Field>
        </Field.Group>
      </Card.Content>
      {/if}
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header>
        <Card.Title>{t("settings.websites")}</Card.Title>
        <Card.Description id="reset-hint">{t("settings.resetHint")}</Card.Description>
      </Card.Header>
      <Card.Content>
        <Button
          variant={reset.active ? "destructive" : "outline"}
          size="sm"
          class="self-start"
          {disabled}
          aria-describedby="reset-hint"
          onclick={resetWebsites}
          onblur={() => reset.disarm()}
          >{t(reset.active ? "settings.resetConfirm" : "settings.reset")}</Button
        >
        <span class="sr-only" role="status">
          {reset.active ? t("common.confirmAgain", { action: t("settings.resetConfirm") }) : ""}
        </span>
      </Card.Content>
    </Card.Root>
    </div>
  </Tabs.Content>

  <Tabs.Content value="appearance" class="data-active:animate-reveal flex-none">
    <div class="flex flex-col gap-3">
    <AppearancePanel />
    </div>
  </Tabs.Content>
</FormShell>
