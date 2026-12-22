<script lang="ts">
  import { setMode, userPrefersMode } from "mode-watcher";
  import MonitorIcon from "@lucide/svelte/icons/monitor";
  import MoonIcon from "@lucide/svelte/icons/moon";
  import SunIcon from "@lucide/svelte/icons/sun";
  import { Button } from "$lib/components/ui/button/index.js";
  import { cn } from "$lib/utils.js";

  const modes = [
    { value: "light", label: "Light", Icon: SunIcon },
    { value: "dark", label: "Dark", Icon: MoonIcon },
    { value: "system", label: "System", Icon: MonitorIcon },
  ] as const;

  const index = $derived(modes.findIndex((mode) => mode.value === userPrefersMode.current));
  const next = $derived(modes[(index + 1) % modes.length]);
  const hint = $derived(`Theme: ${modes[index]?.label}. Switch to ${next.label}`);
</script>

<Button
  variant="ghost"
  size="icon-xs"
  class="text-muted-foreground relative overflow-hidden"
  title={hint}
  aria-label={hint}
  onclick={() => setMode(next.value)}
>
  {#each modes as { value, Icon }, i (value)}
    <Icon
      class={cn(
        "absolute size-3.5 transition-[transform,opacity] duration-200 ease-out",
        i !== index && "scale-50 rotate-90 opacity-0",
      )}
    />
  {/each}
</Button>
