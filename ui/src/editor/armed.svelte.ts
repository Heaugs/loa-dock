import { onDestroy } from "svelte";

const DISARM_MS = 4000;

/** Two-click confirmation for one destructive button. Create it while a component initializes. */
export class Armed {
  active = $state(false);
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    onDestroy(() => this.disarm());
  }

  /** Returns true on the confirming click; the first one only arms the button for a few seconds. */
  confirm() {
    if (this.active) {
      this.disarm();
      return true;
    }
    this.active = true;
    this.#timer = setTimeout(() => this.disarm(), DISARM_MS);
    return false;
  }

  disarm() {
    clearTimeout(this.#timer);
    this.active = false;
  }
}
