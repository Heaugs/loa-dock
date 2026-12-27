<!--
  Hex-only color picker with swatches. Adapted from shadcn-svelte-extras `color-picker`
  (MIT, Copyright (c) 2024 Aidan Bleser) without its `runed` dependency.
-->
<script lang="ts">
  import { Slider } from "bits-ui";
  import CheckIcon from "@lucide/svelte/icons/check";
  import { Input } from "$lib/components/ui/input/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { cn } from "$lib/utils.js";
  import { hexToHsv, hsvToHex, normalizeHex, type Hsv } from "./color.js";

  let {
    value,
    presets = [],
    onValueChange,
    class: className,
  }: {
    value: string;
    presets?: { name: string; value: string }[];
    onValueChange: (value: string) => void;
    class?: string;
  } = $props();

  let picked = $state.raw<{ hex: string; hsv: Hsv } | null>(null);
  // Hex rounds hue away near grey and black, so keep the exact position while it still matches.
  const hsv = $derived(picked?.hex === value ? picked.hsv : hexToHsv(value));
  const hueColor = $derived(hsvToHex({ h: hsv.h, s: 100, v: 100 }));
  let draft = $derived(value);
  const invalid = $derived(normalizeHex(draft) === null);

  function update(next: Partial<Hsv>) {
    const exact = { ...hsv, ...next };
    const hex = hsvToHex(exact);
    picked = { hex, hsv: exact };
    if (hex !== value) onValueChange(hex);
  }

  function setHex(raw: string) {
    const hex = normalizeHex(raw);
    if (!hex) {
      draft = value;
      return;
    }
    picked = { hex, hsv: hexToHsv(hex, hsv) };
    draft = hex;
    if (hex !== value) onValueChange(hex);
  }

  const clamp = (n: number) => Math.min(100, Math.max(0, n));

  function fromPointer(event: PointerEvent & { currentTarget: HTMLElement }) {
    const rect = event.currentTarget.getBoundingClientRect();
    update({
      s: clamp(((event.clientX - rect.left) / rect.width) * 100),
      v: clamp((1 - (event.clientY - rect.top) / rect.height) * 100),
    });
  }

  function onAreaKeydown(event: KeyboardEvent) {
    const step = event.shiftKey ? 10 : 1;
    const next = {
      ArrowLeft: { s: clamp(hsv.s - step) },
      ArrowRight: { s: clamp(hsv.s + step) },
      ArrowUp: { v: clamp(hsv.v + step) },
      ArrowDown: { v: clamp(hsv.v - step) },
    }[event.key];
    if (!next) return;
    event.preventDefault();
    update(next);
  }
</script>

<div data-slot="color-picker" class={cn("flex flex-col gap-3", className)}>
  <div
    class="focus-visible:ring-ring/50 relative h-32 w-full cursor-crosshair touch-none rounded-md outline-none focus-visible:ring-3"
    role="slider"
    tabindex="0"
    aria-label={t("color.area")}
    aria-valuemin={0}
    aria-valuemax={100}
    aria-valuenow={Math.round(hsv.s)}
    aria-valuetext={t("color.areaValue", {
      saturation: Math.round(hsv.s),
      brightness: Math.round(hsv.v),
    })}
    style:background="linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff,
    transparent), {hueColor}"
    onpointerdown={(event) => {
      if (event.button !== 0) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      fromPointer(event);
    }}
    onpointermove={(event) => {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) fromPointer(event);
    }}
    onkeydown={onAreaKeydown}
  >
    <div
      class="pointer-events-none absolute size-4 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-md ring-1 ring-black/20"
      style:left="{hsv.s}%"
      style:top="{100 - hsv.v}%"
      style:background-color={value}
    ></div>
  </div>

  <Slider.Root
    type="single"
    value={Math.round(hsv.h)}
    min={0}
    max={360}
    step={1}
    onValueChange={(h) => {
      if (h !== Math.round(hsv.h)) update({ h });
    }}
    class="relative flex h-3 w-full touch-none items-center rounded-full bg-[linear-gradient(to_right,#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)]"
  >
    <Slider.Thumb
      index={0}
      aria-label={t("color.hue")}
      class="focus-visible:ring-ring/50 block size-4 rounded-full border-2 border-white shadow-md ring-1 ring-black/20 outline-none focus-visible:ring-3"
      style="background-color: {hueColor}"
    />
  </Slider.Root>

  <Input
    class="h-8 font-mono"
    bind:value={draft}
    maxlength={7}
    spellcheck={false}
    autocomplete="off"
    aria-label={t("color.hex")}
    aria-invalid={invalid}
    onblur={() => setHex(draft)}
    onkeydown={(event) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      setHex(draft);
    }}
  />

  {#if presets.length}
    <div class="grid grid-cols-8 gap-1.5" role="group" aria-label={t("color.presets")}>
      {#each presets as preset (preset.value)}
        <button
          type="button"
          class="focus-visible:ring-ring/50 flex aspect-square items-center justify-center rounded-md transition-transform outline-none hover:scale-110 focus-visible:ring-3 active:scale-95"
          style:background-color={preset.value}
          title={preset.name}
          aria-label={preset.name}
          aria-pressed={preset.value === value}
          onclick={() => setHex(preset.value)}
        >
          {#if preset.value === value}<CheckIcon class="size-3.5 text-white drop-shadow-sm" />{/if}
        </button>
      {/each}
    </div>
  {/if}
</div>
