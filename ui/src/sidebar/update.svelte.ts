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
  title = $state("Check for updates");
  busy = $state(false);
  pending = $state.raw<UpdateInfo | null>(null);
  #resetTimer: ReturnType<typeof setTimeout> | undefined;
  #announce: (message: string) => void;

  constructor(announce: (message: string) => void) {
    this.#announce = announce;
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

  #show(status: typeof this.status, title: string, announcement = title) {
    this.status = status;
    this.title = title;
    this.#announce(announcement);
  }

  #rest() {
    this.status = "idle";
    this.title = this.version ? `Check for updates (v${this.version})` : "Check for updates";
  }

  #offer(info: UpdateInfo | null) {
    if (!info?.updateAvailable) return;
    const known = this.pending?.latestVersion === info.latestVersion;
    this.pending = info;
    clearTimeout(this.#resetTimer);
    this.status = "idle";
    this.title = `Update available: v${info.latestVersion} — Click to ${
      info.canSelfUpdate ? "install & restart" : "open download page"
    }`;
    // A manual check reports the same release through both its reply and the event.
    if (!known) this.#announce(`Update v${info.latestVersion} available`);
  }

  async #check() {
    if (this.busy) return;
    this.busy = true;
    clearTimeout(this.#resetTimer);
    this.status = "idle";
    this.title = "Checking GitHub for updates...";
    try {
      const info = await invoke<UpdateInfo>("check_for_update");
      if (info?.updateAvailable) {
        this.#offer(info);
      } else {
        this.pending = null;
        this.#show("current", `Up to date (v${info?.currentVersion || this.version || "latest"})`);
        this.#resetTimer = setTimeout(() => this.#rest(), 3000);
      }
    } catch (error) {
      this.#show("error", `Update check failed: ${error}`);
      this.#resetTimer = setTimeout(() => this.#rest(), 4500);
    } finally {
      this.busy = false;
    }
  }

  async #install(info: UpdateInfo) {
    if (this.busy) return;
    this.busy = true;
    clearTimeout(this.#resetTimer);
    const target = `v${info.latestVersion}`;
    this.status = "idle";
    this.title = `Downloading & verifying ${target}...`;
    this.#announce(`Downloading update ${target}`);
    try {
      const result = await invoke<InstallResult>("install_update");
      if (result?.restarting) {
        this.#show("idle", result.message || `Restarting to ${target}...`);
        return; // Stay busy until the process exits.
      }
      if (!result?.openedBrowser) this.pending = null;
      this.#show(result?.openedBrowser ? "idle" : "current", result?.message || "Update ready");
    } catch (error) {
      this.#show("error", `Update failed: ${error}`);
      this.#resetTimer = setTimeout(() => this.#offer(info), 5000);
    }
    this.busy = false;
  }
}
