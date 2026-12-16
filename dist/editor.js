const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

document.addEventListener("contextmenu", (event) => event.preventDefault());

const MAX_UPLOAD_BYTES = 2 * 1024 * 1024;
const BACKDROP_WAIT_MS = 135;

const backdrop = document.getElementById("backdrop");
const backdropImage = document.getElementById("overlay-backdrop");
const titleEl = document.getElementById("editor-title");
const editorTabs = document.getElementById("editor-tabs");
const tabEditBtn = document.getElementById("tab-edit");
const tabCssBtn = document.getElementById("tab-css");
const tabSyncBtn = document.getElementById("tab-sync");
const panelEdit = document.getElementById("panel-edit");
const panelCss = document.getElementById("panel-css");
const customCssInput = document.getElementById("custom-css-input");
const tabButtons = { edit: tabEditBtn, css: tabCssBtn, sync: tabSyncBtn };
const closeBtn = document.getElementById("close-btn");
const form = document.getElementById("editor-form");
const modalBody = form.querySelector(".modal-body");
const urlInput = document.getElementById("url-input");
const nameInput = document.getElementById("name-input");
const keepAliveInput = document.getElementById("keep-alive-input");
const readFilesSection = document.getElementById("read-files");
const readFilesNote = document.getElementById("read-files-note");
const autoSyncCard = document.getElementById("auto-sync-card");
const autoSyncStatus = document.getElementById("auto-sync-status");
const autoSyncPath = document.getElementById("auto-sync-path");
const autoSyncBtn = document.getElementById("auto-sync-btn");
const readFilesList = document.getElementById("read-files-list");
const readFilesDropzone = document.getElementById("read-files-dropzone");
const linkReadFileBtn = document.getElementById("link-read-file-btn");
const customizeDetails = document.getElementById("customize-details");
const iconImg = document.getElementById("icon-img");
const iconInitials = document.getElementById("icon-initials");
const iconStatus = document.getElementById("icon-status");
const iconDropzone = document.getElementById("icon-dropzone");
const iconFileInput = document.getElementById("icon-file-input");
const fetchIconBtn = document.getElementById("fetch-icon-btn");
const uploadIconBtn = document.getElementById("upload-icon-btn");
const clearIconBtn = document.getElementById("clear-icon-btn");
const deleteBtn = document.getElementById("delete-btn");
const resetDefaultsBtn = document.getElementById("reset-defaults-btn");
const cancelBtn = document.getElementById("cancel-btn");
const saveBtn = document.getElementById("save-btn");
const formError = document.getElementById("form-error");
const settingsBackdrop = document.getElementById("settings-backdrop");
const settingsForm = document.getElementById("settings-form");
const settingsError = document.getElementById("settings-error");
const settingsSave = document.getElementById("settings-save-btn");
const settingsSections = settingsForm.querySelectorAll("fieldset");
const presetButtons = [...settingsForm.querySelectorAll("[data-seconds]")];
const inactiveSeconds = document.getElementById("inactive-seconds");
const minimizedSeconds = document.getElementById("minimized-seconds");
const minimizeToTray = document.getElementById("minimize-to-tray");
const closeToTray = document.getElementById("close-to-tray");
const startWithWindows = document.getElementById("start-with-windows");
const startupHint = document.getElementById("startup-hint");
const hotkeyEnabled = document.getElementById("hotkey-enabled");
const globalHotkey = document.getElementById("global-hotkey");

let editingId = null;
let editorGeneration = 0;
let activeTab = "edit";
let savedCustomCss = "";
let readFilesOrigin = null;
let readFiles = [];
let loaLogsSync = null;
let currentIconRef = "";
let currentPreviewUrl = "";
let iconManuallySet = false;
let lastFetchedUrl = "";
let deleteArmed = false;
let resetArmed = false;
let busy = false;
let fetchTimer = null;
let contextRequest = 0;
let initialStartup = null;
let overlayGeneration = 0;
let clearedGeneration = 0;
let backdropUrl = null;
let backdropReady = Promise.resolve();
let finishBackdropWait = null;

