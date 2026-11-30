"use strict";

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

let activeId = null;
let renderedIds = [];
let draggedId = null;
let dropTargetId = null;
let dropAfter = false;
const buttonsById = new Map();
const itemsById = new Map();
const renderedIconById = new Map();

function initials(name) {
  return name
    .trim()
    .split(/\s+/)
    .map((w) => w[0] || "")
    .join("")
    .slice(0, 2)
    .toUpperCase();
}

function resolveIconUrl(path) {
  if (typeof path !== "string" || !path) return null;
  if (/^icons\/[a-zA-Z0-9._-]+$/.test(path)) {
    return path;
  }
  const match = path.match(/^custom-icons\/([a-zA-Z0-9._-]+)$/);
  if (match) {
    return `http://appicon.localhost/${match[1]}`;
  }
  return null;
}

function describeTabStatus(tab, index) {
  const details = [];
  if (tab.loading) {
    details.push("Loading");
  }
  if (tab.keepAlive) {
    details.push("Keep-alive");
  } else if (tab.status === "hibernated") {
    details.push("Sleeping");
  } else if (tab.status === "suspended") {
    details.push("Suspended");
  }

  const shortcut = index < 9 ? `Ctrl+${index + 1}` : null;
  const statusPart = details.length > 0 ? ` — ${details.join(", ")}` : "";
  const shortcutPart = shortcut ? ` (${shortcut})` : "";
  return `${tab.name}${statusPart}${shortcutPart}`;
}

function announce(message) {
  const region = document.getElementById("sr-status");
  if (!region || !message) return;
  region.textContent = "";
  window.requestAnimationFrame(() => {
    region.textContent = message;
  });
}

function setActiveAppOptimistic(id) {
  activeId = id;
  buttonsById.forEach((btn, tabId) => {
    const isActive = tabId === id;
    btn.classList.toggle("active", isActive);
    if (isActive) {
      btn.setAttribute("aria-current", "page");
    } else {
      btn.removeAttribute("aria-current");
    }
  });
}

function selectApp(id) {
  setActiveAppOptimistic(id);
  invoke("switch_app", { id });
}

function clearDropIndicators() {
  itemsById.forEach((li) => {
    li.classList.remove("drop-before", "drop-after");
  });
  dropTargetId = null;
}

function setButtonGraphic(btn, tab) {
  const iconKey = `${tab.icon || ""}::${tab.name}`;
  if (renderedIconById.get(tab.id) === iconKey) {
    return;
  }
  renderedIconById.set(tab.id, iconKey);
  btn.textContent = "";

  const src = resolveIconUrl(tab.icon);
  if (src) {
    const img = document.createElement("img");
    img.width = 24;
    img.height = 24;
    img.alt = "";
    img.decoding = "async";
    img.draggable = false;
    img.src = src;
    img.onerror = () => {
      img.remove();
      btn.textContent = initials(tab.name);
    };
    btn.appendChild(img);
  } else {
    btn.textContent = initials(tab.name);
  }
}

function commitReorder(sourceId, targetId, insertAfter) {
  if (!sourceId || !targetId || sourceId === targetId) return;
  const nextOrder = renderedIds.filter((id) => id !== sourceId);
  const targetIdx = nextOrder.indexOf(targetId);
  if (targetIdx === -1) return;
  nextOrder.splice(insertAfter ? targetIdx + 1 : targetIdx, 0, sourceId);

  const unchanged = nextOrder.every((id, idx) => id === renderedIds[idx]);
  if (unchanged) return;

  invoke("reorder_apps", { orderedIds: nextOrder });
}

