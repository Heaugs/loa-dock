((host, css) => {
  // The document may have changed since the host queued this script, so check it here.
  if (window.location.host.replace(/^www\./, "") !== host) return;
  const key = Symbol.for("loa-dock.custom-css");
  const previous = document[key];
  const others = [...document.adoptedStyleSheets].filter((sheet) => sheet !== previous);
  if (!css) {
    if (previous) document.adoptedStyleSheets = others;
    return;
  }
  // Constructed stylesheets are not subject to the page's style-src CSP.
  const sheet = previous ?? new CSSStyleSheet();
  if (!previous) Object.defineProperty(document, key, { value: sheet });
  sheet.replaceSync(css);
  document.adoptedStyleSheets = [...others, sheet];
})
