"use strict";

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

let activeId = null;
let renderedIds = [];
const buttonsById = new Map();

function initials(name) {
  return name
    .trim()
    .split(/\s+/)
    .map((w) => w[0] || "")
    .join("")
    .slice(0, 2)
    .toUpperCase();
}

function isLocalIconPath(path) {
  return typeof path === "string" && /^icons\/[a-zA-Z0-9._-]+$/.test(path);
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

function renderAppList(tabs) {
  const container = document.getElementById("apps");
  container.textContent = "";
  buttonsById.clear();
  renderedIds = tabs.map((t) => t.id);

  tabs.forEach((tab, index) => {
    const li = document.createElement("li");
    li.className = "app-item";

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "icon-btn";
    btn.dataset.id = tab.id;
    btn.dataset.index = String(index);

    if (isLocalIconPath(tab.icon)) {
      const img = document.createElement("img");
      img.width = 24;
      img.height = 24;
      img.alt = "";
      img.decoding = "async";
      img.src = tab.icon;
      img.onerror = () => {
        img.remove();
        btn.textContent = initials(tab.name);
      };
      btn.appendChild(img);
    } else {
      btn.textContent = initials(tab.name);
    }

    btn.addEventListener("click", () => selectApp(tab.id));
    btn.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      invoke("show_app_context_menu", { id: tab.id });
    });
    btn.addEventListener("keydown", (event) => {
      if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        event.preventDefault();
        invoke("show_app_context_menu", { id: tab.id });
        return;
      }
      if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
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
  });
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

    const isActive = tab.id === activeId;
    if (isActive && tab.loading) {
      activeLoading = true;
    }

    btn.classList.toggle("active", isActive);
    btn.classList.toggle("is-loading", Boolean(tab.loading));
    btn.dataset.status = tab.status;
    btn.dataset.keepAlive = String(Boolean(tab.keepAlive));

    const label = describeTabStatus(tab, index);
    btn.title = `${label} — Right-click for options`;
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

  document.getElementById("reload-btn").addEventListener("click", () => {
    if (activeId) invoke("reload_app", { id: activeId });
  });
}

init();
