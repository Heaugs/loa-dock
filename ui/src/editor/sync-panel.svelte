<!-- LOA Logs auto-sync for neria.lol. Files are only staged here; saving the website applies them. -->
<script lang="ts">
  import DatabaseIcon from "@lucide/svelte/icons/database";
  import FileIcon from "@lucide/svelte/icons/file";
  import * as Accordion from "$lib/components/ui/accordion/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import { t } from "$lib/i18n/index.svelte";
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

{#snippet rich(text: string)}
  {#each text.split(/(`[^`]+`|\{niome\})/) as part, index (index)}
    {#if part === "{niome}"}<button
        type="button"
        class="text-foreground hover:text-dock-accent focus-visible:ring-ring rounded-sm font-medium underline underline-offset-3 transition-colors outline-none focus-visible:ring-2"
        title={t("sync.niomeHint")}
        onclick={() => invoke("open_niome_discord")}>Niome</button
      >{:else if part.startsWith("`")}<code>{part.slice(1, -1)}</code>{:else}{part}{/if}
  {/each}
{/snippet}

<p class="text-muted-foreground text-xs">
  {t("sync.intro")}
</p>

<Card.Root size="sm">
  <Card.Header>
    <Card.Title class="flex items-center gap-2">
      <DatabaseIcon class="size-4" />LOA Logs
      {#if linked}
        <Badge variant="secondary">
          <span class="bg-success size-1.5 rounded-full"></span>{t("sync.linked")}
        </Badge>
      {:else if sync?.exists}
        <Badge variant="outline">{t("sync.detected")}</Badge>
      {:else}
        <Badge variant="outline">{t("sync.notFound")}</Badge>
      {/if}
    </Card.Title>
    <Card.Description>
      {#if linked}
        {t("sync.linkedHint")}
      {:else if sync?.exists}
        {@render rich(t("sync.detectedHint"))}
      {:else}
        {t("sync.notFoundHint")}
      {/if}
    </Card.Description>
    <Card.Action>
      {#if linked}
        <Button
          variant="outline"
          size="sm"
          disabled={busy}
          onclick={() => (files = files.filter((file) => !sameReadPath(file, linked)))}
          >{t("sync.unlink")}</Button
        >
      {:else}
        <Button
          size="sm"
          disabled={busy || !sync?.exists || full}
          bind:ref={linkButton}
          onclick={() => link()}>{t("sync.enable")}</Button
        >
      {/if}
    </Card.Action>
  </Card.Header>
  <Card.Content>
    <p class="text-muted-foreground truncate font-mono text-xs" title={path}>{path}</p>
  </Card.Content>
</Card.Root>

{#if files.length}
  <ul bind:this={list} class="flex flex-col gap-1" aria-label={t("sync.files")}>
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
          aria-label={t("sync.revokeFile", { name: name ?? file })}
          onclick={() => revoke(index)}>{t("sync.revoke")}</Button
        >
      </li>
    {/each}
  </ul>
{/if}

<Accordion.Root type="single">
  <Accordion.Item value="faq">
    <Accordion.Trigger class="py-2">{t("sync.faqQuestion")}</Accordion.Trigger>
    <Accordion.Content class="text-muted-foreground text-xs">
      {@render rich(t("sync.faqAnswer"))}
    </Accordion.Content>
  </Accordion.Item>
</Accordion.Root>
