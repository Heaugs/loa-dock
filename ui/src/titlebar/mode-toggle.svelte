<script lang="ts">
  import { mode, toggleMode } from "mode-watcher";
  import MoonIcon from "@lucide/svelte/icons/moon";
  import SunIcon from "@lucide/svelte/icons/sun";
  import { Button } from "$lib/components/ui/button/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { cn } from "$lib/utils.js";

  // `mode` is the visible theme, so one click also flips correctly from the System setting.
  const dark = $derived(mode.current !== "light");
  const hint = $derived(t(dark ? "titlebar.lightTheme" : "titlebar.darkTheme"));
  const icon = "absolute size-4 transition-[transform,opacity] duration-200 ease-out";
</script>

<Button
  variant="ghost"
  size="icon-sm"
  class="text-muted-foreground relative size-7 overflow-hidden max-md:size-6"
  title={hint}
  aria-label={hint}
  onclick={() => toggleMode()}
>
  <SunIcon class={cn(icon, dark && "scale-50 rotate-90 opacity-0")} />
  <MoonIcon class={cn(icon, !dark && "scale-50 rotate-90 opacity-0")} />
</Button>