function waitForBackdrop() {
  finishBackdropWait?.();
  backdropReady = new Promise((resolve) => {
    const finish = () => {
      clearTimeout(timer);
      finishBackdropWait = null;
      resolve();
    };
    const timer = setTimeout(finish, BACKDROP_WAIT_MS);
    finishBackdropWait = finish;
  });
}

function clearBackdropImage() {
  if (!backdropUrl) return;
  backdropImage.classList.remove("is-ready");
  backdropImage.removeAttribute("src");
  URL.revokeObjectURL(backdropUrl);
  backdropUrl = null;
}

function discardOverlayBackdrop(generation, keepPaintedBackdrop = false) {
  if (!Number.isSafeInteger(generation)) return;
  clearedGeneration = Math.max(clearedGeneration, generation);
  if (overlayGeneration <= clearedGeneration) {
    overlayGeneration = 0;
    finishBackdropWait?.();
    if (!keepPaintedBackdrop) clearBackdropImage();
  }
}

async function loadOverlayBackdrop(generation) {
  if (!generation || generation !== overlayGeneration || backdropUrl) return;
  const bytes = await invoke("get_overlay_backdrop", { overlayGeneration: generation }).catch(() => null);
  if (!bytes || generation !== overlayGeneration || backdropUrl) return;
  const data = new Uint8Array(bytes);
  if (!data.byteLength) return;

  const url = URL.createObjectURL(new Blob([data], { type: "image/jpeg" }));
  backdropUrl = url;
  backdropImage.src = url;
  try {
    await backdropImage.decode();
    if (backdropUrl === url && overlayGeneration === generation) {
      backdropImage.classList.add("is-ready");
      finishBackdropWait?.();
    }
  } catch {
    if (backdropUrl === url && overlayGeneration === generation) {
      clearBackdropImage();
      finishBackdropWait?.();
    }
  }
}

function closeEditor(savedEditorGeneration = null) {
  const saved = Number.isSafeInteger(savedEditorGeneration) && savedEditorGeneration === editorGeneration;
  if (busy && !saved) return;
  ++contextRequest;
  discardOverlayBackdrop(overlayGeneration, true);
  clearTimeout(fetchTimer);
  return invoke("close_app_editor", { savedEditorGeneration:
    Number.isSafeInteger(savedEditorGeneration) ? savedEditorGeneration : null }).catch(() => {});
}

// Esc and backdrop clicks are easy to hit by accident; Cancel and Close still discard.
function dismissEditor() {
  if (!backdrop.hidden && customCssInput.value !== savedCustomCss) {
    showError("You have unsaved CSS. Save it, or choose Cancel to discard it.");
    return;
  }
  closeEditor();
}

function showError(msg) {
  if (!msg) {
    formError.hidden = true;
    formError.textContent = "";
  } else {
    formError.textContent = String(msg);
    formError.hidden = false;
  }
}

function setStatus(msg) {
  iconStatus.textContent = msg;
}

function deriveInitials() {
  const name = nameInput.value.trim();
  if (name) {
    return name.slice(0, 2).toUpperCase();
  }
  const raw = urlInput.value.trim();
  if (raw) {
    try {
      const normalized = raw.includes("://") ? raw : `https://${raw}`;
      const host = new URL(normalized).hostname.replace(/^www\./, "");
      if (host) return host.slice(0, 2).toUpperCase();
    } catch {
      // Ignore partial URLs while typing
    }
  }
  return "?";
}

function updateIconPreview() {
  iconInitials.textContent = deriveInitials();
  if (currentPreviewUrl) {
    iconImg.src = currentPreviewUrl;
    iconImg.hidden = false;
    iconInitials.hidden = true;
    clearIconBtn.hidden = false;
  } else {
    iconImg.hidden = true;
    iconImg.removeAttribute("src");
    iconInitials.hidden = false;
    clearIconBtn.hidden = true;
  }
}

