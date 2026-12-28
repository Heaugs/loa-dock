# LOA Dock

A lightweight desktop app for Windows and Linux that groups together the most-used Lost Ark tools in one place.

Instead of keeping a pile of browser tabs open in the background while playing, **LOA Dock** gives you quick sidebar access to your favorite Lost Ark websites while focusing on using as little RAM as possible.

*(Yes, it's basically a browser in a nutshell—without your 47 other tabs eating RAM in the middle of a raid.)*

## Download

### Windows

Download `LOA-Dock_<version>_x64-setup.exe` from the [latest release](https://github.com/Heaugs/loa-dock/releases/latest) and run it. It installs LOA Dock for your Windows user in `%LOCALAPPDATA%\LOA Dock\`, without administrator rights, and adds a Start Menu shortcut. If Microsoft Edge WebView2 is missing, the installer downloads it.

**Coming from v1.0.6 or another portable version?** Close LOA Dock, run the installer once, then delete the old `loa-dock.exe`. Your websites and settings are kept. If you use **Start with Windows**, turn it on again in the installed app.

### Linux

Download `LOA-Dock_<version>_amd64.AppImage` from the [latest release](https://github.com/Heaugs/loa-dock/releases/latest) to a folder you own, make it executable and run it:

```sh
chmod +x LOA-Dock_<version>_amd64.AppImage
./LOA-Dock_<version>_amd64.AppImage
```

It needs a 64-bit x86 desktop and is built on the current Ubuntu LTS release, so older distributions may not run it. If it reports that FUSE is missing, install your distribution's FUSE 2 package or start it with `APPIMAGE_EXTRACT_AND_RUN=1`. If pages stay blank, which can happen with NVIDIA drivers, start it with `WEBKIT_DISABLE_DMABUF_RENDERER=1`.

These features work differently on Linux:

- **Auto-Sync** (LOA Logs on Neria) and the **global hotkey** are only available on Windows.
- **Start at login** adds `loa-dock.desktop` to `~/.config/autostart`. Turn it on again if you move the AppImage.
- Only `https://` links open in your browser.
- Some desktops, such as GNOME, need an extension to show tray icons. If LOA Dock is hidden and you see no icon, start it again to bring the window back.

### Updates

LOA Dock updates itself: click the version button in the titlebar when a new version is available. On Linux this replaces the AppImage in place, keeping its file name; if LOA Dock cannot write to it, the release page opens instead.

### Verify your download

The Windows installer has no code-signing certificate, so SmartScreen may show "Windows protected your PC" and Microsoft Defender may report a false positive. The `.sig` file next to each download is its Ed25519 signature, which the in-app updater checks before it installs anything. To check it yourself, download both files into a copy of this repository and run this with [Node.js](https://nodejs.org/) (replace `<version>`, and use the `.AppImage` names on Linux):

```sh
node scripts/ed25519-release.mjs verify --in LOA-Dock_<version>_x64-setup.exe --sig LOA-Dock_<version>_x64-setup.exe.sig --pubkey f8b0f800ade2daece35220d03733f28fabf5e4771fb68c3ce44cda5bfb8888dd
```

No output means the signature is valid; on Windows you can then choose **More info → Run anyway**. You can report a false positive to [Microsoft](https://www.microsoft.com/wdsi/filesubmission). If the check fails, delete the file and download it again from the release page.

## Default Sites

Configured in `config.json` on first launch. If that file cannot be read later, LOA Dock starts with these defaults and keeps your file as `config.json.bad`.

- **Neria** (`https://neria.lol/`) *(kept alive in the background by default)*
- **Lost Ark Bible** (`https://lostark.bible/`)
- **LOA Sim** (`https://loa-sim.pages.dev/`)
- **Loseii** (`https://www.loseii.com/`)
- **Maxroll Upgrade Calculator** (`https://maxroll.gg/lost-ark/upgrade-calculator`)
- **Honing Forecast** (`https://honing-forecast.com/`)
- **Bid Calculator** (`https://lostarkstuff.vercel.app/bid-calculator`)

## Features

- **Low RAM footprint:** Inactive tabs automatically suspend and hibernate after an idle timeout (60s by default, or 60s when minimized/in tray) to free memory, while tabs marked **Keep alive** stay ready in the background.
- **Home page:** The button at the top of the sidebar opens it. It is closed, not hidden, when you open a website, so it uses no memory in the background.
- **Tabs inside each website:** The titlebar shows the open tabs of the active website, up to 12. Each website returns to the tab you used last, and the tooltip of its sidebar icon says how many are open when there is more than one.
  - Middle-click, `Ctrl+Click` and links that open a new window get their own tab when they lead to one of your websites. Other links still open in your browser.
  - Background tabs sleep on the same timers and reopen where they were. **Keep alive** covers only a website's first tab.
  - Extra tabs last until you quit LOA Dock; they are not saved in `config.json`.
- **Custom titlebar** that follows the light, dark or system theme:
  - **Back, forward and reload** buttons (`Alt+Left`, `Alt+Right`, `Ctrl+R`) next to the address.
  - **Address bar** for the active tab: type an `http://` or `https://` address and press Enter, or copy the current one.
  - **Always-on-Top Pin** button (`Ctrl+Shift+P`) to keep LOA Dock pinned above your game or other windows.
  - **Zoom chip** (for example `110%`) while the active site is not at 100%. Click it to reset.
- **Auto-Sync (LOA Logs / Neria, Windows):** Edit the Neria website and open the **Auto-Sync** tab to give `neria.lol` read-only access to your LOA Logs `encounters.db`. LOA Dock links it at `%USERPROFILE%\NeriaData\encounters.db`, replacing any other file already there.
- **Global Quick Summon / Hide Hotkey (Windows):** Press `Ctrl+Shift+L` (default) from anywhere—even while hidden in the system tray—to show or hide LOA Dock. Configurable or disableable via Settings or `globalHotkey` in `config.json`.
- **Per-app zoom persistence:** Zoom individual sites between `50%` and `200%` (`0.50`–`2.00`) using `Ctrl+`, `Ctrl-`, `Ctrl+0`, or `Ctrl+Scroll` while keeping the app chrome locked at 100%. Saved per app via `zoomFactor` in `config.json`.
- **Custom CSS per website:** Right-click an app, choose edit, and open the **Custom CSS** tab to restyle that site. It applies on save and every time the site opens, on the configured domain only (with or without `www.`). Saved per app via `customCss` in `config.json` (up to 64 KB).
- **Light, dark and system theme:** Toggle light and dark from the titlebar, or pick any of the three in **Settings → Appearance**. Dark is the default.
- **English and Brazilian Portuguese:** Choose the interface language under **Settings → General**. Saved as `language` (`en` or `pt-BR`) in `config.json`.
- **Highlight color:** Pick the color that marks the active app under **Settings → Appearance**. Saved as `accentColor` (`#RRGGBB`) in `config.json`.
- **Customizable sidebar:**
  - Click **+** to add any custom website (automatically fetches the site's icon directly, or lets you upload a custom PNG/JPEG).
  - Drag and drop apps in the sidebar (or press `Alt+Up` / `Alt+Down`) to reorder them.
  - Right-click any app to reload it, go to its home page, copy its URL, open it in your browser, sleep it immediately, toggle **Keep alive**, move it up or down, edit it, or remove it.
- **Built-in Settings Drawer (`⚙` in sidebar):**
  - **Sleep timers:** Quick presets (*Aggressive 15 s*, *Balanced 60 s*, the default, *Relaxed 5 min*) plus custom `0`–`86400`s inputs for inactive tabs and minimized/tray state.
  - **Windows behavior** (**System behavior** on Linux): Toggle *Minimize to system tray*, *Close button hides to system tray*, and *Start with Windows* (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) or *Start at login* (XDG autostart).
  - **Global hotkey (Windows):** Enable/disable and reconfigure the show/hide shortcut live.
  - **Reset default list:** Replace every website in the sidebar with the default list.
  - Shares the blurred live-page backdrop with the Add/Edit Website overlay and unloads the overlay webview on close for 0 MB idle RAM.
- **System tray support:** Minimizes and closes to the system tray by default so it stays out of your way while in-game.

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+L` | Global quick summon / hide window (Windows; default, configurable in Settings) |
| `Ctrl+Shift+P` | Toggle Always-on-Top pin |
| `Ctrl+1`–`Ctrl+9` | Switch to app by position |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle through apps |
| `Ctrl+T` | Open a new tab in the active website |
| `Ctrl+W` | Close the active tab, unless it is the website's only one |
| `Ctrl+L` | Edit the address |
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

On Linux, use `src-tauri/Cargo.toml` and first install the libraries listed in [`release.yml`](.github/workflows/release.yml) (Ubuntu package names).

To package that build as the installer, install the Tauri CLI (`cargo install tauri-cli --version 2.12.6 --locked`) and run this from `src-tauri`. The first run downloads NSIS.

```powershell
cargo tauri bundle --no-sign --no-binary-patching --bundles nsis --config tauri.loadock.conf.json
```

For the AppImage, run the same command on Linux with `--bundles appimage`. The first run downloads the AppImage tools.
