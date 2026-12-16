# Changelog

All notable changes to **LOA Dock** are documented in this file.

## [1.0.6] - 2026-12-16

### Added
- **Custom CSS per website:** Added a **CSS** tab to Edit Website. The CSS is saved as `customCss` in `config.json`, applies on save without a reload, and is restored every time the website loads (`src-tauri/src/custom-css.js`, `scripts/check-custom-css.mjs`).
- **1-click opt-in auto-sync for LOA Logs (`encounters.db`):** Added 1-click opt-in auto-sync for LOA Logs `encounters.db` in the Edit Website **Sync** tab, with seamless first-time auto-link on `neria.lol` file click or drop (`src-tauri/src/persistent-read-files.js`, `src-tauri/src/platform/persistent.rs`).

### Fixed
- **NeriaData NTFS hardlink & atomic replace:** Auto-created the `NeriaData` NTFS hardlink for `encounters.db` with atomic hardlink replacement and reparse point checks (`src-tauri/src/config.rs`).
- **Persistent auto-link & multi-file picker fallback:** Hardened the auto-link shim, guarded host flight, settled empty `handlesReady`, fell back on multi-file picker calls, and cleaned up dead CSS/wire fields (`src-tauri/src/persistent-read-files.js`, `src-tauri/src/platform/persistent.rs`, `scripts/check-persistent-read-files.mjs`).

## [1.0.5] - 2026-12-06

### Added
- **Persistent Read-Only File Access (`neria.lol`):** Added per-site `persistentReadFiles` configuration in `config.json` with a Windows WebView2 `CreateWebFileSystemFileHandle(READ_ONLY)` + `PostWebMessageAsJsonWithAdditionalObjects` + IndexedDB `FileSystemFileHandle` rehydration shim (`src-tauri/src/persistent-read-files.js`, `src-tauri/src/platform/persistent.rs`) so `neria.lol` retains auto-sync access across sessions without repeated browser prompts.
- **Edit Website `Sync` tab & Niome tutorial:** Added dedicated **Edit Website** and **Sync** header tabs in the Edit Website modal (`dist/editor.html`, `dist/editor.js`, `dist/editor.css`) with drag-and-drop regular-file path selection, a concise **Niome** PowerShell setup tutorial, and a focused FAQ.

### Changed
- **Modal layout polish:** Updated the Edit Website modal to a 4:3 layout with fixed footer actions and centered the Settings modal (`dist/editor.css`, `dist/editor.html`).

### Fixed
- **Deferred Save deadlock & orphaned save recovery:** Fixed deferred file-link saves when the editor closes, blocked busy dismissals during active saves, recovered orphaned editor saves, and ensured editor close retries stop cleanly on shutdown (`src-tauri/src/hibernation.rs`, `src-tauri/src/lib.rs`).
- **WebView2 persistent file handshake:** Fixed the WebView2 persistent file handshake and added regression checks in `scripts/check-persistent-read-files.mjs`.

### Security
- **Exact-origin `PermissionRequested` hardening:** Verified the active WebView2 `args.Uri()` exact origin against `neria.lol` and denied fallback/unmatched origins in `PermissionRequested` (`src-tauri/src/security.rs`, `src-tauri/src/config.rs`, `src-tauri/src/platform/persistent.rs`).

## [1.0.4] - 2026-12-05

### Added
- **Custom dark titlebar & quick controls:** Added an integrated dark custom titlebar with an **Always-on-Top Pin** toggle (`Ctrl+Shift+P`), a reactive **Tab Power & RAM Status Pill** (`awake · sleeping` counts, hover working-set MB tooltip, and one-click **Sleep All Inactive** with working-set trim), and a hover **Copy URL** chip for the active tab.
- **Global Quick Summon / Hide Hotkey:** Added a system-wide `Ctrl+Shift+L` shortcut (configurable or disableable via Settings or `globalHotkey` in `config.json`) that shows or hides LOA Dock even when minimized to the system tray.
- **Per-app zoom persistence:** Added per-site zoom (`Ctrl+`, `Ctrl-`, `Ctrl+0`, `Ctrl+Scroll`) clamped to `0.50`–`2.00` and persisted via `zoomFactor` in `config.json`, while keeping the app chrome locked at 100%.
- **Built-in Settings Drawer (`⚙`):** Added an on-demand Settings drawer in the sidebar with sleep timer presets (*Aggressive 15 s*, *Balanced 60 s*, *Relaxed 5 min*, or custom `0`–`86400`s), tray toggles (`minimizeToTray`, `closeToTray`), live global hotkey configuration, and a **Start with Windows** (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) toggle.
- **Ed25519 release signing & verification:** Added `scripts/ed25519-release.mjs` and GitHub Actions release signing (`LOA_DOCK_SIGNING_KEY` secret) with `SHA256SUMS.txt.sig` generation and verification.
- **Regression test coverage:** Added unit and edge-case tests across hibernation lifecycle, icon upload boundaries, path traversal sweeps, redirect limits, global hotkey validation, zoom persistence, Windows startup registry paths, overlay preview bounds, and CSP blob-scope rules.

### Changed
- **Desktop branding & polish:** Unified LOA Dock desktop branding, removed unused mobile icon assets, and refined sidebar/titlebar chrome utilities and runtime hygiene.
- **Overlay presentation:** Shared a blurred live-page backdrop across the Add/Edit Website and Settings overlays, deferred overlay reveal until painted, and unloaded the overlay webview on close for 0 MB idle RAM.

### Fixed
- **Lifecycle & webview isolation:** Hardened tab hibernation, window bounds sanitization, and webview process isolation across multi-tab sessions.
- **Settings & overlay edge cases:** Fixed overlay parked bounds, shutdown reveal handling, and settings validation edge cases.

### Security
- **Pinned release verification key:** Pinned the Ed25519 public verification key (`RELEASE_SIGNING_PUBLIC_KEY_HEX`) in `src-tauri/src/updater.rs` and required valid signed checksums (`SHA256SUMS.txt.sig`) for automatic updates.
- **Webview capabilities & CSP:** Tightened Tauri capability scopes (`editor.json`, `sidebar.json`, `titlebar.json`) and CSP blob-scope enforcement.