function disarmConfirmButtons() {
  deleteArmed = false;
  resetArmed = false;
  deleteBtn.textContent = "Remove website";
  resetDefaultsBtn.textContent = "Reset defaults";
}

function setBusy(state) {
  busy = state;
  saveBtn.disabled = state;
  closeBtn.disabled = state;
  cancelBtn.disabled = state;
  fetchIconBtn.disabled = state;
  uploadIconBtn.disabled = state;
  deleteBtn.disabled = state;
  resetDefaultsBtn.disabled = state;
  customCssInput.disabled = state;
  updateReadFilesControls();
}

function httpsOrigin(raw) {
  try {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const url = new URL(trimmed.includes("://") ? trimmed : "https://" + trimmed);
    return url.protocol === "https:" ? url.origin : null;
  } catch {
    return null;
  }
}

function isNeriaSyncAvailable() {
  return httpsOrigin(urlInput.value) === "https://neria.lol" && readFilesOrigin === "https://neria.lol";
}

function availableTabs() {
  if (!editingId) return ["edit"];
  return isNeriaSyncAvailable() ? ["edit", "css", "sync"] : ["edit", "css"];
}

function setActiveTab(tab) {
  const next = availableTabs().includes(tab) ? tab : "edit";
  if (activeTab !== next) {
    activeTab = next;
    modalBody?.scrollTo(0, 0);
  }
  updateReadFilesControls();
}

function sameReadPath(a, b) {
  return typeof a === "string" && typeof b === "string" && a.toLowerCase() === b.toLowerCase();
}

function linkedAutoSyncPath() {
  if (!loaLogsSync) return null;
  return readFiles.find((path) =>
    sameReadPath(path, loaLogsSync.detectedPath) || sameReadPath(path, loaLogsSync.legacyLinkPath)
  ) ?? null;
}

function updateReadFilesControls() {
  const origin = httpsOrigin(urlInput.value);
  const tabs = availableTabs();
  if (!tabs.includes(activeTab)) activeTab = "edit";
  editorTabs.hidden = tabs.length === 1;
  titleEl.hidden = tabs.length > 1;
  panelEdit.hidden = activeTab !== "edit";
  panelCss.hidden = activeTab !== "css";
  readFilesSection.hidden = activeTab !== "sync";
  for (const [tab, button] of Object.entries(tabButtons)) {
    button.hidden = !tabs.includes(tab);
    button.setAttribute("aria-selected", String(activeTab === tab));
    button.tabIndex = activeTab === tab ? 0 : -1;
  }
  const sameOrigin = isNeriaSyncAvailable();
  if (!sameOrigin) readFilesDropzone.classList.remove("is-dragover");
  readFilesNote.textContent = sameOrigin
    ? "This website can read linked files each time it opens. Changes take effect when you save."
    : origin
      ? "Save the new website origin before linking files. Saving removes existing links."
      : "File linking requires https://neria.lol.";
  const linkedAutoPath = linkedAutoSyncPath();
  const detected = Boolean(loaLogsSync?.exists);
  if (linkedAutoPath) {
    autoSyncCard.dataset.state = "linked";
    autoSyncStatus.textContent = "Linked (read-only)";
    autoSyncPath.textContent = linkedAutoPath;
    autoSyncPath.title = linkedAutoPath;
    autoSyncBtn.textContent = "Unlink";
    autoSyncBtn.className = "btn btn-secondary";
    autoSyncBtn.disabled = busy || !sameOrigin;
  } else if (detected) {
    autoSyncCard.dataset.state = "detected";
    autoSyncStatus.textContent = "Detected LOA Logs database (links via %USERPROFILE%\\NeriaData)";
    autoSyncPath.textContent = loaLogsSync.detectedPath ?? "";
    autoSyncPath.title = autoSyncPath.textContent;
    autoSyncBtn.textContent = "Enable Auto-Sync";
    autoSyncBtn.className = "btn btn-primary";
    autoSyncBtn.disabled = busy || !sameOrigin || readFiles.length >= 8;
  } else {
    autoSyncCard.dataset.state = "missing";
    autoSyncStatus.textContent = "Not found. Launch LOA Logs once or link a custom file below.";
    autoSyncPath.textContent = loaLogsSync?.detectedPath ?? "%LOCALAPPDATA%\\LOA Logs\\encounters.db";
    autoSyncPath.title = autoSyncPath.textContent;
    autoSyncBtn.textContent = "Enable Auto-Sync";
    autoSyncBtn.className = "btn btn-primary";
    autoSyncBtn.disabled = true;
  }
  linkReadFileBtn.disabled = busy || !sameOrigin || readFiles.length >= 8;
  for (const button of readFilesList.querySelectorAll("button")) button.disabled = busy;
}

