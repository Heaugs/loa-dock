import type { MessageKey } from "$lib/i18n/index.svelte";

export const DEFAULT_ACCENT = "#6366f1";
export const ACCENT_PRESETS: { label: MessageKey; value: string }[] = [
  { label: "color.indigo", value: DEFAULT_ACCENT },
  { label: "color.sky", value: "#0ea5e9" },
  { label: "color.teal", value: "#14b8a6" },
  { label: "color.green", value: "#22c55e" },
  { label: "color.amber", value: "#f59e0b" },
  { label: "color.orange", value: "#f97316" },
  { label: "color.rose", value: "#f43f5e" },
  { label: "color.violet", value: "#a855f7" },
];

export const ACCENT_KEY = "loa-dock-accent";

/** Paints the accent in this page. config.json owns the value; localStorage only seeds the next first paint. */
export function applyAccent(color: string) {
  if (!/^#[0-9a-f]{6}$/i.test(color)) return;
  document.documentElement.style.setProperty("--dock-accent", color);
  localStorage.setItem(ACCENT_KEY, color);
}
