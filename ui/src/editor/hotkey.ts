// Turns key events into the names `parse_hotkey` in platform.rs accepts.
// Kept free of Svelte and DOM code: scripts/check-persistent-read-files.mjs runs this file directly.

type Key = Pick<
  KeyboardEvent,
  "type" | "key" | "keyCode" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey"
>;

/** Keys that keep their normal job: moving focus, saving, and closing the panel or the app. */
export function isHotkeyKeyIgnored({ key, ctrlKey, altKey, metaKey }: Key) {
  if (key === "F4") return altKey && !ctrlKey && !metaKey;
  return ["Tab", "Enter", "Escape"].includes(key) && !ctrlKey && !altKey && !metaKey;
}

// `keyCode` is the Windows virtual-key code, the same value RegisterHotKey uses on any keyboard layout.
function keyName(code: number) {
  if ((code >= 65 && code <= 90) || (code >= 48 && code <= 57)) return String.fromCharCode(code);
  if (code >= 112 && code <= 123) return `F${code - 111}`;
  return { 9: "Tab", 32: "Space", 192: "`" }[code];
}

/** `hotkey` is set once the combination is complete; until then `held` shows the pressed modifiers. */
export function hotkeyFromKey(event: Key): { hotkey?: string; held: string } {
  const modifiers = [
    event.ctrlKey && "Ctrl",
    event.altKey && "Alt",
    event.shiftKey && "Shift",
    event.metaKey && "Win",
  ].filter(Boolean);
  const key = event.type === "keydown" ? keyName(event.keyCode) : undefined;
  // Shift alone would take over normal typing, except with a function key.
  const complete =
    event.ctrlKey || event.altKey || event.metaKey || (event.shiftKey && key?.startsWith("F") && key.length > 1);
  if (key && complete) return { hotkey: [...modifiers, key].join("+"), held: "" };
  return { held: modifiers.map((name) => `${name}+`).join("") };
}