function renderReadFiles() {
  readFilesList.replaceChildren(...readFiles.map((path, index) => {
    const row = document.createElement("li");
    const text = document.createElement("div");
    const name = document.createElement("strong");
    name.className = "read-file-name";
    name.textContent = path.split("\\").at(-1);
    const fullPath = document.createElement("span");
    fullPath.className = "read-file-path muted";
    fullPath.textContent = path;
    fullPath.title = path;
    text.append(name, fullPath);
    const button = document.createElement("button");
    button.type = "button";
    button.className = "link-btn link-danger";
    button.textContent = "Revoke";
    button.setAttribute("aria-label", "Revoke " + name.textContent);
    button.addEventListener("click", () => {
      readFiles.splice(index, 1);
      renderReadFiles();
      (readFilesList.querySelectorAll("button")[index] ??
        readFilesList.querySelector("button") ?? linkReadFileBtn).focus();
    });
    row.append(text, button);
    return row;
  }));
  updateReadFilesControls();
}

function looksFetchableUrl(raw) {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.includes(" ")) return false;
  try {
    const normalized = trimmed.includes("://") ? trimmed : `https://${trimmed}`;
    const u = new URL(normalized);
    return (u.protocol === "http:" || u.protocol === "https:") && u.hostname.includes(".");
  } catch {
    return false;
  }
}

async function autoFetchIcon(force) {
  const rawUrl = urlInput.value.trim();
  if (!rawUrl) {
    if (force) showError("Enter a website URL first.");
    return;
  }
  if (!force && (iconManuallySet || rawUrl === lastFetchedUrl || !looksFetchableUrl(rawUrl))) {
    return;
  }

  showError("");
  setStatus("Fetching icon...");
  fetchIconBtn.disabled = true;

  try {
    const res = await invoke("fetch_website_icon", {
      url: rawUrl,
      nameHint: nameInput.value.trim() || rawUrl,
    });
    if (urlInput.value.trim() !== rawUrl && !force) {
      return;
    }
    currentIconRef = res.icon;
    currentPreviewUrl = res.previewUrl;
    lastFetchedUrl = rawUrl;
    if (force) iconManuallySet = false;
    updateIconPreview();
    setStatus("Icon fetched from site");
  } catch (err) {
    lastFetchedUrl = rawUrl;
    if (force) {
      setStatus("No icon found — using initials");
      showError(String(err));
    } else {
      setStatus("No icon found — using initials");
    }
  } finally {
    fetchIconBtn.disabled = busy;
  }
}

