/** Text for an `aria-live` region. Clearing it first makes screen readers repeat an identical message. */
export class Announcer {
  message = $state("");
  #frame = 0;

  say(message: string) {
    cancelAnimationFrame(this.#frame);
    this.message = "";
    this.#frame = requestAnimationFrame(() => (this.message = message));
  }
}