function renderAppList(tabs) {
  const focusedId =
    document.activeElement && document.activeElement.dataset
      ? document.activeElement.dataset.id
      : null;

  const container = document.getElementById("apps");
  container.textContent = "";
  buttonsById.clear();
  itemsById.clear();
  renderedIconById.clear();
  renderedIds = tabs.map((t) => t.id);

  tabs.forEach((tab, index) => {
    const li = document.createElement("li");
    li.className = "app-item";
    li.dataset.id = tab.id;

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "icon-btn";
    btn.draggable = true;
    btn.dataset.id = tab.id;
    btn.dataset.index = String(index);

    setButtonGraphic(btn, tab);

    btn.addEventListener("click", () => selectApp(tab.id));
    btn.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      invoke("show_app_context_menu", { id: tab.id });
    });

    btn.addEventListener("dragstart", (event) => {
      draggedId = tab.id;
      btn.classList.add("is-dragging");
      if (event.dataTransfer) {
        event.dataTransfer.effectAllowed = "move";
        event.dataTransfer.setData("text/plain", tab.id);
      }
    });

    btn.addEventListener("dragend", () => {
      btn.classList.remove("is-dragging");
      draggedId = null;
      clearDropIndicators();
    });

    li.addEventListener("dragover", (event) => {
      if (!draggedId || draggedId === tab.id) return;
      event.preventDefault();
      if (event.dataTransfer) {
        event.dataTransfer.dropEffect = "move";
      }
      const rect = li.getBoundingClientRect();
      const isAfter = event.clientY > rect.top + rect.height / 2;
      if (dropTargetId !== tab.id || dropAfter !== isAfter) {
        clearDropIndicators();
        dropTargetId = tab.id;
        dropAfter = isAfter;
        li.classList.add(isAfter ? "drop-after" : "drop-before");
      }
    });

    li.addEventListener("dragleave", (event) => {
      if (!li.contains(event.relatedTarget)) {
        li.classList.remove("drop-before", "drop-after");
      }
    });

    li.addEventListener("drop", (event) => {
      event.preventDefault();
      const sourceId = draggedId;
      const after = dropAfter;
      clearDropIndicators();
      if (sourceId && sourceId !== tab.id) {
        commitReorder(sourceId, tab.id, after);
      }
    });

    btn.addEventListener("keydown", (event) => {
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        invoke("show_app_context_menu", { id: tab.id });
        return;
      }
      if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        event.preventDefault();
        const dir = event.key === "ArrowUp" ? -1 : 1;
        invoke("move_app", { id: tab.id, direction: dir });
        return;
      }
      if (
        event.key === "ArrowDown" ||
        event.key === "ArrowUp" ||
        event.key === "Home" ||
        event.key === "End"
      ) {
        event.preventDefault();
        const total = renderedIds.length;
        if (total === 0) return;
        let nextIdx = index;
        if (event.key === "ArrowDown") nextIdx = (index + 1) % total;
        else if (event.key === "ArrowUp") nextIdx = (index - 1 + total) % total;
        else if (event.key === "Home") nextIdx = 0;
        else if (event.key === "End") nextIdx = total - 1;
        const nextBtn = buttonsById.get(renderedIds[nextIdx]);
        if (nextBtn) nextBtn.focus();
      }
    });

    li.appendChild(btn);
    container.appendChild(li);
    buttonsById.set(tab.id, btn);
    itemsById.set(tab.id, li);
  });

  if (focusedId && buttonsById.has(focusedId)) {
    buttonsById.get(focusedId).focus();
  }
}

function applyRailState(state) {
  if (!state || !Array.isArray(state.tabs)) return;

  const sameOrder =
    state.tabs.length === renderedIds.length &&
    state.tabs.every((t, i) => t.id === renderedIds[i]);
  if (!sameOrder) {
    renderAppList(state.tabs);
  }

  activeId = state.activeId || (state.tabs[0] ? state.tabs[0].id : null);

  let activeLoading = false;
  state.tabs.forEach((tab, index) => {
    const btn = buttonsById.get(tab.id);
    if (!btn) return;

    setButtonGraphic(btn, tab);

    const isActive = tab.id === activeId;
    if (isActive && tab.loading) {
      activeLoading = true;
    }

    btn.classList.toggle("active", isActive);
    btn.classList.toggle("is-loading", Boolean(tab.loading));
    btn.dataset.status = tab.status;
    btn.dataset.keepAlive = String(Boolean(tab.keepAlive));

    const label = describeTabStatus(tab, index);
    btn.title = `${label} — Drag to reorder, right-click for options`;
    btn.setAttribute("aria-label", label);

    if (isActive) {
      btn.setAttribute("aria-current", "page");
    } else {
      btn.removeAttribute("aria-current");
    }

    if (tab.loading) {
      btn.setAttribute("aria-busy", "true");
    } else {
      btn.removeAttribute("aria-busy");
    }
  });

  const backBtn = document.getElementById("back-btn");
  const forwardBtn = document.getElementById("forward-btn");
  const reloadBtn = document.getElementById("reload-btn");

  backBtn.disabled = !state.canGoBack;
  forwardBtn.disabled = !state.canGoForward;
  reloadBtn.classList.toggle("is-loading", activeLoading);
  reloadBtn.setAttribute("aria-busy", activeLoading ? "true" : "false");
}

