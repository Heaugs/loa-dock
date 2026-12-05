"use strict";

const invoke = window.__TAURI__.core.invoke;
const listen = window.__TAURI__.event.listen;
const pinButton = document.getElementById("pin-btn");
const powerPill = document.getElementById("power-pill");
const copyButton = document.getElementById("copy-url-btn");
const feedback = document.getElementById("titlebar-feedback");

let appName = "";
let rail = null;
let copyTimer;
let powerTimer;
let sleepingTabs = false;
let renderedAppId = null;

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
  copyButton.hidden = !tab;
  if (renderedAppId !== tab?.id) {
    renderedAppId = tab?.id;
    clearTimeout(copyTimer);
    copyButton.textContent = "Copy URL";
  }
  if (rail?.power && !powerTimer) renderPower();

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

function renderPower() {
  const { awake, sleeping } = rail.power;
  powerPill.textContent = `${awake} awake · ${sleeping} sleeping`;
  powerPill.disabled = false;
}

function setPinned(pinned) {
  pinButton.setAttribute("aria-pressed", String(pinned));
  pinButton.title = pinned ? "Unpin from top (Ctrl+Shift+P)" : "Pin on top (Ctrl+Shift+P)";
}

async function refreshWorkingSet() {
  if (powerPill.classList.contains("has-warning")) return;
  const mb = await invoke("get_working_set_mb").catch(() => null);
  if (powerPill.classList.contains("has-warning")) return;
  powerPill.title = mb === null
    ? "Click to sleep all inactive tabs"
    : `Working set: ${mb} MB — Click to sleep all inactive tabs`;
  powerPill.setAttribute("aria-description", powerPill.title);
}

async function sleepInactiveTabs() {
  if (sleepingTabs) return;
  sleepingTabs = true;
  const count = await invoke("sleep_all_inactive_tabs").catch(() => null);
  sleepingTabs = false;
  const message = count === null ? "Could not sleep tabs"
    : count === 0 ? "No inactive tabs to sleep"
    : `Put ${count} ${count === 1 ? "tab" : "tabs"} to sleep`;
  showPowerFeedback(message, 1600);
}

function showPowerFeedback(message, duration, warning = false) {
  clearTimeout(powerTimer);
  const hadWarning = powerPill.classList.contains("has-warning");
  powerPill.textContent = message;
  powerPill.classList.toggle("has-warning", warning);
  if (warning) powerPill.title = message;
  else if (hadWarning) refreshWorkingSet();
  feedback.textContent = message;
  powerTimer = setTimeout(() => {
    powerTimer = undefined;
    powerPill.classList.remove("has-warning");
    if (warning) refreshWorkingSet();
    if (rail?.power) renderPower();
  }, duration);
}

async function copyUrl() {
  const id = renderedAppId;
  const copied = await invoke("copy_active_app_url").catch(() => false);
  const message = copied ? "Copied" : "Copy failed";
  feedback.textContent = message;
  if (id !== renderedAppId) return;
  clearTimeout(copyTimer);
  copyButton.textContent = message;
  copyTimer = setTimeout(() => {
    copyButton.textContent = "Copy URL";
  }, 1600);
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
    if (e.target.closest("button")) return;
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

  pinButton.addEventListener("click", () => {
    invoke("toggle_always_on_top").catch(() => {});
  });
  powerPill.addEventListener("pointerenter", refreshWorkingSet);
  powerPill.addEventListener("focus", refreshWorkingSet);
  powerPill.addEventListener("click", sleepInactiveTabs);
  copyButton.addEventListener("click", copyUrl);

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
  let pinReceived = false;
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
    listen("always-on-top-changed", (event) => {
      pinReceived = true;
      setPinned(event.payload === true);
    }),
    listen("settings-warning", (event) => {
      if (typeof event.payload === "string") {
        showPowerFeedback(`Settings saved. ${event.payload}`, 9000, true);
      }
    }),
  ]);

  const state = await invoke("get_titlebar_state");
  if (state) {
    appName = state.appName || "";
    rail ??= state.rail;
    setMaximized(state.maximized);
    if (!focusReceived) setFocused(state.focused);
    if (!pinReceived) setPinned(state.alwaysOnTop);
    render();
  }
}

init();
