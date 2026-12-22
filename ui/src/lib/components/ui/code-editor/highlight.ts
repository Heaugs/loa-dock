/**
 * Incremental CSS highlighting with Shiki's JavaScript regex engine (no WASM, no eval, so it runs under
 * `script-src 'self'`). Each line keeps the grammar state around it, so an edit re-tokenizes only from the
 * changed line until the state matches the previous run again.
 */
import css from "@shikijs/langs/css";
import dark from "@shikijs/themes/github-dark-default";
import light from "@shikijs/themes/github-light-default";
import { createHighlighterCoreSync, type GrammarState } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";

const themes = { dark: "github-dark-default", light: "github-light-default" } as const;
const highlighter = createHighlighterCoreSync({
  themes: [dark, light],
  langs: [css],
  engine: createJavaScriptRegexEngine(),
});

export interface Line {
  text: string;
  tokens: { content: string; color?: string }[];
  before?: GrammarState;
  after?: GrammarState;
}

function sameState(a?: GrammarState, b?: GrammarState) {
  if (!a || !b) return a === b;
  const [left, right] = [a.getInternalStack(), b.getInternalStack()];
  return Boolean(left && right && left.equals(right));
}

/** `previous` must come from the same mode. */
export function highlightCss(code: string, mode: "dark" | "light", previous: Line[] = []): Line[] {
  const texts = code.split("\n");
  const shared = Math.min(texts.length, previous.length);
  let prefix = 0;
  while (prefix < shared && texts[prefix] === previous[prefix].text) prefix++;
  let suffix = 0;
  while (
    suffix < shared - prefix &&
    texts[texts.length - 1 - suffix] === previous[previous.length - 1 - suffix].text
  ) {
    suffix++;
  }

  const lines = previous.slice(0, prefix);
  const offset = previous.length - texts.length;
  for (let index = prefix; index < texts.length; index++) {
    const before = lines[index - 1]?.after;
    if (index >= texts.length - suffix && sameState(before, previous[index + offset].before)) {
      return lines.concat(previous.slice(index + offset));
    }
    const result = highlighter.codeToTokens(texts[index], {
      lang: "css",
      theme: themes[mode],
      grammarState: before,
      // Keeps typing responsive in minified CSS; longer lines stay plain.
      tokenizeMaxLineLength: 2000,
    });
    lines.push({
      text: texts[index],
      tokens: result.tokens[0] ?? [],
      before,
      after: result.grammarState,
    });
  }
  return lines;
}
