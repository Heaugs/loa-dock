"use strict";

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
  if (/^icons\/[a-zA-Z0-9._-]+$/.test(path)) return path;
  const match = path.match(/^custom-icons\/([a-zA-Z0-9._-]+)$/);
  if (match) return `http://appicon.localhost/${match[1]}`;
  return null;
}

document.addEventListener("contextmenu", (event) => event.preventDefault());