async function handleImageFile(file) {
  if (!file) return;
  showError("");

  const allowedTypes = ["image/png", "image/jpeg", "image/jpg"];
  const lower = (file.name || "").toLowerCase();
  const hasAllowedExt =
    lower.endsWith(".png") || lower.endsWith(".jpg") || lower.endsWith(".jpeg");
  if (!allowedTypes.includes(file.type) && !hasAllowedExt) {
    showError("Only PNG and JPEG images are supported.");
    return;
  }
  if (file.size > MAX_UPLOAD_BYTES) {
    showError("Image is too large (maximum 2 MB).");
    return;
  }

  setStatus("Saving custom icon...");
  uploadIconBtn.disabled = true;

  try {
    const buf = await file.arrayBuffer();
    const hint = nameInput.value.trim() || urlInput.value.trim() || "custom";
    const name = hint.replace(/[^a-z0-9]/gi, "-").replace(/^-+|-+$/g, "").slice(0, 24);
    const res = await invoke("upload_custom_icon", buf, {
      headers: { "x-icon-name": name || "site" },
    });
    currentIconRef = res.icon;
    currentPreviewUrl = res.previewUrl;
    iconManuallySet = true;
    updateIconPreview();
    setStatus("Custom icon uploaded");
  } catch (err) {
    showError(String(err));
    setStatus("Upload failed");
  } finally {
    uploadIconBtn.disabled = busy;
    iconFileInput.value = "";
  }
}

async function loadContext() {
  const request = ++contextRequest;
  showError("");
  disarmConfirmButtons();
  clearTimeout(fetchTimer);

  const ctx = await invoke("get_editor_context");
  if (!ctx || request !== contextRequest || ctx.overlayGeneration <= clearedGeneration) return;
  if (ctx.overlayGeneration !== overlayGeneration) {
    clearBackdropImage();
    overlayGeneration = ctx.overlayGeneration;
    waitForBackdrop();
    loadOverlayBackdrop(overlayGeneration);
  }
  backdrop.hidden = ctx.settings;
  settingsBackdrop.hidden = !ctx.settings;
  if (ctx.settings) {
    await loadSettings(request);
  } else {
    loadWebsiteContext(ctx);
  }

  const isCurrent = () => request === contextRequest && ctx.overlayGeneration === overlayGeneration;
  await backdropReady;
  if (!isCurrent()) return;
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  if (!isCurrent()) return;
  await invoke("overlay_ready", {
    overlayGeneration: ctx.overlayGeneration,
    editorGeneration: ctx.editorGeneration,
  }).catch(() => {});
}

function loadWebsiteContext(ctx) {
  editorGeneration = ctx.editorGeneration;
  activeTab = "edit";
  backdrop.classList.toggle("is-editing", Boolean(ctx.app));
  modalBody?.scrollTo(0, 0);
  readFilesOrigin = ctx.app ? httpsOrigin(ctx.app.url) : null;
  readFiles = ctx.app?.persistentReadFiles ?? [];
  loaLogsSync = ctx.loaLogsSync ?? null;
  customCssInput.value = ctx.app?.customCss ?? "";
  // Read back: textareas normalize line endings.
  savedCustomCss = customCssInput.value;
  if (ctx.app) {
    editingId = ctx.app.id;
    titleEl.textContent = "Edit Website";
    saveBtn.textContent = "Save";
    urlInput.value = ctx.app.url || "";
    nameInput.value = ctx.app.name || "";
    keepAliveInput.checked = Boolean(ctx.app.keepAlive);
    currentIconRef = ctx.app.icon || "";
    currentPreviewUrl = ctx.previewUrl || "";
    iconManuallySet = Boolean(currentIconRef);
    lastFetchedUrl = urlInput.value.trim();
    deleteBtn.hidden = !ctx.canDelete;
    customizeDetails.open = true;
    setStatus(currentIconRef ? "Current icon" : "Using initials");
  } else {
    editingId = null;
    titleEl.textContent = "Add Website";
    saveBtn.textContent = "Add Website";
    urlInput.value = "";
    nameInput.value = "";
    keepAliveInput.checked = false;
    currentIconRef = "";
    currentPreviewUrl = "";
    iconManuallySet = false;
    lastFetchedUrl = "";
    deleteBtn.hidden = true;
    customizeDetails.open = false;
    setStatus("Fetches icon directly from site");
  }

  updateIconPreview();
  renderReadFiles();
  urlInput.focus();
  urlInput.select();
}

function highlightPreset(seconds) {
  for (const button of presetButtons) {
    button.setAttribute("aria-pressed", String(Number(button.dataset.seconds) === seconds));
  }
}

