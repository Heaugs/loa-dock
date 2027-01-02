# LOA Dock UI

Svelte 5 frontend for the four local WebViews. Vite builds one page per WebView into `../dist`, which
Rust embeds at compile time. `dist/` is generated, so **build here before any `cargo` command**:

```powershell
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui check
pnpm --dir ui build
```

| Page | WebView label | Source |
|---|---|---|
| `sidebar.html` | `sidebar` (64px wide and as tall as the window; native `title` tooltips; see the menu contract) | `src/sidebar/` |
| `titlebar.html` | `titlebar` (44px high, right of the sidebar; sub-tabs, history, address bar, version button and update flow) | `src/titlebar/` |
| `home.html` | `home` (created when Home opens, destroyed when it closes) | `src/home/` |
| `editor.html` | `app-editor` (created on open, destroyed on close) | `src/editor/` |

`src/lib/components/ui/` holds vendored shadcn-svelte components. Scripts injected into external websites
live in `src-tauri/src/*.js`, not here.

## Contracts

- **IPC:** pages use `window.__TAURI__` through `src/lib/tauri.ts`. Rust checks the caller label on every command.
- **Accent:** `config.json` `accentColor` is the source of truth. `set_accent_color` validates `#RRGGBB`, saves,
  then pushes it with `rail-state-changed`. Pages expose it as `--dock-accent`; localStorage only seeds first paint.
- **Home:** has no capability and no IPC. It must not import `src/lib/tauri.ts`; theme, accent and language reach it
  through localStorage and `storage` events. While it shows, `rail-state-changed` has `home: true` and an empty `activeId`.
- **Page corner:** the sidebar and titlebar draw the 1px line around the page. On Windows a small click-through window
  (`src-tauri/src/platform/corner.rs`) rounds the corner where they meet; on Linux it stays square. `--rail` and `--border`
  must match `corner_colors` in `lib.rs`; the titlebar reports the theme with `set_chrome_theme`.
- **Sub-tabs:** `src-tauri/src/site_tabs.rs` owns them. `rail-state-changed` carries only each site's `tabCount`;
  `site-tabs-changed` sends the active site's strip to the titlebar. The titlebar commands act on the active site only.
  A tab shows `label`, the page title without the website's name; its tooltip shows the full `title`.
- **Links to pinned websites:** a plain click navigates that website's current tab, even with `target="_blank"`. Middle-click,
  `Ctrl+Click` and the context menu open a sub-tab there; at the tab limit nothing opens and `tab-warning` shows the reason.
  `decide_new_window` (`security.rs`) decides which links qualify, and `src-tauri/src/platform/links.rs` tells the clicks apart.
  Sign-in links, forms that post data and redirects stay in the tab where they started.
- **Window dragging:** the titlebar and the empty area of the sidebar call `titlebar_action`; Rust lets the sidebar only
  drag and maximize. Do not add `data-tauri-drag-region`: Tauri's script for it needs
  window permissions that the capability does not grant.
- **App menu:** `open_app_menu` widens the sidebar WebView, `reveal_app_menu` clips it to the rail plus the menu,
  and `close_app_menu` restores the rail. No extra WebView is created. Anything else wider than 64px is cut off.
  On Linux `clip_webview` does not clip (it only raises the sidebar), so the whole widened sidebar covers the page and part of the titlebar while the menu is open.
- **Theme:** `mode-watcher` keeps the mode in localStorage and syncs the WebViews through `storage` events.
- **Language:** `config.json` `language` (`en` or `pt-BR`, default `en`) is the source of truth. `set_language` saves it
  and pushes it with `rail-state-changed`, like the accent; localStorage only seeds first paint.
- **Strings:** add UI text to `src/lib/i18n/en.ts` and `pt-br.ts` (same keys, checked by TypeScript) and show it with
  `t("key")`. Rust writes messages in English; translate them in `rust-pt-br.ts` and show them with `fromRust(message)`.
- **First paint:** `public/theme-init.js` applies all three before rendering. Its keys must match `src/lib/theme.ts` and
  `src/lib/i18n/index.svelte.ts`.

## CSP (`script-src 'self'; style-src 'self'`)

- No inline `<script>`, `<style>`, `eval` or WASM. `scripts/check-dist-html.mjs` checks the built pages.
- No static `style="..."` on elements: use classes or `style:` directives, which go through the CSSOM.
- Keep `disableHeadScriptInjection` and `disableTransitions={false}` on `ModeWatcher`; both would inject inline tags.
