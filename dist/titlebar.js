"use strict";

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;

let appName = "";
let rail = null;

let renderedIconKey = null;

function render() {
  const tab = rail && rail.tabs ? rail.tabs.find((t) => t.id === rail.activeId) : null;
  const pageEl = document.getElementById("title-page");
  const sepEl = document.getElementById("title-sep");
  const appEl = document.getElementById("title-app");
  const iconEl = document.getElementById("title-icon");

  pageEl.textContent = tab ? tab.name : "";
  appEl.textContent = appName;
  sepEl.classList.toggle("hidden", !tab);
  document.title = tab ? `${tab.name} — ${appName}` : appName;

  const iconKey = tab ? `${tab.id}|${tab.icon}|${tab.name}` : "";
  if (iconKey === renderedIconKey) return;
  renderedIconKey = iconKey;

  iconEl.textContent = "";
  iconEl.classList.remove("has-img");
  if (!tab) return;

  const src = resolveIconUrl(tab.icon);
  if (src) {
    const img = document.createElement("img");
    img.alt = "";
    img.draggable = false;
    img.decoding = "async";
    img.src = src;
    img.onerror = () => {
      img.remove();
      iconEl.classList.remove("has-img");
      iconEl.textContent = initials(tab.name);
    };
    iconEl.classList.add("has-img");
    iconEl.appendChild(img);
  } else {
    iconEl.textContent = initials(tab.name);
  }
}

function setMaximized(maximized) {
  document.body.classList.toggle("maximized", !!maximized);
  const btn = document.getElementById("max-btn");
  const label = maximized ? "Restore" : "Maximize";
  btn.title = label;
  btn.setAttribute("aria-label", label);
}

function setFocused(focused) {
  document.body.classList.toggle("blurred", !focused);
}

function setupDragRegion() {
  const region = document.getElementById("titlebar");
  region.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    if (e.target.closest(".ctl")) return;
    e.preventDefault();
    // Native move loop swallows the second click, so detect double-click on mousedown.
    if (e.detail === 2) {
      invoke("titlebar_action", { action: "toggle-maximize" });
    } else {
      invoke("titlebar_action", { action: "drag" });
    }
  });
}

async function init() {
  setupDragRegion();

  document.getElementById("min-btn").addEventListener("click", () => {
    invoke("titlebar_action", { action: "minimize" });
  });
  document.getElementById("max-btn").addEventListener("click", () => {
    invoke("titlebar_action", { action: "toggle-maximize" });
  });
  document.getElementById("close-btn").addEventListener("click", () => {
    invoke("titlebar_action", { action: "close" });
  });

  let focusReceived = false;
  await Promise.all([
    listen("rail-state-changed", (event) => {
      rail = event.payload;
      render();
    }),
    listen("active-app-changed", (event) => {
      if (rail && typeof event.payload === "string") {
        rail = { ...rail, activeId: event.payload };
        render();
      }
    }),
    listen("titlebar-focused", (event) => {
      focusReceived = true;
      setFocused(event.payload === true);
    }),
    listen("titlebar-maximized", (event) => {
      setMaximized(event.payload === true);
    }),
  ]);

  const state = await invoke("get_titlebar_state");
  if (state) {
    appName = state.appName || "";
    rail = state.rail;
    setMaximized(state.maximized);
    if (!focusReceived) setFocused(state.focused);
    render();
  }
}

init();