function matchPreset() {
  const seconds = inactiveSeconds.valueAsNumber;
  highlightPreset(seconds === minimizedSeconds.valueAsNumber ? seconds : null);
}

function setSettingsEnabled(enabled) {
  settingsSave.disabled = !enabled;
  for (const section of settingsSections) section.disabled = !enabled;
}

function showSettingsError(message) {
  settingsError.textContent = message;
  settingsError.hidden = !message;
  globalHotkey.removeAttribute("aria-invalid");
  if (message.startsWith("Invalid global hotkey")) {
    globalHotkey.setAttribute("aria-invalid", "true");
    globalHotkey.focus();
  }
}

async function loadSettings(request) {
  settingsForm.querySelector(".modal-body")?.scrollTo(0, 0);
  setSettingsEnabled(false);
  showSettingsError("");
  document.getElementById("settings-title").focus();
  try {
    const state = await invoke("get_settings_state");
    if (request !== contextRequest) return;
    const settings = state.settings;
    inactiveSeconds.value = settings.hibernateAfterSecs;
    minimizedSeconds.value = settings.minimizedHibernateAfterSecs;
    minimizeToTray.checked = settings.minimizeToTray;
    closeToTray.checked = settings.closeToTray;
    initialStartup = state.startWithWindows;
    startWithWindows.checked = initialStartup === true;
    startWithWindows.disabled = initialStartup === null;
    startupHint.textContent = state.startupError ?? "";
    hotkeyEnabled.checked = !!settings.globalHotkey;
    globalHotkey.value = settings.globalHotkey ?? globalHotkey.placeholder;
    globalHotkey.disabled = !hotkeyEnabled.checked;
    highlightPreset(state.preset);
    setSettingsEnabled(true);
  } catch (error) {
    if (request === contextRequest) showSettingsError(String(error));
  }
}

for (const button of presetButtons) {
  button.addEventListener("click", () => {
    inactiveSeconds.value = button.dataset.seconds;
    minimizedSeconds.value = button.dataset.seconds;
    matchPreset();
  });
}
inactiveSeconds.addEventListener("input", matchPreset);
minimizedSeconds.addEventListener("input", matchPreset);
hotkeyEnabled.addEventListener("change", () => {
  globalHotkey.disabled = !hotkeyEnabled.checked;
  if (globalHotkey.hasAttribute("aria-invalid")) showSettingsError("");
});
globalHotkey.addEventListener("input", () => {
  if (globalHotkey.hasAttribute("aria-invalid")) showSettingsError("");
});

settingsForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (settingsSave.disabled) return;
  const request = contextRequest;
  const settings = {
    hibernateAfterSecs: inactiveSeconds.valueAsNumber,
    minimizedHibernateAfterSecs: minimizedSeconds.valueAsNumber,
    minimizeToTray: minimizeToTray.checked,
    closeToTray: closeToTray.checked,
    globalHotkey: hotkeyEnabled.checked ? globalHotkey.value : null,
  };
  const start = startWithWindows.checked;
  const startChanged = initialStartup !== null && start !== initialStartup;
  showSettingsError("");
  setSettingsEnabled(false);
  try {
    await invoke("save_settings", { settings, startWithWindows: startChanged ? start : null });
  } catch (error) {
    if (request !== contextRequest) return;
    setSettingsEnabled(true);
    showSettingsError(String(error));
  }
});

settingsBackdrop.addEventListener("mousedown", (event) => {
  if (event.target === settingsBackdrop) closeEditor();
});
document.getElementById("settings-close-btn").addEventListener("click", closeEditor);
document.getElementById("settings-cancel-btn").addEventListener("click", closeEditor);

backdrop.addEventListener("mousedown", (e) => {
  if (e.target === backdrop) {
    dismissEditor();
  }
});

closeBtn.addEventListener("click", closeEditor);
cancelBtn.addEventListener("click", closeEditor);

