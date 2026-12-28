# LOA Dock

The idea is a lightweight desktop app that groups together the most-used Lost Ark tools in one place.

Instead of keeping a pile of browser tabs open in the background while playing, **LOA Dock** gives you quick sidebar access to your favorite Lost Ark websites while focusing on using as little RAM as possible.

*(Yes i know, it's basically a browser in a nutshell.)*

## Download

https://github.com/Heaugs/loa-dock/releases/

**Coming from v1.0.6 or another portable version?** Close LOA Dock, run the installer once, then delete the old `loa-dock.exe`. Your websites and settings are kept. If you use **Start with Windows**, turn it on again in the installed app.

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

- **Low-RAM hibernation:** Sleeps inactive sites and sub-tabs in the background (with optional **Keep alive** per site).
- **Per-site tabs & URL bar:** Open multiple tabs per pinned site (`Ctrl+T`, middle-click) with a compact address bar and clean tab titles.
- **Customizable UI:** Add, edit, reorder, and style sites with custom icons, per-site **Custom CSS**, light/dark theme, accent color, and **EN / PT-BR**.
- **Auto-Sync (Neria):** Optional read-only sync with LOA Logs (`encounters.db`) on Windows.
- **System tray:** Global shortcut (`Ctrl+Shift+L`) and tray integration.
