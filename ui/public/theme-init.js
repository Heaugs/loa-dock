// Runs before first paint so a page never flashes the wrong theme or announces the wrong language.
// Keys are shared with src/lib/theme.ts and src/lib/i18n/index.svelte.ts.
(() => {
  const root = document.documentElement;
  let mode = localStorage.getItem("mode-watcher-mode");
  if (mode !== "light" && mode !== "dark" && mode !== "system") {
    mode = "dark";
    localStorage.setItem("mode-watcher-mode", mode);
  }
  const light = mode === "light" || (mode === "system" && matchMedia("(prefers-color-scheme: light)").matches);
  root.classList.toggle("dark", !light);
  root.style.colorScheme = light ? "light" : "dark";
  const accent = localStorage.getItem("loa-dock-accent");
  if (/^#[0-9a-f]{6}$/i.test(accent ?? "")) root.style.setProperty("--dock-accent", accent);
  if (localStorage.getItem("loa-dock-language") === "pt-BR") root.lang = "pt-BR";
})();