tabEditBtn.addEventListener("click", () => setActiveTab("edit"));
tabCssBtn.addEventListener("click", () => setActiveTab("css"));
tabSyncBtn.addEventListener("click", () => setActiveTab("sync"));
editorTabs.addEventListener("keydown", (event) => {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight" && event.key !== "Home" && event.key !== "End") return;
  event.preventDefault();
  const tabs = availableTabs();
  const step = event.key === "ArrowLeft" ? -1 : 1;
  const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1
    : (tabs.indexOf(activeTab) + step + tabs.length) % tabs.length;
  setActiveTab(tabs[next]);
  tabButtons[activeTab].focus();
});

urlInput.addEventListener("input", () => {
  updateIconPreview();
  updateReadFilesControls();
  clearTimeout(fetchTimer);
  if (!iconManuallySet && looksFetchableUrl(urlInput.value)) {
    fetchTimer = setTimeout(() => {
      autoFetchIcon(false);
    }, 650);
  }
});

autoSyncBtn.addEventListener("click", async () => {
  if (autoSyncBtn.disabled) return;
  const linkedPath = linkedAutoSyncPath();
  if (linkedPath) {
    readFiles = readFiles.filter((path) => !sameReadPath(path, linkedPath));
    renderReadFiles();
    return;
  }
  const generation = editorGeneration;
  showError("");
  setBusy(true);
  try {
    const path = await invoke("link_loa_logs_db", { editorGeneration: generation });
    if (path && editorGeneration === generation &&
        !readFiles.some((existing) => sameReadPath(existing, path))) {
      readFiles.push(path);
      renderReadFiles();
    }
  } catch (err) {
    if (editorGeneration === generation) showError(String(err));
  } finally {
    setBusy(false);
  }
});

linkReadFileBtn.addEventListener("click", async () => {
  if (linkReadFileBtn.disabled) return;
  const generation = editorGeneration;
  showError("");
  setBusy(true);
  try {
    const path = await invoke("pick_persistent_read_file", { editorGeneration: generation });
    if (path && editorGeneration === generation &&
        !readFiles.some((existing) => sameReadPath(existing, path))) {
      readFiles.push(path);
      renderReadFiles();
    }
  } catch (err) {
    if (editorGeneration === generation) showError(String(err));
  } finally {
    setBusy(false);
  }
});

urlInput.addEventListener("blur", () => {
  clearTimeout(fetchTimer);
  autoFetchIcon(false);
});

nameInput.addEventListener("input", updateIconPreview);

fetchIconBtn.addEventListener("click", () => {
  clearTimeout(fetchTimer);
  autoFetchIcon(true);
});

uploadIconBtn.addEventListener("click", () => iconFileInput.click());
iconDropzone.addEventListener("click", () => iconFileInput.click());

iconFileInput.addEventListener("change", () => {
  if (iconFileInput.files && iconFileInput.files[0]) {
    handleImageFile(iconFileInput.files[0]);
  }
});

clearIconBtn.addEventListener("click", () => {
  currentIconRef = "";
  currentPreviewUrl = "";
  iconManuallySet = true;
  updateIconPreview();
  setStatus("Using initials");
});

iconDropzone.addEventListener("dragover", (e) => {
  e.preventDefault();
  iconDropzone.classList.add("is-dragover");
});

iconDropzone.addEventListener("dragleave", () => {
  iconDropzone.classList.remove("is-dragover");
});

