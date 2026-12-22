# LOA Dock

A lightweight Windows desktop app that groups together the most-used Lost Ark tools in one place.

Instead of keeping a pile of browser tabs open in the background while playing, **LOA Dock** gives you quick sidebar access to your favorite Lost Ark websites while focusing on using as little RAM as possible.

*(Yes, it's basically a browser in a nutshell—without your 47 other tabs eating RAM in the middle of a raid.)*

## Download

Get LOA Dock from the [latest release](https://github.com/Heaugs/loa-dock/releases/latest). Both options run without administrator rights, use the same settings and update themselves from inside the app.

| File | Choose it if you want |
|---|---|
| `loa-dock.msi` | An installer for your Windows user only: installs to `%LOCALAPPDATA%\LOA Dock\`, adds a Start Menu shortcut and an entry in **Installed apps**, and downloads Microsoft Edge WebView2 if it is missing. |
| `loa-dock.exe` | A portable app: put it in any folder you can write to and run it. |

After an in-app update, **Installed apps** keeps showing the version the installer added. The titlebar shows the version that is running.

### Verify your download

`SHA256SUMS.txt` lists the SHA-256 hash of both files. In the folder with your download, run:

```powershell
Get-FileHash .\loa-dock.msi, .\loa-dock.exe -Algorithm SHA256 -ErrorAction SilentlyContinue
Get-Content .\SHA256SUMS.txt
```

The hashes must match (upper or lower case does not matter). `SHA256SUMS.txt.sig` is the Ed25519 signature of that list, which the in-app updater checks before it installs anything.

The files have no Windows code-signing certificate, so SmartScreen may show "Windows protected your PC" and Microsoft Defender may report a false positive. Check the hash first. If it matches, you can choose **More info → Run anyway**, and report a false positive to [Microsoft](https://www.microsoft.com/wdsi/filesubmission). If it does not match, delete the file and download it again from the release page.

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
  - **Hover Click-to-Copy URL** chip (`Copy URL`) for the active tab.
- **Global Quick Summon / Hide Hotkey:** Press `Ctrl+Shift+L` (default) from anywhere—even while hidden in the system tray—to show or hide LOA Dock. Configurable or disableable via Settings or `globalHotkey` in `config.json`.
- **Per-app zoom persistence:** Zoom individual sites between `50%` and `200%` (`0.50`–`2.00`) using `Ctrl+`, `Ctrl-`, `Ctrl+0`, or `Ctrl+Scroll` while keeping the app chrome locked at 100%. Saved per app via `zoomFactor` in `config.json`.
- **Custom CSS per website:** Right-click an app, choose edit, and open the **Custom CSS** tab to restyle that site. It applies on save and every time the site opens, on the configured domain only (with or without `www.`). Saved per app via `customCss` in `config.json` (up to 64 KB).
- **Light, dark and system theme:** Toggle light and dark from the titlebar, or pick any of the three in **Settings → Appearance**. Dark is the default.
- **English and Brazilian Portuguese:** Choose the interface language under **Settings → General**. Saved as `language` (`en` or `pt-BR`) in `config.json`.
- **Highlight color:** Pick the color that marks the active app under **Settings → Appearance**. Saved as `accentColor` (`#RRGGBB`) in `config.json`.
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

## Building from source

Build the frontend first, because the Rust binary embeds it (see [`ui/README.md`](ui/README.md)):

```powershell
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build
cargo build --manifest-path src-tauri\Cargo.toml --release --bin loa-dock
```

To package that build as the per-user installer, install the Tauri CLI (`cargo install tauri-cli --version 2.12.6 --locked`) and run this from `src-tauri`. The first run downloads the WiX toolset.

```powershell
cargo tauri bundle --no-sign --no-binary-patching --bundles msi --config tauri.loadock.conf.json
```
