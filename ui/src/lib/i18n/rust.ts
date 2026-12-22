// Kept free of Svelte and DOM code: scripts/check-persistent-read-files.mjs runs this file directly.

const PLACEHOLDER = /\{(\w*)\}/;
let patterns: { regex: RegExp; names: string[]; text: string }[] | undefined;

/** Finds the template that produced `message` and fills its translation with the same values, in order. */
export function translateRust(message: string, templates: Record<string, string>): string {
  if (Object.hasOwn(templates, message)) return templates[message];
  patterns ??= Object.entries(templates)
    .filter(([source]) => PLACEHOLDER.test(source))
    .map(([source, text]) => {
      // Splitting on a capture group alternates literal text and placeholder names.
      const parts = source.split(PLACEHOLDER);
      const regex = parts
        .map((part, i) => (i % 2 ? "(.+)" : part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")))
        .join("");
      return { regex: new RegExp(`^${regex}$`, "s"), names: parts.filter((_, i) => i % 2), text };
    });
  for (const { regex, names, text } of patterns) {
    const values = regex.exec(message)?.slice(1);
    if (!values) continue;
    const next = [...names];
    return text.replace(/\{(\w*)\}/g, (_, name) => {
      const index = next.indexOf(name);
      next[index] = "\0";
      const value = values[index];
      return /^e(rr(or)?)?$/.test(name) ? translateRust(value, templates) : value;
    });
  }
  return message;
}
