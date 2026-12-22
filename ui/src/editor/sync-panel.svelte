<!-- LOA Logs auto-sync for neria.lol. Files are only staged here; saving the website applies them. -->
<script lang="ts">
  import DatabaseIcon from "@lucide/svelte/icons/database";
  import FileIcon from "@lucide/svelte/icons/file";
  import * as Accordion from "$lib/components/ui/accordion/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import { invoke, type EditorContext } from "$lib/tauri";
  import { linkedDatabase, MAX_READ_FILES, sameReadPath } from "./read-files";

  let {
    files = $bindable(),
    sync,
    busy,
    link,
  }: {
    files: string[];
    sync: EditorContext["loaLogsSync"];
    busy: boolean;
    link: () => void;
  } = $props();

  let list = $state<HTMLUListElement | null>(null);
  let linkButton = $state<HTMLElement | null>(null);

  const linked = $derived(linkedDatabase(files, sync));
  const full = $derived(files.length >= MAX_READ_FILES);
  const path = $derived(
    linked ?? sync?.detectedPath ?? "%LOCALAPPDATA%\\LOA Logs\\encounters.db",
  );

  function revoke(index: number) {
    files = files.filter((_, i) => i !== index);
    requestAnimationFrame(() => {
      const buttons = list?.querySelectorAll("button");
      (buttons?.[index] ?? buttons?.[0] ?? linkButton)?.focus();
    });
  }
</script>

<p class="text-muted-foreground text-xs">
  This website can read linked files each time it opens. Changes take effect when you save.
</p>

<Card.Root size="sm">
  <Card.Header>
    <Card.Title class="flex items-center gap-2">
      <DatabaseIcon class="size-4" />LOA Logs
      {#if linked}
        <Badge variant="secondary">
          <span class="bg-success size-1.5 rounded-full"></span>Linked (read-only)
        </Badge>
      {:else if sync?.exists}
        <Badge variant="outline">Detected</Badge>
      {:else}
        <Badge variant="outline">Not found</Badge>
      {/if}
    </Card.Title>
    <Card.Description>
      {#if linked}
        Neria can read your encounters database.
      {:else if sync?.exists}
        Link <code>encounters.db</code> so Neria can sync your encounters.
      {:else}
        Launch LOA Logs once, then open this window again.
      {/if}
    </Card.Description>
    <Card.Action>
      {#if linked}
        <Button
          variant="outline"
          size="sm"
          disabled={busy}
          onclick={() => (files = files.filter((file) => !sameReadPath(file, linked)))}
          >Unlink</Button
        >
      {:else}
        <Button
          size="sm"
          disabled={busy || !sync?.exists || full}
          bind:ref={linkButton}
          onclick={() => link()}>Enable Auto-Sync</Button
        >
      {/if}
    </Card.Action>
  </Card.Header>
  <Card.Content>
    <p class="text-muted-foreground truncate font-mono text-xs" title={path}>{path}</p>
  </Card.Content>
</Card.Root>

{#if files.length}
  <ul bind:this={list} class="flex flex-col gap-1" aria-label="Linked files">
    {#each files as file, index (file)}
      {const name = $derived(file.split("\\").at(-1))}
      <li class="animate-reveal flex items-center gap-3 rounded-lg border px-3 py-1.5">
        <FileIcon class="text-muted-foreground size-4 shrink-0" />
        <div class="min-w-0 flex-1">
          <div class="truncate font-medium">{name}</div>
          <div class="text-muted-foreground truncate text-xs" title={file}>{file}</div>
        </div>
        <Button
          variant="destructive"
          size="xs"
          disabled={busy}
          aria-label="Revoke {name}"
          onclick={() => revoke(index)}>Revoke</Button
        >
      </li>
    {/each}
  </ul>
{/if}

<Accordion.Root type="single">
  <Accordion.Item value="faq">
    <Accordion.Trigger class="py-2">How does read-only auto-sync work?</Accordion.Trigger>
    <Accordion.Content class="text-muted-foreground text-xs">
      LOA Dock applies
      <button
        type="button"
        class="text-foreground hover:text-dock-accent focus-visible:ring-ring rounded-sm font-medium underline underline-offset-3 transition-colors outline-none focus-visible:ring-2"
        title="Open Niome's message in Discord"
        onclick={() => invoke("open_niome_discord")}>Niome</button
      >'s suggestion automatically by creating a link at
      <code>%USERPROFILE%\NeriaData\encounters.db</code> pointing to your
      <code>LOA Logs\encounters.db</code>. Keeping it outside <code>AppData\Local</code> gets around
      Chromium blocking files there. Only <code>neria.lol</code> gets read-only access, so it cannot modify
      your LOA Logs database, and that permission persists across restarts.
    </Accordion.Content>
  </Accordion.Item>
</Accordion.Root>
