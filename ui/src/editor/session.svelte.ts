/**
 * State of one open form, shared with the overlay shell. It decides when the overlay may close: never while
 * a request is in flight, except for the save that just finished.
 * scripts/check-persistent-read-files.mjs runs this file directly, so keep it free of DOM and `$lib` code.
 */
export class EditorSession {
  busy = $state(false);
  error = $state("");
  cssDirty = $state(false);
  #closing: { savedEditorGeneration: number | null } | null = null;

  /** Runs one request at a time and surfaces its failure in the form. */
  async run(task: () => Promise<unknown>) {
    if (this.busy) return false;
    this.error = "";
    this.busy = true;
    try {
      await task();
      return true;
    } catch (error) {
      this.error = String(error);
      return false;
    } finally {
      this.busy = false;
    }
  }

  /** Rust applies a saved website only after the overlay closes with the matching generation. */
  save(
    persist: () => Promise<unknown>,
    editorGeneration: number,
    close: (savedEditorGeneration: number) => void,
  ) {
    return this.run(async () => {
      await persist();
      close(editorGeneration);
    });
  }

  /** Returns whether the exit may start. */
  beginClose(savedEditorGeneration: number | null = null) {
    if (this.#closing || (this.busy && savedEditorGeneration === null)) return false;
    this.#closing = { savedEditorGeneration };
    return true;
  }

  /** Hands over the pending close once, whichever of the animation or its fallback timer ends first. */
  takeClose() {
    const closing = this.#closing;
    this.#closing = null;
    return closing;
  }

  /** Escape and outside clicks are easy to hit by accident, so they keep unsaved CSS. */
  canDismiss() {
    if (this.cssDirty && !this.busy) {
      this.error = "You have unsaved CSS. Save it, or choose Cancel to discard it.";
    }
    return !this.cssDirty;
  }
}
