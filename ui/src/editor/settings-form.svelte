<script lang="ts">
  import { onMount, tick } from "svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Field from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { invoke, listen, type SettingsState } from "$lib/tauri";
  import AppearancePanel from "./appearance-panel.svelte";
  import FormShell from "./form-shell.svelte";
  import { hotkeyFromKey, isHotkeyKeyIgnored } from "./hotkey";
  import type { EditorSession } from "./session.svelte";

  const DEFAULT_HOTKEY = "Ctrl+Shift+L";
  const PRESETS = [
    { seconds: 15, label: "Aggressive", hint: "15 s" },
    { seconds: 60, label: "Balanced", hint: "60 s" },
    { seconds: 300, label: "Relaxed", hint: "5 min" },
  ];

  let {
    state: loaded,
    session,
    close,
  }: { state: SettingsState | string | null; session: EditorSession; close: () => void } = $props();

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

  const disabled = $derived(!initial || session.busy);
  const hotkeyInvalid = $derived(session.error.startsWith("Invalid global hotkey"));
  const preset = $derived(
    inactive === minimized && PRESETS.some(({ seconds }) => seconds === inactive)
      ? String(inactive)
      : "",
  );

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
    if (!form.checkValidity()) {
      tab = "general";
      await tick();
      form.reportValidity();
      return;
    }
    session.error = "";
    session.busy = true;
    setRecording(false);
    const startup = initial?.startWithWindows ?? null;
    try {
      // Rust closes this WebView after a successful save.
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
    } catch (error) {
      session.busy = false;
      session.error = String(error);
      if (session.error.startsWith("Invalid global hotkey")) {
        tab = "general";
        await tick();
        hotkeyInput?.focus();
      }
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
  title="Settings"
  description="Sleep timers, Windows behavior and appearance"
  tabs={[
    { value: "general", label: "General" },
    { value: "appearance", label: "Appearance" },
  ]}
  bind:tab
  {session}
  saveLabel="Save"
  saveDisabled={!initial}
  {close}
  onsubmit={save}
>
  <Tabs.Content value="general" class="data-active:animate-reveal flex-none">
    <div class="flex flex-col gap-3">
    <Card.Root size="sm">
      <Card.Header>
        <Card.Title>Sleep timers</Card.Title>
        <Card.Description>How long a background tab stays loaded before it frees its memory.</Card.Description>
      </Card.Header>
      <Card.Content>
        <Field.Group class="gap-4">
          <ToggleGroup.Root
            type="single"
            variant="outline"
            class="w-full"
            aria-label="Sleep timer presets"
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
                {label}<span class="text-muted-foreground text-xs font-normal">{hint}</span>
              </ToggleGroup.Item>
            {/each}
          </ToggleGroup.Root>
          <div class="grid grid-cols-2 gap-3">
            <Field.Field>
              <Field.Label for="inactive-seconds">Inactive tabs (s)</Field.Label>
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
              <Field.Label for="minimized-seconds">Minimized or in tray (s)</Field.Label>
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
            Use 0 to sleep immediately. Maximum 86,400 seconds (24 hours).
          </Field.Description>
        </Field.Group>
      </Card.Content>
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header><Card.Title>Windows behavior</Card.Title></Card.Header>
      <Card.Content>
        <Field.Group class="gap-4">
          {@render toggle(
            "minimize-to-tray",
            "Minimize to system tray",
            "",
            () => minimizeToTray,
            (value) => (minimizeToTray = value),
          )}
          {@render toggle(
            "close-to-tray",
            "Close button hides to system tray",
            "",
            () => closeToTray,
            (value) => (closeToTray = value),
          )}
          {@render toggle(
            "start-with-windows",
            "Start with Windows",
            initial?.startupError ?? "",
            () => startWithWindows,
            (value) => (startWithWindows = value),
            initial?.startWithWindows === null,
          )}
        </Field.Group>
      </Card.Content>
    </Card.Root>

    <Card.Root size="sm">
      <Card.Header><Card.Title>Global hotkey</Card.Title></Card.Header>
      <Card.Content>
        <Field.Group class="gap-4">
          {@render toggle(
            "hotkey-enabled",
            "Show or hide LOA Dock from anywhere",
            "",
            () => hotkeyEnabled,
            (value) => {
              hotkeyEnabled = value;
              clearHotkeyError();
            },
          )}
          <Field.Field data-invalid={hotkeyInvalid || undefined}>
            <Field.Label for="global-hotkey">Shortcut</Field.Label>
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
              {recording
                ? "Press Ctrl, Alt or Win with a letter, number, F1–F12, Space, Tab or `."
                : "Click the field, then press the keys you want."}
            </Field.Description>
          </Field.Field>
        </Field.Group>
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
