export const DEFAULT_ACCENT = "#6366f1";
export const ACCENT_PRESETS = [
  { name: "Indigo", value: DEFAULT_ACCENT },
  { name: "Sky", value: "#0ea5e9" },
  { name: "Teal", value: "#14b8a6" },
  { name: "Green", value: "#22c55e" },
  { name: "Amber", value: "#f59e0b" },
  { name: "Orange", value: "#f97316" },
  { name: "Rose", value: "#f43f5e" },
  { name: "Violet", value: "#a855f7" },
];

/** Paints the accent in this page. config.json owns the value; localStorage only seeds the next first paint. */
export function applyAccent(color: string) {
  if (!/^#[0-9a-f]{6}$/i.test(color)) return;
  document.documentElement.style.setProperty("--dock-accent", color);
  localStorage.setItem("loa-dock-accent", color);
}
