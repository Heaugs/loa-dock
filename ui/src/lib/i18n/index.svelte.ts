import { en, type MessageKey } from "./en";
import { ptBR } from "./pt-br";
import { rustPtBR } from "./rust-pt-br";
import { translateRust } from "./rust";

export type { MessageKey };
export type Language = "en" | "pt-BR";

export const LANGUAGES: { code: Language; label: string }[] = [
  { code: "en", label: "English" },
  { code: "pt-BR", label: "Português (Brasil)" },
];

const MESSAGES: Record<Language, Record<MessageKey, string>> = { en, "pt-BR": ptBR };
export const LANGUAGE_KEY = "loa-dock-language";

const isLanguage = (value: unknown): value is Language => value === "en" || value === "pt-BR";

const stored = localStorage.getItem(LANGUAGE_KEY);
let current = $state<Language>(isLanguage(stored) ? stored : "en");

export const i18n = {
  get language() {
    return current;
  },
};

/** Shows a language in this page. config.json owns the value; localStorage only seeds the next first paint. */
export function applyLanguage(language: unknown) {
  if (!isLanguage(language)) return;
  current = language;
  document.documentElement.lang = language;
  localStorage.setItem(LANGUAGE_KEY, language);
}

/** Text for `key` in the current language, with `{name}` placeholders filled from `params`. */
export function t(key: MessageKey, params: Record<string, string | number> = {}) {
  return MESSAGES[current][key].replace(/\{(\w+)\}/g, (match, name) => String(params[name] ?? match));
}

/** Translates a message or error that Rust wrote in English. Keep the original in state and call this to show it. */
export function fromRust(message: unknown) {
  return current === "en" ? String(message) : translateRust(String(message), rustPtBR);
}
