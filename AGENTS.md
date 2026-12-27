# LOA Dock

Tauri 2 desktop app for Windows and Linux: Rust in `src-tauri/`, Svelte 5 pages in `ui/`.

## Checks

Run from the repository root, in this order. `ci.yml` and `release.yml` run the same checks on Windows and Linux.

```sh
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui check
pnpm --dir ui build
node scripts/check-dist-html.mjs
node scripts/check-persistent-read-files.mjs
node scripts/check-custom-css.mjs
node --check scripts/ed25519-release.mjs
cd src-tauri
cargo check --locked --bins
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release --bin loa-dock
```

## Repo map

- `ui/`: sidebar, titlebar and editor pages. Read `ui/README.md` for the IPC, i18n and CSP contracts.
- `src-tauri/src/`: app code. `platform.rs` holds shared and Windows platform code, `platform/linux.rs` is Linux, `updater.rs` is the self-updater.
- `src-tauri/src/*.js`: scripts injected into external websites, tested by `scripts/check-*.mjs`.
- `src-tauri/tauri.conf.json`: config compiled into both binaries, `loa-dock` included (see the pitfall below).
- `src-tauri/tauri.loadock.conf.json`: only read by `cargo tauri bundle --config`, for the installer and AppImage.
- `src-tauri/windows/loa-dock.wxs`: WiX template kept as a legacy fallback. Releases ship NSIS and AppImage.
- `.github/workflows/`: `ci.yml` checks branches and pull requests; `release.yml` publishes on `v*` tags.

## Known pitfalls

- **`dist/` first:** it is generated and ignored by Git, and Rust embeds it. Build `ui/` before any cargo step.
- **8.3 temp paths:** the Windows runner's temp dir contains `RUNNER~1`. Canonicalize `temp_dir()` in tests that validate or compare paths, and drop the `\\?\` prefix that adds (see the hardlink test in `config.rs`).
- **Temp dir under `AppData\Local`:** assert locations with `Path::starts_with` or `strip_prefix`, never a substring.
- **Compiled config:** `loa_dock.rs` names `tauri.loadock.conf.json`, but `tauri-codegen` only uses that path's folder and always loads `tauri.conf.json`. A CSP or `app` change made only in the loadock file has no effect.
- **Never change `identifier`:** the shipped app therefore stores its data under `com.local.dualwebapp`. A new value, or making the loadock file take effect, would hide every user's config, icons and logins unless a migration ships with it.
- **Commands that create webviews:** make them `async`. In a sync command, `add_child` deadlocks WebView2 on Windows.
- **Version bumps:** change `Cargo.toml`, `Cargo.lock` and both `tauri*.conf.json` together. The release job fails if the tag does not match `tauri.loadock.conf.json`.
- **Global hotkey thread:** do not filter its message loop; a filter hides the `WM_QUIT` that stops it and freezes the app.