iconDropzone.addEventListener("drop", (e) => {
  e.preventDefault();
  iconDropzone.classList.remove("is-dragover");
  const file = e.dataTransfer?.files?.[0];
  if (file) {
    handleImageFile(file);
  }
});

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  if (busy) return;
  showError("");
  clearTimeout(fetchTimer);

  const rawUrl = urlInput.value.trim();
  if (!rawUrl) {
    setActiveTab("edit");
    showError("Please enter a website URL.");
    urlInput.focus();
    return;
  }

  setBusy(true);
  try {
    // If adding a brand-new site and user hit Enter immediately before auto-fetch ran,
    // attempt a quick direct favicon fetch so the icon appears right away.
    if (!editingId && !currentIconRef && !iconManuallySet && looksFetchableUrl(rawUrl)) {
      setStatus("Fetching icon...");
      try {
        const res = await invoke("fetch_website_icon", {
          url: rawUrl,
          nameHint: nameInput.value.trim() || rawUrl,
        });
        currentIconRef = res.icon;
        currentPreviewUrl = res.previewUrl;
      } catch {
        // Fall back silently to initials if the site has no icon
      }
    }

    await invoke("save_app_entry", {
      existingId: editingId,
      name: nameInput.value.trim(),
      url: rawUrl,
      icon: currentIconRef,
      keepAlive: keepAliveInput.checked,
      editorGeneration,
      persistentReadFiles: httpsOrigin(rawUrl) === "https://neria.lol" ? readFiles : [],
      customCss: customCssInput.value,
    });
    await closeEditor(editorGeneration);
  } catch (err) {
    showError(String(err));
  } finally {
    setBusy(false);
  }
});

deleteBtn.addEventListener("click", async () => {
  if (!editingId || busy) return;
  if (!deleteArmed) {
    deleteArmed = true;
    resetArmed = false;
    resetDefaultsBtn.textContent = "Reset defaults";
    deleteBtn.textContent = "Confirm remove";
    return;
  }
  setBusy(true);
  try {
    await invoke("delete_app_entry", { id: editingId });
  } catch (err) {
    showError(String(err));
    disarmConfirmButtons();
  } finally {
    setBusy(false);
  }
});

resetDefaultsBtn.addEventListener("click", async () => {
  if (busy) return;
  if (!resetArmed) {
    resetArmed = true;
    deleteArmed = false;
    deleteBtn.textContent = "Remove website";
    resetDefaultsBtn.textContent = "Confirm reset";
    return;
  }
  setBusy(true);
  try {
    await invoke("reset_default_apps");
  } catch (err) {
    showError(String(err));
    disarmConfirmButtons();
  } finally {
    setBusy(false);
  }
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    dismissEditor();
  }
  if (e.key === "Tab" && !settingsBackdrop.hidden) {
    const focusable = settingsBackdrop.querySelectorAll("button:enabled, input:enabled");
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (e.shiftKey && (document.activeElement === first || document.activeElement.tabIndex < 0)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  }
});

window.addEventListener("pagehide", () => {
  ++contextRequest;
  discardOverlayBackdrop(overlayGeneration);
});

window.chrome?.webview?.addEventListener("message", ({ data }) => {
  if (data?.event === "overlay-backdrop-ready") {
    loadOverlayBackdrop(data.generation);
  } else if (data?.event === "overlay-backdrop-cleared") {
    discardOverlayBackdrop(data.generation);
  }
});

async function init() {
  await listen("editor-context-changed", () => loadContext().catch(() => {}));
  await listen("editor-drag-state", ({ payload }) => {
    if (payload.editorGeneration !== editorGeneration || busy) return;
    if (payload.hovering && isNeriaSyncAvailable()) {
      setActiveTab("sync");
    }
    readFilesDropzone.classList.toggle("is-dragover", !!payload.hovering && !readFilesSection.hidden);
  });
  await listen("editor-read-files-dropped", ({ payload }) => {
    readFilesDropzone.classList.remove("is-dragover");
    if (payload.editorGeneration !== editorGeneration || !isNeriaSyncAvailable() || busy) return;
    setActiveTab("sync");
    for (const path of payload.files) {
      if (readFiles.length < 8 && !readFiles.some((old) => old.toLowerCase() === path.toLowerCase())) {
        readFiles.push(path);
      }
    }
    renderReadFiles();
    if (!payload.files.length) showError("Drop a regular file using its full Windows path (up to 8 files). System aliases and folders are not supported.");
  });
  await loadContext();
}

init();
