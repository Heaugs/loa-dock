import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(new URL("../src-tauri/src/custom-css.js", import.meta.url), "utf8");

function page(host) {
  const siteSheet = { text: "site" };
  const sandbox = vm.createContext({
    window: { location: { host } },
    document: { adoptedStyleSheets: [siteSheet] },
    CSSStyleSheet: class {
      replaceSync(text) { this.text = text; }
    },
  });
  return {
    document: sandbox.document,
    apply: (target, css) =>
      vm.runInContext(`${source.trimEnd()}(${JSON.stringify(target)}, ${JSON.stringify(css)});`, sandbox),
    sheets: () => Array.from(sandbox.document.adoptedStyleSheets, (sheet) => sheet.text),
    siteSheet,
  };
}

const site = page("www.example.com");
site.apply("example.com", "a{}");
assert.deepEqual(site.sheets(), ["site", "a{}"]);
site.apply("example.com", "b{}");
assert.deepEqual(site.sheets(), ["site", "b{}"], "editing replaces instead of stacking");
site.document.adoptedStyleSheets = [site.siteSheet];
site.apply("example.com", "b{}");
assert.deepEqual(site.sheets(), ["site", "b{}"], "reapplies after the page drops the sheet");
site.apply("example.com", "");
assert.deepEqual(site.sheets(), ["site"], "clearing removes only the custom sheet");
site.apply("example.com", "c{}");
assert.deepEqual(site.sheets(), ["site", "c{}"]);

for (const host of ["login.example.com", "example.com:8443", "example.com.evil.test"]) {
  const other = page(host);
  other.apply("example.com", "a{}");
  assert.deepEqual(other.sheets(), ["site"], host);
}
console.log("custom CSS checks passed");
