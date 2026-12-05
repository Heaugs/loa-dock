# Changelog

All notable changes to **LOA Dock** are documented in this file.

## [Unreleased]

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
