import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  resolve: { tsconfigPaths: true },
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "chrome120",
    // Every page must run under `script-src 'self'; style-src 'self'`.
    modulePreload: { polyfill: false },
    assetsInlineLimit: 0,
    rollupOptions: { input: ["sidebar.html", "titlebar.html", "editor.html", "home.html"] },
  },
});
