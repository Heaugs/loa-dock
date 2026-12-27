<!-- Adapted from shadcn-svelte-extras `copy-button` (MIT, Copyright (c) 2024 Aidan Bleser). -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import { scale } from "svelte/transition";
  import CheckIcon from "@lucide/svelte/icons/check";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import XIcon from "@lucide/svelte/icons/x";
  import { t } from "$lib/i18n/index.svelte";
  import { Button, type ButtonProps } from "$lib/components/ui/button/index.js";

  let {
    text,
    label = t("common.copy"),
    ...rest
  }: Omit<ButtonProps, "children" | "onclick"> & { text: string; label?: string } = $props();

  let status = $state<"idle" | "copied" | "failed">("idle");
  let timer: ReturnType<typeof setTimeout>;
  const hint = $derived({ idle: label, copied: t("common.copied"), failed: t("common.copyFailed") }[status]);

  let destroyed = false;
  onDestroy(() => {
    destroyed = true;
    clearTimeout(timer);
  });

  async function copy() {
    const result = await navigator.clipboard.writeText(text).then(
      () => "copied" as const,
      () => "failed" as const,
    );
    if (destroyed) return;
    clearTimeout(timer);
    status = result;
    timer = setTimeout(() => (status = "idle"), 1600);
  }
</script>

<Button variant="ghost" size="icon-xs" title={hint} aria-label={hint} {...rest} onclick={copy}>
  {#key status}
    <span class="flex" in:scale={{ duration: 150, start: 0.8 }}>
      {#if status === "copied"}<CheckIcon />{:else if status === "failed"}<XIcon />{:else}<CopyIcon
        />{/if}
    </span>
  {/key}
</Button>
