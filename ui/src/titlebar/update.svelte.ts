import { fromRust, t } from "$lib/i18n/index.svelte";
import { invoke, listen, type UpdateInfo } from "$lib/tauri";

interface InstallResult {
  restarting: boolean;
  openedBrowser: boolean;
  message: string;
}

/** Update button state: check, then install on the next click. The tray can trigger the same flow. */
export class UpdateController {
  /** Empty while loading and in builds without the updater; the button stays hidden. */
  version = $state("");
  status = $state<"idle" | "current" | "error">("idle");
  busy = $state(false);
  pending = $state.raw<UpdateInfo | null>(null);
  /** Builds the title on read, so it follows the language. */
  #title = $state.raw(() => t("update.check"));
  #resetTimer: ReturnType<typeof setTimeout> | undefined;
  #announce: (message: string) => void;

  constructor(announce: (message: string) => void) {
    this.#announce = announce;
  }

  get title() {
    return this.#title();
  }

  /** Short text beside the version while something is happening; the title holds the details. */
  get label() {
    if (this.busy) return t(this.pending ? "update.labelUpdating" : "update.labelChecking");
    if (this.status === "current") return t("update.labelCurrent");
    return this.status === "error" ? t("update.labelError") : "";
  }

  async start() {
    await Promise.all([
      listen<UpdateInfo>("update-available", ({ payload }) => this.#offer(payload)),
      listen("trigger-update-check", () => this.run()),
    ]);
    const version = await invoke<string>("get_app_version");
    if (!version) return;
    this.version = version;
    if (!this.pending && !this.busy) this.#rest();
  }

  run() {
    return this.pending ? this.#install(this.pending) : this.#check();
  }

  #show(status: typeof this.status, title: () => string) {
    this.status = status;
    this.#title = title;
    this.#announce(title());
  }

  #rest() {
    this.status = "idle";
    this.#title = () =>
      this.version ? t("update.checkVersion", { version: this.version }) : t("update.check");
  }

  #offer(info: UpdateInfo | null) {
    if (!info?.updateAvailable) return;
    const known = this.pending?.latestVersion === info.latestVersion;
    this.pending = info;
    clearTimeout(this.#resetTimer);
    this.status = "idle";
    const version = info.latestVersion;
    this.#title = () =>
      t(info.canSelfUpdate ? "update.availableInstall" : "update.availableDownload", { version });
    // The background check and a manual one can report the same release.
    if (!known) this.#announce(t("update.available", { version }));
  }

  async #check() {
    if (this.busy) return;
    this.busy = true;
    clearTimeout(this.#resetTimer);
    this.status = "idle";
    this.#title = () => t("update.checking");
    this.#announce(t("update.checking"));
    try {
      const info = await invoke<UpdateInfo>("check_for_update");
      if (info?.updateAvailable) {
        this.#offer(info);
      } else {
        this.pending = null;
        const version = info?.currentVersion || this.version;
        this.#show("current", () => t("update.current", { version }));
        this.#resetTimer = setTimeout(() => this.#rest(), 3000);
      }
    } catch (error) {
      this.#show("error", () => t("update.checkFailed", { error: fromRust(error) }));
      this.#resetTimer = setTimeout(() => this.#rest(), 4500);
    } finally {
      this.busy = false;
    }
  }

  async #install(info: UpdateInfo) {
    if (this.busy) return;
    this.busy = true;
    clearTimeout(this.#resetTimer);
    const version = info.latestVersion;
    this.status = "idle";
    this.#title = () => t("update.verifying", { version });
    this.#announce(t("update.downloading", { version }));
    try {
      const result = await invoke<InstallResult>("install_update");
      if (result?.restarting) {
        this.#show("idle", () =>
          result.message ? fromRust(result.message) : t("update.restarting", { version }),
        );
        return; // Stay busy until the process exits.
      }
      if (!result?.openedBrowser) this.pending = null;
      this.#show(result?.openedBrowser ? "idle" : "current", () =>
        result?.message ? fromRust(result.message) : t("update.ready"),
      );
      if (!result?.openedBrowser) this.#resetTimer = setTimeout(() => this.#rest(), 3000);
    } catch (error) {
      this.#show("error", () => t("update.failed", { error: fromRust(error) }));
      this.#resetTimer = setTimeout(() => this.#offer(info), 5000);
    }
    this.busy = false;
  }
}
