import type { MessageKey } from "$lib/i18n/index.svelte";
import type { EditorContext } from "$lib/tauri";

// Kept free of Svelte and DOM code: scripts/check-persistent-read-files.mjs runs this file directly.

export const NERIA_ORIGIN = "https://neria.lol";
export const MAX_READ_FILES = 8;

export function parseUrl(raw: string) {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  try {
    return new URL(trimmed.includes("://") ? trimmed : `https://${trimmed}`);
  } catch {
    return null;
  }
}

export function httpsOrigin(raw: string) {
  const url = parseUrl(raw);
  return url?.protocol === "https:" ? url.origin : null;
}

interface WebsiteTab {
  value: string;
  label: MessageKey;
}

/**
 * Tabs for a website; `savedUrl` is null while adding one. Auto-Sync needs both URLs on the exact origin,
 * and `autoSync` is false where the app does not support it.
 */
export function websiteTabs(savedUrl: string | null, url: string, autoSync = true): WebsiteTab[] {
  if (savedUrl === null) return [{ value: "app", label: "website.tabApp" }];
  const sync =
    autoSync && httpsOrigin(url) === NERIA_ORIGIN && httpsOrigin(savedUrl) === NERIA_ORIGIN;
  const syncTab: WebsiteTab = { value: "sync", label: "website.tabSync" };
  return [
    { value: "app", label: "website.tabApp" },
    ...(sync ? [syncTab] : []),
    { value: "css", label: "website.tabCss" },
  ];
}

export function sameReadPath(a?: string | null, b?: string | null) {
  return Boolean(a && b && a.toLowerCase() === b.toLowerCase());
}

/** The linked LOA Logs database, through either its detected path or the NeriaData link. */
export function linkedDatabase(files: string[], sync: EditorContext["loaLogsSync"]) {
  return files.find(
    (path) => sameReadPath(path, sync?.detectedPath) || sameReadPath(path, sync?.legacyLinkPath),
  );
}

/** Appends new paths, ignoring duplicates and anything past the limit. */
export function addReadFiles(files: string[], added: string[]) {
  const next = [...files];
  for (const path of added) {
    if (next.length < MAX_READ_FILES && !next.some((old) => sameReadPath(old, path))) next.push(path);
  }
  return next;
}
