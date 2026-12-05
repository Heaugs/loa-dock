const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

document.addEventListener("contextmenu", (event) => event.preventDefault());

const MAX_UPLOAD_BYTES = 2 * 1024 * 1024;

const backdrop = document.getElementById("backdrop");
const titleEl = document.getElementById("editor-title");
const closeBtn = document.getElementById("close-btn");
const form = document.getElementById("editor-form");
const urlInput = document.getElementById("url-input");
const nameInput = document.getElementById("name-input");
const keepAliveInput = document.getElementById("keep-alive-input");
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

let editingId = null;
let currentIconRef = "";
let currentPreviewUrl = "";
let iconManuallySet = false;
let lastFetchedUrl = "";
let deleteArmed = false;
let resetArmed = false;
let busy = false;
let fetchTimer = null;

function closeEditor() {
  clearTimeout(fetchTimer);
  invoke("close_app_editor").catch(() => {});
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
  fetchIconBtn.disabled = state;
  uploadIconBtn.disabled = state;
  deleteBtn.disabled = state;
  resetDefaultsBtn.disabled = state;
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
  showError("");
  disarmConfirmButtons();
  clearTimeout(fetchTimer);

  const ctx = await invoke("get_editor_context");
  if (!ctx) return;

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
  urlInput.focus();
  urlInput.select();
}

backdrop.addEventListener("mousedown", (e) => {
  if (e.target === backdrop) {
    closeEditor();
  }
});

closeBtn.addEventListener("click", closeEditor);
cancelBtn.addEventListener("click", closeEditor);

urlInput.addEventListener("input", () => {
  updateIconPreview();
  clearTimeout(fetchTimer);
  if (!iconManuallySet && looksFetchableUrl(urlInput.value)) {
    fetchTimer = setTimeout(() => {
      autoFetchIcon(false);
    }, 650);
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
    });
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
    closeEditor();
  }
});

async function init() {
  await listen("editor-context-changed", () => {
    loadContext().catch(() => {});
  });
  await loadContext();
}

init();
