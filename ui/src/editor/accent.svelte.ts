import { toast } from "svelte-sonner";
import { fromRust } from "$lib/i18n/index.svelte";
import { invoke } from "$lib/tauri";
import { applyAccent, DEFAULT_ACCENT } from "$lib/theme";

const SAVE_DELAY_MS = 120;

/**
 * Highlight color. Picking paints this page at once; Rust then saves it to config.json and pushes it to the
 * sidebar and titlebar with the rail state. Saves are debounced because dragging emits every frame.
 */
class Accent {
  current = $state(DEFAULT_ACCENT);
  #saved = DEFAULT_ACCENT;
  #timer: ReturnType<typeof setTimeout> | undefined;

  reset(color: string) {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.current = this.#saved = color;
  }

  set(color: string) {
    this.current = color;
    applyAccent(color);
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.flush(), SAVE_DELAY_MS);
  }

  async flush() {
    if (this.#timer === undefined) return;
    clearTimeout(this.#timer);
    this.#timer = undefined;
    const color = this.current;
    try {
      await invoke("set_accent_color", { color });
      this.#saved = color;
    } catch (error) {
      if (this.current !== color) return;
      this.current = this.#saved;
      applyAccent(this.#saved);
      toast.error(fromRust(error));
    }
  }
}

export const accent = new Accent();
