<!-- Header, scrolling body, error and footer shared by both forms. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import CircleAlertIcon from "@lucide/svelte/icons/circle-alert";
  import XIcon from "@lucide/svelte/icons/x";
  import * as Alert from "$lib/components/ui/alert/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Sheet from "$lib/components/ui/sheet/index.js";
  import * as Tabs from "$lib/components/ui/tabs/index.js";
  import { fromRust, t } from "$lib/i18n/index.svelte";
  import type { EditorSession } from "./session.svelte";

  let {
    title,
    description,
    tabs,
    tab = $bindable(),
    session,
    saveLabel,
    saveDisabled = false,
    close,
    onsubmit,
    children,
  }: {
    title: string;
    description: string;
    tabs: { value: string; label: string }[];
    tab: string;
    session: EditorSession;
    saveLabel: string;
    saveDisabled?: boolean;
    close: () => void;
    onsubmit: (form: HTMLFormElement) => void;
    children: Snippet;
  } = $props();

  let body: HTMLElement;
  $effect(() => {
    void tab;
    body.scrollTo(0, 0);
  });
</script>

<form
  class="flex min-h-0 flex-1 flex-col"
  novalidate
  onsubmit={(event) => {
    event.preventDefault();
    onsubmit(event.currentTarget);
  }}
>
  <Tabs.Root bind:value={tab} class="flex min-h-0 flex-1 flex-col gap-0">
    <Sheet.Header class="relative pr-14">
      <Sheet.Title>{title}</Sheet.Title>
      <Sheet.Description class="truncate">{description}</Sheet.Description>
      <Button
        variant="ghost"
        size="icon-sm"
        class="absolute top-3 right-3"
        title={t("common.close")}
        aria-label={t("common.close")}
        disabled={session.busy}
        onclick={() => close()}
      >
        <XIcon />
      </Button>
      {#if tabs.length > 1}
        <Tabs.List class="mt-2 -mr-10 flex w-auto">
          {#each tabs as { value, label } (value)}
            <Tabs.Trigger {value}>{label}</Tabs.Trigger>
          {/each}
        </Tabs.List>
      {/if}
    </Sheet.Header>

    <div bind:this={body} class="flex min-h-0 flex-1 flex-col overflow-y-auto px-4 py-1">
      {@render children()}
    </div>
  </Tabs.Root>

  {#if session.error}
    <div class="animate-reveal px-4 pt-3">
      <Alert.Root variant="destructive">
        <CircleAlertIcon />
        <Alert.Description class="select-text">{fromRust(session.error)}</Alert.Description>
      </Alert.Root>
    </div>
  {/if}

  <Sheet.Footer class="mt-3 flex-row justify-end border-t">
    <Button variant="outline" disabled={session.busy} onclick={() => close()}>{t("common.cancel")}</Button>
    <Button type="submit" disabled={session.busy || saveDisabled}>{saveLabel}</Button>
  </Sheet.Footer>
</form>
