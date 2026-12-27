<!--
  Editable CSS with live highlighting: a transparent <textarea> sits exactly over the highlighted lines and
  both share one scroll container, so there is no scroll position to sync. Colors use `style:` directives
  because CSP blocks inline style attributes. Based on the shadcn-svelte-extras `code` component.
-->
<script lang="ts">
  import { mode } from "mode-watcher";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { CopyButton } from "$lib/components/ui/copy-button/index.js";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import { cn } from "$lib/utils.js";
  import { highlightCss, type Line } from "./highlight.js";

  let {
    value = $bindable(""),
    maxBytes,
    disabled = false,
    class: className,
    ...rest
  }: {
    value?: string;
    maxBytes: number;
    disabled?: boolean;
    class?: string;
    id?: string;
    placeholder?: string;
    "aria-describedby"?: string;
  } = $props();

  const encoder = new TextEncoder();
  const bytes = $derived(encoder.encode(value).length);
  const tooLarge = $derived(bytes > maxBytes);

  let previous: { theme: "dark" | "light"; lines: Line[] } | undefined;
  const lines = $derived.by(() => {
    const theme = mode.current ?? "dark";
    const lines = highlightCss(value, theme, previous?.theme === theme ? previous.lines : []);
    previous = { theme, lines };
    return lines;
  });
  /** Deprecated, but the only way to change the text that keeps the native undo history. */
  function insert(textarea: HTMLTextAreaElement, text: string) {
    if (document.execCommand("insertText", false, text)) return;
    textarea.setRangeText(text, textarea.selectionStart, textarea.selectionEnd, "end");
    value = textarea.value;
  }

  /** Shift+Tab keeps moving focus, so the keyboard is never trapped here. */
  function onkeydown(event: KeyboardEvent & { currentTarget: HTMLTextAreaElement }) {
    const { currentTarget: textarea, key, altKey, shiftKey } = event;
    const command = event.ctrlKey || event.metaKey;
    if (altKey || shiftKey || event.isComposing) return;
    if (command && key.toLowerCase() === "s") {
      event.preventDefault();
      if (!event.repeat) textarea.form?.requestSubmit();
    } else if (!command && key === "Tab") {
      event.preventDefault();
      const { selectionStart: start, selectionEnd: end } = textarea;
      const selected = textarea.value.slice(start, end);
      if (!selected.includes("\n")) return insert(textarea, "  ");
      // Indent the selected lines instead of replacing them.
      const from = textarea.value.lastIndexOf("\n", start - 1) + 1;
      const block = textarea.value.slice(from, end).replace(/^(?=.)/gm, "  ");
      textarea.setSelectionRange(from, end);
      insert(textarea, block);
      textarea.setSelectionRange(from, from + block.length);
    }
  }

  const numbers = $derived(Array.from(lines, (_, index) => index + 1).join("\n"));
</script>

<div
  data-slot="css-editor"
  class={cn(
    "bg-card focus-within:border-ring focus-within:ring-ring/50 flex min-h-0 flex-col overflow-hidden rounded-lg border transition-shadow focus-within:ring-3",
    tooLarge && "border-destructive",
    className,
  )}
>
  <div class="bg-muted/50 flex items-center gap-2 border-b py-1 pr-1 pl-3">
    <span class="text-muted-foreground flex-1 text-xs font-medium">CSS</span>
    <Badge
      variant={tooLarge ? "destructive" : "secondary"}
      class="tabular-nums"
      title={t("css.bytes", { bytes: bytes.toLocaleString(i18n.language) })}
    >
      {t("css.size", {
        kb: (bytes / 1024).toLocaleString(i18n.language, {
          minimumFractionDigits: 1,
          maximumFractionDigits: 1,
        }),
        max: maxBytes / 1024,
      })}
    </Badge>
    <CopyButton text={value} label={t("css.copy")} disabled={!value} />
  </div>
  <div class="flex min-h-0 flex-1 overflow-auto font-mono text-xs leading-5 [tab-size:2]">
    <pre
      class="bg-card text-muted-foreground/70 sticky left-0 z-10 h-max min-h-full border-r px-2.5 py-2 text-right font-mono select-none"
      aria-hidden="true">{numbers}</pre>
    <div class="relative h-max min-h-full w-max min-w-0 flex-[1_0_auto]">
      <pre class="min-h-5 px-3 py-2 font-mono" aria-hidden="true">{#each lines as line, index (index)}<div
            class="h-5">{#each line.tokens as token, i (i)}<span style:color={token.color}
                >{token.content}</span
              >{/each}</div>{/each}</pre>
      <textarea
        {...rest}
        bind:value
        {disabled}
        {onkeydown}
        class="caret-foreground placeholder:text-muted-foreground selection:bg-dock-accent/35 absolute inset-0 size-full resize-none overflow-hidden bg-transparent px-3 py-2 whitespace-pre text-transparent outline-none selection:text-transparent"
        aria-invalid={tooLarge}
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        wrap="off"></textarea>
    </div>
  </div>
</div>
