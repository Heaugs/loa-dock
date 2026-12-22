<!-- Adapted from shadcn-svelte-extras `language-switcher` (MIT, Copyright (c) 2024 Aidan Bleser). -->
<script lang="ts">
  import { DropdownMenu } from "bits-ui";
  import CheckIcon from "@lucide/svelte/icons/check";
  import GlobeIcon from "@lucide/svelte/icons/globe";
  import { Button, type ButtonVariant } from "$lib/components/ui/button/index.js";
  import { cn } from "$lib/utils.js";

  let {
    languages,
    value = $bindable(""),
    align = "end",
    variant = "outline",
    onChange,
    disabled = false,
    class: className,
    ...rest
  }: {
    languages: { code: string; label: string }[];
    value?: string;
    align?: "start" | "center" | "end";
    variant?: ButtonVariant;
    onChange?: (code: string) => void;
    disabled?: boolean;
    class?: string;
    id?: string;
    "aria-labelledby"?: string;
    "aria-describedby"?: string;
  } = $props();

  const selected = $derived(languages.find(({ code }) => code === value));

  function select(code: string) {
    if (code === value) return;
    value = code;
    onChange?.(code);
  }
</script>

<DropdownMenu.Root>
  <DropdownMenu.Trigger {...rest} {disabled}>
    {#snippet child({ props })}
      <Button {variant} size="sm" class={className} {...props}>
        <GlobeIcon data-icon="inline-start" />
        <span lang={selected?.code}>{selected?.label ?? value}</span>
      </Button>
    {/snippet}
  </DropdownMenu.Trigger>
  <DropdownMenu.Portal>
    <DropdownMenu.Content
      {align}
      sideOffset={4}
      preventScroll={false}
      class="data-open:animate-fade-in bg-popover text-popover-foreground z-50 min-w-44 rounded-md border p-1 outline-none"
    >
      <DropdownMenu.RadioGroup bind:value={() => value, select}>
        {#each languages as { code, label } (code)}
          <DropdownMenu.RadioItem
            value={code}
            lang={code}
            class="focus:bg-muted relative flex cursor-default items-center rounded-sm py-1.5 pr-8 pl-2 text-sm outline-hidden select-none"
          >
            {label}
            <CheckIcon class={cn("absolute right-2 size-4", code !== value && "hidden")} />
          </DropdownMenu.RadioItem>
        {/each}
      </DropdownMenu.RadioGroup>
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>
