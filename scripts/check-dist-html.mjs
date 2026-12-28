// The chrome pages run under `script-src 'self'; style-src 'self'`, so everything inline would be blocked.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";

const dist = new URL("../dist/", import.meta.url);
for (const page of ["sidebar.html", "titlebar.html", "editor.html", "home.html"]) {
  const html = readFileSync(new URL(page, dist), "utf8");
  const scripts = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/gi)];
  assert.ok(scripts.some(([, attributes]) => attributes.includes('type="module"')), `${page}: no module script`);
  for (const [tag, attributes, body] of scripts) {
    assert.match(attributes, /\ssrc="/, `${page}: inline script ${tag}`);
    assert.equal(body.trim(), "", `${page}: inline script ${tag}`);
  }
  assert.doesNotMatch(html, /<style\b|\sstyle=|\son[a-z]+=|javascript:/i, `${page}: inline style or handler`);
  for (const [, url] of html.matchAll(/\s(?:src|href)="([^"]+)"/g)) {
    assert.match(url, /^\/(?!\/)/, `${page}: external asset ${url}`);
    assert.ok(existsSync(new URL(`.${url}`, dist)), `${page}: missing asset ${url}`);
  }
}
console.log("dist HTML checks passed");
