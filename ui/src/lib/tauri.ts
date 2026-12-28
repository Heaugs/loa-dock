type Invoke = <T = unknown>(
  command: string,
  args?: Record<string, unknown> | ArrayBuffer,
  options?: { headers: Record<string, string> },
) => Promise<T>;
type Listen = <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;

declare global {
  interface Window {
    __TAURI__: { core: { invoke: Invoke }; event: { listen: Listen } };
    chrome?: { webview?: EventTarget };
  }
}

export const invoke = window.__TAURI__.core.invoke;
export const listen = window.__TAURI__.event.listen;

export interface Tab {
  id: string;
  name: string;
  icon: string;
  keepAlive: boolean;
  status: "active" | "awake" | "suspended" | "hibernated";
  loading: boolean;
  /** Open sub-tabs of this website, asleep ones included. */
  tabCount: number;
}

export interface SiteTab {
  id: string;
  /** Full page title. */
  title: string;
  /** `title` without the website's name at the end. */
  label: string;
  url: string;
  loading: boolean;
}

/** Sub-tabs of the active website, pushed to the titlebar through `site-tabs-changed`. */
export interface SiteTabsState {
  siteId: string;
  activeTabId: string;
  canCreate: boolean;
  tabs: SiteTab[];
}

export interface RailState {
  /** Home is showing; `activeId` is empty then. */
  home: boolean;
  activeId: string;
  canGoBack: boolean;
  canGoForward: boolean;
  tabs: Tab[];
  accentColor: string;
  language: string;
  /** Zoom of the active app. */
  zoomPercent: number;
}

export interface UpdateInfo {
  updateAvailable: boolean;
  currentVersion: string;
  latestVersion: string;
  canSelfUpdate: boolean;
}

export interface EditorContext {
  settings: boolean;
  overlayGeneration: number;
  editorGeneration: number;
  app: {
    id: string;
    name: string;
    url: string;
    icon: string;
    keepAlive: boolean;
    persistentReadFiles?: string[];
    customCss?: string;
  } | null;
  previewUrl: string | null;
  canDelete: boolean;
  loaLogsSync: { detectedPath: string | null; legacyLinkPath: string | null; exists: boolean } | null;
  accentColor: string;
  language: string;
}

export interface SettingsState {
  settings: {
    hibernateAfterSecs: number;
    minimizedHibernateAfterSecs: number;
    minimizeToTray: boolean;
    closeToTray: boolean;
    globalHotkey: string | null;
  };
  startWithWindows: boolean | null;
  startupError: string | null;
}
