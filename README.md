# LOA Dock

A lightweight Windows desktop app that groups together the most-used Lost Ark tools in one place.

Instead of keeping a pile of browser tabs open in the background while playing, **LOA Dock** gives you quick sidebar access to your favorite Lost Ark websites while focusing on using as little RAM as possible.

*(Yes, it's basically a browser in a nutshell—without your 47 other tabs eating RAM in the middle of a raid.)*

## Default Sites

Configured in `config.json` on first launch:

- **Neria** (`https://neria.lol/`) *(kept alive in the background by default)*
- **Lost Ark Bible** (`https://lostark.bible/`)
- **LOA Sim** (`https://loa-sim.pages.dev/`)
- **Loseii** (`https://www.loseii.com/`)
- **Maxroll Upgrade Calculator** (`https://maxroll.gg/lost-ark/upgrade-calculator`)
- **Honing Forecast** (`https://honing-forecast.com/`)
- **Bid Calculator** (`https://lostarkstuff.vercel.app/bid-calculator`)

## Features

- **Low RAM footprint:** Inactive tabs automatically suspend and hibernate after an idle timeout (60s by default, or 60s when minimized/in tray) to free memory, while tabs marked **Keep alive** stay ready in the background.
- **Custom dark titlebar:**
  - **Always-on-Top Pin** button (`Ctrl+Shift+P`) to keep LOA Dock pinned above your game or other windows.
  - **Tab Power & RAM Status Pill** showing live `awake · sleeping` tab counts, current process working-set MB on hover, and one-click **Sleep All Inactive** with working-set trim.
  - **Hover Click-to-Copy URL** chip (`Copy URL`) for the active tab.
- **Global Quick Summon / Hide Hotkey:** Press `Ctrl+Shift+L` (default) from anywhere—even while hidden in the system tray—to show or hide LOA Dock. Configurable or disableable via Settings or `globalHotkey` in `config.json`.
- **Per-app zoom persistence:** Zoom individual sites between `50%` and `200%` (`0.50`–`2.00`) using `Ctrl+`, `Ctrl-`, `Ctrl+0`, or `Ctrl+Scroll` while keeping the app chrome locked at 100%. Saved per app via `zoomFactor` in `config.json`.
- **Customizable sidebar:**
  - Click **+** to add any custom website (automatically fetches the site's icon directly, or lets you upload a custom PNG/JPEG).
  - Drag and drop apps in the sidebar (or press `Alt+Up` / `Alt+Down`) to reorder them.
  - Right-click any app to reload, reset to home, toggle **Keep alive**, sleep immediately, edit, or remove.
- **Built-in Settings Drawer (`⚙` in sidebar):**
  - **Sleep timers:** Quick presets (*Aggressive 15 s*, *Balanced 60 s · Default*, *Relaxed 5 min*) plus custom `0`–`86400`s inputs for inactive tabs and minimized/tray state.
  - **Windows behavior:** Toggle *Minimize to system tray*, *Close button hides to system tray*, and *Start with Windows* (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
  - **Global hotkey:** Enable/disable and reconfigure the show/hide shortcut live.
  - Shares the blurred live-page backdrop with the Add/Edit Website overlay and unloads the overlay webview on close for 0 MB idle RAM.
- **System tray support:** Minimizes and closes to the system tray by default so it stays out of your way while in-game.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+L` | Global quick summon / hide window (default; configurable in Settings) |
| `Ctrl+Shift+P` | Toggle Always-on-Top pin |
| `Ctrl+1`–`Ctrl+9` | Switch to app by position |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle through apps |
| `Alt+Left` / `Alt+Right` | Back / Forward |
| `Alt+Home` | Reset current app to its home URL |
| `Ctrl+R` or `F5` | Reload current app |
| `Ctrl+` / `Ctrl-` / `Ctrl+0` / `Ctrl+Scroll` | Zoom current app in / out / reset (`0.50`–`2.00`) |
| `Alt+Up` / `Alt+Down` | Reorder apps in sidebar |

## Configuration (`config.json`)

LOA Dock stores `config.json` in the application config directory (accessible from the tray menu). Example with default values:

```json
{
  "version": 1,
  "hibernateAfterSecs": 60,
  "minimizedHibernateAfterSecs": 60,
  "minimizeToTray": true,
  "closeToTray": true,
  "globalHotkey": "Ctrl+Shift+L",
  "apps": [
    {
      "id": "neria",
      "name": "Neria",
      "url": "https://neria.lol/",
      "icon": "icons/app2.png",
      "keepAlive": true
    }
  ]
}
```

| Key | Type | Default | Description |
|---|---|---|---|
| `version` | `number` | `1` | Config schema version |
| `hibernateAfterSecs` | `number` | `60` | Idle seconds before inactive tabs hibernate (`0`–`86400`) |
| `minimizedHibernateAfterSecs` | `number` | `60` | Idle seconds before tabs hibernate when minimized or in tray (`0`–`86400`) |
| `minimizeToTray` | `boolean` | `true` | Hide window to system tray when minimized |
| `closeToTray` | `boolean` | `true` | Hide window to system tray when closed |
| `globalHotkey` | `string \| null` | `"Ctrl+Shift+L"` | Global summon/hide shortcut, or `null` when disabled |
| `apps[].keepAlive` | `boolean` | `false` | Keep tab active in background instead of hibernating (`true` for Neria by default) |
| `apps[].zoomFactor` | `number` (optional) | omitted (`1.0`) | Per-app zoom factor (`0.50`–`2.00`); omitted when at `100%` |

## Building from Source (Windows)

Requires [Rust](https://rustup.rs/) and WebView2 (pre-installed on Windows 10/11).

```powershell
cd src-tauri
cargo build --release --bin loa-dock
```

The compiled executable will be at `src-tauri\target\release\loa-dock.exe`.

## Release Signing

Generate the Ed25519 keypair once with Node.js. Use an existing private directory outside the repository. Node.js is also required for the release-signing tests.

```powershell
node scripts/ed25519-release.mjs keygen --out "$env:USERPROFILE\loa-dock-private\release-key.pem"
```

In GitHub's **Settings → Secrets and variables → Actions**, store the complete private PEM in the `LOA_DOCK_SIGNING_KEY` secret. Keep the PEM private and outside Git. Set the `LOA_DOCK_UPDATE_PUBKEY` Actions variable to the printed 64-character public hex key, or pin it in `RELEASE_SIGNING_PUBLIC_KEY_HEX` in `src-tauri/src/updater.rs`. To pin a key for a local build, set `LOA_DOCK_UPDATE_PUBKEY` in the shell before running Cargo. The updater requires a pinned key and a valid `SHA256SUMS.txt.sig` for automatic installation.
