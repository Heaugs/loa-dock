# LOA Dock

A lightweight Windows desktop app that groups together the most-used Lost Ark tools in one place.

Instead of keeping a pile of browser tabs open in the background while playing, **LOA Dock** gives you quick sidebar access to your favorite Lost Ark websites while focusing on using as little RAM as possible.

*(Yes i know it's basically a browser in a nutshell, without your 47 other tabs eating RAM in the middle of a raid.)*

## Default Sites

- **neria.lol** *(kept alive in the background by default)*
- **Lostk Ark Bible (uwu.owo)**
- **LOA Combat Power Simulator**
- **Loseiir**
- **Maxroll Upgrade Calculator**
- **Honing Forecast**
- **Bid Calculator**

## Features

- **Low RAM footprint:** Inactive tabs automatically suspend and hibernate after a short idle time to free memory, while tabs marked **Keep alive** stay ready in the background.
- **Customizable sidebar:**
  - Click **+** to add any custom website (automatically fetches the site's icon directly, or lets you upload a custom PNG/JPEG).
  - Drag and drop apps in the sidebar (or press `Alt+Up` / `Alt+Down`) to reorder them.
  - Right-click any app to reload, reset to home, toggle **Keep alive**, sleep immediately, edit, or remove.
- **System tray support:** Closes to the system tray by default so it stays out of your way while in-game.
- **Keyboard shortcuts:**
  - `Ctrl+1`–`Ctrl+9` — Switch to app by position
  - `Ctrl+Tab` / `Ctrl+Shift+Tab` — Cycle through apps
  - `Alt+Left` / `Alt+Right` — Back / Forward
  - `Ctrl+R` or `F5` — Reload current app

## Building from Source (Windows)

Requires [Rust](https://rustup.rs/) and WebView2 (pre-installed on Windows 10/11).

```powershell
cd src-tauri
cargo build --release --bin loa-dock
```

The compiled executable will be at `src-tauri\target\release\loa-dock.exe`.

## Release signing

Generate the Ed25519 keypair once with Node.js. Use an existing private directory outside the repository. Node.js is also required for the release-signing tests.

```powershell
node scripts/ed25519-release.mjs keygen --out "$env:USERPROFILE\loa-dock-private\release-key.pem"
```

In GitHub's **Settings → Secrets and variables → Actions**, store the complete private PEM in the `LOA_DOCK_SIGNING_KEY` secret. Keep the PEM private and outside Git. Set the `LOA_DOCK_UPDATE_PUBKEY` Actions variable to the printed 64-character public hex key, or pin it in `RELEASE_SIGNING_PUBLIC_KEY_HEX` in `src-tauri/src/updater.rs`. To pin a key for a local build, set `LOA_DOCK_UPDATE_PUBKEY` in the shell before running Cargo. The updater requires a pinned key and a valid `SHA256SUMS.txt.sig` for automatic installation.