async function init() {
  const initialState = await invoke("get_rail_state");
  if (initialState) {
    applyRailState(initialState);
  }

  await Promise.all([
    listen("rail-state-changed", (event) => {
      applyRailState(event.payload);
    }),
    listen("active-app-changed", (event) => {
      if (typeof event.payload === "string") {
        setActiveAppOptimistic(event.payload);
      }
    }),
    listen("rail-announcement", (event) => {
      if (typeof event.payload === "string") {
        announce(event.payload);
      }
    }),
  ]);

  document.getElementById("back-btn").addEventListener("click", () => {
    if (activeId) invoke("go_back", { id: activeId });
  });

  document.getElementById("forward-btn").addEventListener("click", () => {
    if (activeId) invoke("go_forward", { id: activeId });
  });

  document.getElementById("add-app-btn").addEventListener("click", () => {
    invoke("open_app_editor", { editId: null });
  });

  const reloadBtn = document.getElementById("reload-btn");
  reloadBtn.addEventListener("click", () => {
    if (activeId) invoke("reload_app", { id: activeId });
  });

  const updateBtn = document.getElementById("update-btn");
  let appVersion = "";
  let pendingUpdate = null;
  let updateBusy = false;
  let updateResetTimer = null;

  function setUpdateButtonState({
    loading = false,
    hasUpdate = false,
    upToDate = false,
    error = false,
    title = "",
  }) {
    updateBtn.classList.toggle("is-loading", loading);
    updateBtn.classList.toggle("has-update", hasUpdate);
    updateBtn.classList.toggle("is-up-to-date", upToDate);
    updateBtn.classList.toggle("has-error", error);
    updateBtn.setAttribute("aria-busy", loading ? "true" : "false");
    if (title) {
      updateBtn.title = title;
      updateBtn.setAttribute("aria-label", title);
    }
  }

  function applyAvailableUpdate(info) {
    if (!info || !info.updateAvailable) return;
    pendingUpdate = info;
    clearTimeout(updateResetTimer);
    const label = info.canSelfUpdate
      ? `Update available: v${info.latestVersion} — Click to install & restart`
      : `Update available: v${info.latestVersion} — Click to open download page`;
    setUpdateButtonState({ hasUpdate: true, title: label });
    announce(`Update v${info.latestVersion} available`);
  }

  async function runCheckForUpdate() {
    if (updateBusy) return;
    updateBusy = true;
    clearTimeout(updateResetTimer);
    setUpdateButtonState({ loading: true, title: "Checking GitHub for updates..." });
    try {
      const info = await invoke("check_for_update");
      if (info && info.updateAvailable) {
        applyAvailableUpdate(info);
      } else {
        pendingUpdate = null;
        const ver = (info && info.currentVersion) || appVersion || "latest";
        const msg = `Up to date (v${ver})`;
        setUpdateButtonState({ upToDate: true, title: msg });
        announce(msg);
        updateResetTimer = setTimeout(() => {
          setUpdateButtonState({
            title: appVersion ? `Check for updates (v${appVersion})` : "Check for updates",
          });
        }, 3000);
      }
    } catch (err) {
      const msg = `Update check failed: ${String(err)}`;
      setUpdateButtonState({ error: true, title: msg });
      announce(msg);
      updateResetTimer = setTimeout(() => {
        setUpdateButtonState({
          hasUpdate: Boolean(pendingUpdate),
          title: appVersion ? `Check for updates (v${appVersion})` : "Check for updates",
        });
      }, 4500);
    } finally {
      updateBusy = false;
    }
  }

  async function runInstallUpdate() {
    if (updateBusy) return;
    updateBusy = true;
    clearTimeout(updateResetTimer);
    const targetVer = pendingUpdate ? `v${pendingUpdate.latestVersion}` : "latest version";
    setUpdateButtonState({
      loading: true,
      hasUpdate: true,
      title: `Downloading & verifying ${targetVer}...`,
    });
    announce(`Downloading update ${targetVer}`);
    try {
      const res = await invoke("install_update");
      if (res && res.restarting) {
        setUpdateButtonState({
          loading: true,
          hasUpdate: true,
          title: res.message || `Restarting to ${targetVer}...`,
        });
        announce(res.message || "Restarting to apply update");
      } else {
        const msg = (res && res.message) || "Update ready";
        setUpdateButtonState({
          hasUpdate: Boolean(pendingUpdate && res && res.openedBrowser),
          upToDate: Boolean(res && !res.openedBrowser),
          title: msg,
        });
        announce(msg);
      }
    } catch (err) {
      const msg = `Update failed: ${String(err)}`;
      setUpdateButtonState({ error: true, hasUpdate: true, title: msg });
      announce(msg);
      updateResetTimer = setTimeout(() => {
        if (pendingUpdate) {
          applyAvailableUpdate(pendingUpdate);
        }
      }, 5000);
    } finally {
      updateBusy = false;
    }
  }

  invoke("get_app_version")
    .then((ver) => {
      if (typeof ver === "string" && ver) {
        appVersion = ver;
        if (!pendingUpdate && !updateBusy) {
          setUpdateButtonState({ title: `Check for updates (v${appVersion})` });
        }
      }
    })
    .catch(() => {});

  await Promise.all([
    listen("update-available", (event) => {
      applyAvailableUpdate(event.payload);
    }),
    listen("trigger-update-check", () => {
      if (pendingUpdate) {
        runInstallUpdate();
      } else {
        runCheckForUpdate();
      }
    }),
  ]);

  updateBtn.addEventListener("click", () => {
    if (pendingUpdate) {
      runInstallUpdate();
    } else {
      runCheckForUpdate();
    }
  });
}

init();
