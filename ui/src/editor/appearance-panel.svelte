<!-- Changes here apply to every chrome WebView at once and do not wait for Save. -->
<script lang="ts">
  import { setMode, userPrefersMode } from "mode-watcher";
  import MonitorIcon from "@lucide/svelte/icons/monitor";
  import MoonIcon from "@lucide/svelte/icons/moon";
  import SunIcon from "@lucide/svelte/icons/sun";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import { ColorPicker } from "$lib/components/ui/color-picker/index.js";
  import * as Popover from "$lib/components/ui/popover/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { ACCENT_PRESETS, DEFAULT_ACCENT } from "$lib/theme";
  import { accent } from "./accent.svelte";
</script>

<Card.Root size="sm">
  <Card.Header>
    <Card.Title>{t("appearance.theme")}</Card.Title>
    <Card.Description>{t("appearance.themeHint")}</Card.Description>
  </Card.Header>
  <Card.Content>
    <ToggleGroup.Root
      type="single"
      variant="outline"
      aria-label={t("appearance.theme")}
      bind:value={
        () => userPrefersMode.current,
        (value) => {
          if (value === "light" || value === "dark" || value === "system") setMode(value);
        }
      }
    >
      <ToggleGroup.Item value="light"><SunIcon data-icon="inline-start" />{t("appearance.light")}</ToggleGroup.Item>
      <ToggleGroup.Item value="dark"><MoonIcon data-icon="inline-start" />{t("appearance.dark")}</ToggleGroup.Item>
      <ToggleGroup.Item value="system">
        <MonitorIcon data-icon="inline-start" />{t("appearance.system")}
      </ToggleGroup.Item>
    </ToggleGroup.Root>
  </Card.Content>
</Card.Root>

<Card.Root size="sm">
  <Card.Header>
    <Card.Title>{t("appearance.highlight")}</Card.Title>
    <Card.Description>{t("appearance.highlightHint")}</Card.Description>
  </Card.Header>
  <Card.Content class="flex-row flex-wrap gap-2">
    <Popover.Root>
      <Popover.Trigger>
        {#snippet child({ props })}
          <Button variant="outline" {...props} aria-label={t("appearance.pick")}>
            <span class="bg-dock-accent size-4 rounded-sm" data-icon="inline-start"></span>
            <span class="font-mono">{accent.current}</span>
          </Button>
        {/snippet}
      </Popover.Trigger>
      <Popover.Content align="start" class="w-64">
        <ColorPicker
          value={accent.current}
          presets={ACCENT_PRESETS.map(({ label, value }) => ({ name: t(label), value }))}
          onValueChange={(color) => accent.set(color)}
        />
      </Popover.Content>
    </Popover.Root>
    <Button
      variant="ghost"
      disabled={accent.current === DEFAULT_ACCENT}
      onclick={() => accent.set(DEFAULT_ACCENT)}>{t("common.reset")}</Button
    >
  </Card.Content>
</Card.Root>
