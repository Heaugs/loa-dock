import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(
  new URL("../src-tauri/src/persistent-read-files.js", import.meta.url), "utf8",
);
const origin = "https://example.test:8443";
const nonce = "synthetic-nonce";
const hostToken = "synthetic-host-token";

function fixture({ pageOrigin = origin, scriptOrigin = origin, top = true, names = ["fixture.db"], autoLinkAvailable = false, userActive = false } = {}) {
  const sandbox = vm.createContext({ pageOrigin, top, hostToken, userActive });
  const run = (js) => vm.runInContext(js, sandbox);
  run(`
    const sent = [], deliveries = [], pageMessages = [], timers = new Set(), dropListeners = [];
    let receive, capture;
    class UserActivation {
      #isActive;
      constructor(isActive) { this.#isActive = isActive; }
      get isActive() { return this.#isActive; }
    }
    class Navigator {
      #userActivation;
      constructor(userActivation) { this.#userActivation = userActivation; }
      get userActivation() { return this.#userActivation; }
    }
    class File {
      #name;
      constructor(name) { this.#name = name; }
      get name() { return this.#name; }
    }
    const window = {
      location: { origin: pageOrigin },
      navigator: new Navigator(new UserActivation(userActive)),
      Navigator,
      UserActivation,
      File,
      addEventListener(type, listener, useCapture) {
        if (type === "drop") dropListeners.push({ listener, useCapture: Boolean(useCapture) });
      },
      chrome: { webview: {
        addEventListener(type, listener, useCapture) { receive = listener; capture = useCapture; },
        postMessage(message) { sent.push(message); },
      } },
    };
    window.top = top ? window : {};
    class DataTransferItem {
      #kind;
      #file;
      #handlePromise;
      constructor(kind, file, handlePromise) {
        this.#kind = kind;
        this._file = file;
        this.#file = file;
        this._handlePromise = handlePromise;
        this.#handlePromise = handlePromise;
      }
      get kind() { return this.#kind; }
      getAsFile() { return this.#file; }
      getAsFileSystemHandle() { return this.#handlePromise; }
    }
    window.DataTransferItem = DataTransferItem;
    const emitDrop = (items, isTrusted = true) => {
      const event = { isTrusted, dataTransfer: { items } };
      for (const { listener } of dropListeners) listener(event);
    };
    class FileSystemHandle {
      #kind;
      #name;
      constructor(kind, name) { this.#kind = kind; this.#name = name; }
      get kind() { return this.#kind; }
      get name() { return this.#name; }
      queryPermission() { return Promise.resolve(this.permission); }
      isSameEntry(other) { return this === other; }
    }
    class FileSystemFileHandle extends FileSystemHandle {
      constructor(name, permission) { super("file", name); this.permission = permission; }
      getFile() { return Promise.resolve(this.permission); }
    }
    class IDBRequest {
      constructor(value) { this.value = value; }
      get result() {
        if (this.value === undefined) throw new Error("request incomplete");
        return this.value;
      }
    }
    class Worker {
      postMessage(...args) { deliveries.push(args); }
    }
    Object.assign(window, { FileSystemFileHandle, IDBRequest, Worker });
    const structuredClone = (message) => ({ ...message });
    const setTimeout = (fn, ms) => {
      const timer = { fn, ms };
      timers.add(timer);
      return timer;
    };
    const clearTimeout = (timer) => timers.delete(timer);
    const advance = () => { for (const timer of timers) { timers.delete(timer); timer.fn(); } };
    const emit = (type, handles, token = hostToken, canStop = true) => {
      let consumed = false;
      const data = { type, navigation: "10" };
      if (token !== null) data.hostToken = token;
      const event = { data, isTrusted: false };
      if (handles !== undefined) event.additionalObjects = handles;
      if (canStop) event.stopImmediatePropagation = () => { consumed = true; };
      receive(event);
      if (!consumed) pageMessages.push(data);
      return consumed;
    };
    const pickerCalls = [];
    window.showOpenFilePicker = async (options) => {
      pickerCalls.push(options);
      return [unrelated];
    };
    const expired = new FileSystemFileHandle("FIXTURE.DB", "prompt");
    const granted = new FileSystemFileHandle("fixture.db", "granted");
    const encountersGranted = new FileSystemFileHandle("encounters.db", "granted");
    const unrelated = new FileSystemFileHandle("elsewhere.db", "prompt");
    const coincident = new FileSystemFileHandle("fixture.db", "prompt");
    const worker = new Worker();
  `);
  run(source.trimEnd() + "(" + [scriptOrigin, nonce, hostToken, names, autoLinkAvailable].map(JSON.stringify).join(", ") + ");");
  return run;
}

for (const options of [{ top: false }, { pageOrigin: "https://example.test" }]) {
  const run = fixture(options);
  assert.equal(run("sent.length"), 0);
  assert.equal(run("new IDBRequest(expired).result === expired"), true);
}

{
  const run = fixture();
  assert.equal(run("capture"), true);
  assert.equal(run("typeof sent[0]"), "string");
  assert.deepEqual(JSON.parse(run("sent[0]")), { type: "loa-read-files-hello", nonce });
  assert.equal(run('emit("loa-read-files-challenge", [], "forged")'), false);
  assert.equal(run('emit("loa-read-files-challenge", [], null)'), false);
  assert.equal(run("sent.length"), 1);
  assert.equal(run('emit("loa-read-files-challenge", [])'), true);
  assert.equal(run("typeof sent[1]"), "string");
  assert.deepEqual(JSON.parse(run("sent[1]")), { type: "loa-read-files-ready", nonce, navigation: "10" });
  assert.equal(run("Object.hasOwn(window, 'nonce')"), false);
  assert.equal(run("Object.hasOwn(window, 'hostToken')"), false);
  assert.throws(() => run("new IDBRequest().result"), /request incomplete/);
  assert.equal(run("new IDBRequest(expired).result === expired"), true);
  const permission = run("expired.queryPermission({ mode: 'read' })");
  const file = run("expired.getFile()");
  assert.equal(run("expired.requestPermission"), undefined);
  assert.equal(await run("coincident.queryPermission({ mode: 'read' })"), "prompt");

  run('const pending = { source: expired, tag: "pending" }; worker.postMessage(pending); pending.tag = "changed"; worker.postMessage(unrelated)');
  assert.equal(run("deliveries.length"), 1);
  assert.equal(run("deliveries[0][0] === unrelated"), true);
  assert.equal(run("[...timers].every(({ ms }) => ms === 300)"), true);
  assert.equal(run('emit("loa-read-files", [granted], "forged")'), false);
  assert.equal(run('emit("loa-read-files", [granted], null)'), false);
  assert.equal(run('emit("loa-read-files-clear", undefined, "forged")'), false);
  assert.equal(run('emit("loa-read-files-clear", undefined, null)'), false);
  assert.equal(run('emit("loa-read-files")'), true);
  assert.equal(run('emit("loa-read-files", { 0: granted, length: 1 })'), true);
  assert.equal(run("new IDBRequest(expired).result === expired"), true);
  assert.equal(run("deliveries.length"), 1);
  const stillPending = run("expired.queryPermission()");
  assert.equal(run("timers.size"), 4);
  assert.equal(run('emit("loa-read-files", [{ kind: "file", name: "fixture.db" }, granted])'), true);
  assert.equal(run("new IDBRequest(expired).result === granted"), true);
  assert.equal(run("new IDBRequest(expired).result.isSameEntry(granted)"), true);
  assert.equal(run("new IDBRequest(unrelated).result === unrelated"), true);
  assert.equal(run("new IDBRequest(null).result"), null);
  assert.equal(await permission, "granted");
  assert.equal(await file, "granted");
  assert.equal(await stillPending, "granted");
  assert.equal(run("deliveries[1][0].source === granted && deliveries[1][0].tag === 'pending'"), true);
  assert.equal(run("timers.size"), 0);
  run('emit("loa-read-files", [new FileSystemFileHandle("fixture.db", "other")])');
  assert.equal(run("new IDBRequest(expired).result === granted"), true);
  run("const transfer = []; worker.postMessage(expired, transfer)");
  assert.equal(run("deliveries[2][0] === granted && deliveries[2][1] === transfer"), true);
  assert.equal(run('emit("loa-read-files-clear")'), true);
  assert.equal(run('emit("loa-read-files", [granted])'), true);
  assert.equal(run("pageMessages.some((data) => data.hostToken === hostToken)"), false);
  assert.equal(run("new IDBRequest(expired).result === expired"), true);
  assert.equal(await run("expired.getFile()"), "prompt");
}

{
  const run = fixture();
  const getFile = run("new IDBRequest(expired).result.getFile()");
  assert.equal(run('emit("loa-read-files", [], hostToken, false)'), false);
  assert.equal(await getFile, "prompt");
  assert.equal(run("timers.size"), 0);
}

{
  const run = fixture();
  run("new IDBRequest(expired).result; worker.postMessage(expired)");
  const permission = run("expired.queryPermission()");
  const file = run("expired.getFile()");
  assert.equal(run("deliveries.length"), 0);
  run("advance()");
  assert.equal(await permission, "prompt");
  assert.equal(await file, "prompt");
  assert.equal(run("deliveries[0][0] === expired"), true);
}

{
  const run = fixture({ names: [] });
  run('emit("loa-read-files", [granted, new FileSystemFileHandle("fixture.db", "other")])');
  assert.equal(run("new IDBRequest(expired).result === expired"), true);
}

{
  const run = fixture();
  run("new IDBRequest(expired).result; worker.postMessage(expired, [])");
  assert.equal(run("deliveries[0][0] === expired"), true);
  const read = run("expired.getFile()");
  run('emit("loa-read-files-clear"); emit("loa-read-files", [granted])');
  assert.equal(await read, "prompt");
}

// Non-neria.lol origin must never intercept showOpenFilePicker.
{
  const run = fixture({ names: ["encounters.db"] });
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  assert.equal(run("pickerCalls.length"), 1);
}

// neria.lol showOpenFilePicker interception & fallbacks (not ready, non-.db types, revoked).
{
  const run = fixture({ pageOrigin: "https://neria.lol", scriptOrigin: "https://neria.lol", names: ["encounters.db"] });
  // Not ready yet -> falls back to original showOpenFilePicker.
  assert.equal(await run('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  assert.equal(run("pickerCalls.length"), 1);

  // Ready with encounters.db -> returns [encountersGranted] for default or .db picker.
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run('window.showOpenFilePicker().then((list) => list.length === 1 && list[0] === encountersGranted)'), true);
  assert.equal(await run('window.showOpenFilePicker({ types: [{ accept: { "application/x-sqlite3": [".db"] } }] }).then((list) => list[0] === encountersGranted)'), true);
  assert.equal(run("pickerCalls.length"), 1);

  // Non-matching picker types (e.g. .png) -> falls back to original showOpenFilePicker.
  assert.equal(await run('window.showOpenFilePicker({ types: [{ accept: { "image/png": [".png"] } }] }).then((list) => list[0] === unrelated)'), true);
  assert.equal(run("pickerCalls.length"), 2);

  // Multi-file picker ({ multiple: true }, with or without .db types) -> falls back to original showOpenFilePicker.
  assert.equal(await run('window.showOpenFilePicker({ multiple: true }).then((list) => list[0] === unrelated)'), true);
  assert.equal(await run('window.showOpenFilePicker({ multiple: true, types: [{ accept: { "application/x-sqlite3": [".db"] } }] }).then((list) => list[0] === unrelated)'), true);
  assert.equal(run("pickerCalls.length"), 4);

  // Revoked -> falls back to original showOpenFilePicker.
  run('emit("loa-read-files-clear")');
  assert.equal(await run('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  assert.equal(run("pickerCalls.length"), 5);
}

// First-time neria.lol showOpenFilePicker auto-link with user activation.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  run('const pending = window.showOpenFilePicker({ types: [{ accept: { "application/x-sqlite3": [".db"] } }] })');
  assert.equal(run("sent.length"), 2);
  assert.deepEqual(JSON.parse(run("sent[1]")), { type: "loa-read-files-auto-link", nonce });
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run("pending.then((list) => list.length === 1 && list[0] === encountersGranted)"), true);
  assert.equal(run("pickerCalls.length"), 0);
  // Subsequent click uses cached fresh handle immediately without another auto-link message.
  assert.equal(await run('window.showOpenFilePicker().then((list) => list[0] === encountersGranted)'), true);
  assert.equal(run("sent.length"), 2);
}

// First-time neria.lol showOpenFilePicker without user activation or on host failure/timeout falls back.
{
  const noGesture = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: false,
  });
  assert.equal(await noGesture('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  assert.equal(noGesture("sent.length"), 1);
  assert.equal(noGesture("pickerCalls.length"), 1);

  const failed = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  failed('const failedPick = window.showOpenFilePicker()');
  assert.deepEqual(JSON.parse(failed("sent[1]")), { type: "loa-read-files-auto-link", nonce });
  failed('emit("loa-read-files-auto-link-failed")');
  assert.equal(await failed("failedPick.then((list) => list[0] === unrelated)"), true);
  assert.equal(failed("pickerCalls.length"), 1);

  const timedOut = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  timedOut('const timeoutPick = window.showOpenFilePicker()');
  assert.equal(timedOut("timers.size"), 1);
  timedOut("advance()");
  assert.equal(await timedOut("timeoutPick.then((list) => list[0] === unrelated)"), true);
  assert.equal(timedOut("pickerCalls.length"), 1);
}

// Trusted drop of encounters.db on neria.lol upgrades to fresh NeriaData handle even if original rejects.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
  });
  assert.equal(run("dropListeners.length === 1 && dropListeners[0].useCapture"), true);
  run(`
    const securityError = Promise.reject(new Error("SecurityError"));
    const dbItem = new DataTransferItem("file", new File("ENCOUNTERS.DB"), securityError);
    const otherItem = new DataTransferItem("file", new File("other.db"), Promise.resolve(unrelated));
    emitDrop([otherItem, dbItem], true);
  `);
  assert.equal(run("sent.length"), 2);
  assert.deepEqual(JSON.parse(run("sent[1]")), { type: "loa-read-files-auto-link", nonce });
  run(`
    const dbHandle = dbItem.getAsFileSystemHandle();
    const otherHandle = otherItem.getAsFileSystemHandle();
  `);
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run("dbHandle.then((h) => h === encountersGranted)"), true);
  assert.equal(await run("otherHandle.then((h) => h === unrelated)"), true);
}

// Untrusted drop or non-encounters.db or non-neria.lol origin falls back without auto-link.
{
  const untrusted = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
  });
  untrusted(`
    const dbItem = new DataTransferItem("file", new File("encounters.db"), Promise.resolve(unrelated));
    emitDrop([dbItem], false);
  `);
  assert.equal(untrusted("sent.length"), 1);
  assert.equal(await untrusted("dbItem.getAsFileSystemHandle()") === untrusted("unrelated"), true);

  const otherOrigin = fixture({
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  assert.equal(await otherOrigin('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  otherOrigin(`
    const dbItem = new DataTransferItem("file", new File("encounters.db"), Promise.resolve(unrelated));
    emitDrop([dbItem], true);
  `);
  assert.equal(otherOrigin("sent.length"), 1);
  assert.equal(await otherOrigin("dbItem.getAsFileSystemHandle()") === otherOrigin("unrelated"), true);
}

// (a) loa-read-files-clear arriving while requestAutoLink() is in-flight falls back cleanly.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  run("const pending = window.showOpenFilePicker()");
  assert.equal(run("sent.length"), 2);
  run('emit("loa-read-files-clear")');
  assert.equal(await run("pending.then((list) => list[0] === unrelated)"), true);
  assert.equal(run("pickerCalls.length"), 1);
  assert.equal(run("timers.size"), 0);
}

// (b) Concurrent showOpenFilePicker + drop share one auto-link IPC message.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  run(`
    const pick = window.showOpenFilePicker();
    const dbItem = new DataTransferItem("file", new File("encounters.db"), Promise.reject(new Error("SecurityError")));
    emitDrop([dbItem], true);
    const drop = dbItem.getAsFileSystemHandle();
  `);
  assert.equal(run("sent.length"), 2);
  assert.deepEqual(JSON.parse(run("sent[1]")), { type: "loa-read-files-auto-link", nonce });
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run("pick.then((list) => list[0] === encountersGranted)"), true);
  assert.equal(await run("drop.then((h) => h === encountersGranted)"), true);
}

// (c) Spoofed navigator.userActivation / UserActivation.prototype.isActive fail closed.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: false,
  });
  run(`
    Object.defineProperty(window.navigator, "userActivation", { value: { isActive: true }, configurable: true });
    Object.defineProperty(UserActivation.prototype, "isActive", { get() { return true; }, configurable: true });
    Object.defineProperty(Navigator.prototype, "userActivation", { get() { return { isActive: true }; }, configurable: true });
  `);
  assert.equal(await run('window.showOpenFilePicker().then((list) => list[0] === unrelated)'), true);
  assert.equal(run("sent.length"), 1);
  assert.equal(run("pickerCalls.length"), 1);
}

// (d) Object.prototype.toJSON / String.prototype.toJSON never receive nonce during outbound messages.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: [],
    autoLinkAvailable: true,
    userActive: true,
  });
  run(`
    const seen = [];
    Object.prototype.toJSON = function () { seen.push(this); return this; };
    String.prototype.toJSON = function () { seen.push(String(this)); return this; };
    emit("loa-read-files-challenge", []);
    const pending = window.showOpenFilePicker();
  `);
  assert.equal(run("sent.length"), 3);
  assert.deepEqual(JSON.parse(run("sent[1]")), { type: "loa-read-files-ready", nonce, navigation: "10" });
  assert.deepEqual(JSON.parse(run("sent[2]")), { type: "loa-read-files-auto-link", nonce });
  assert.equal(run("seen.length"), 0);
  run('emit("loa-read-files-auto-link-failed")');
  await run("pending");
}

// (e) loa-read-files-empty settles handlesReady without 300ms delay and without settling autoLinkPromise.
{
  const run = fixture({
    pageOrigin: "https://neria.lol",
    scriptOrigin: "https://neria.lol",
    names: ["fixture.db"],
    autoLinkAvailable: true,
    userActive: true,
  });
  run("const pendingAutoLink = window.showOpenFilePicker()");
  run('const getFile = new IDBRequest(expired).result.getFile()');
  assert.equal(run("timers.size"), 2);
  run('emit("loa-read-files-empty")');
  assert.equal(await run("getFile"), "prompt");
  assert.equal(run("timers.size"), 1);
  run('emit("loa-read-files", [encountersGranted])');
  assert.equal(await run("pendingAutoLink.then((list) => list[0] === encountersGranted)"), true);
  assert.equal(run("timers.size"), 0);
}

console.log("Persistent read-only file shim checks passed.");


// Exercise the editor's actual origin gate and submit handler without a browser dependency.
const editor = readFileSync(new URL("../dist/editor.js", import.meta.url), "utf8");
const html = readFileSync(new URL("../dist/editor.html", import.meta.url), "utf8");
assert.ok(!html.includes('class="neria-tutorial"'));
assert.ok(!html.includes('copy-neria-command-btn'));
assert.ok(html.includes('id="auto-sync-card"'));
assert.ok(html.includes('id="auto-sync-btn"'));
assert.ok(html.includes('<details class="neria-faq">'));
assert.ok(html.includes('<summary>How does read-only auto-sync work?</summary>'));

const scrollCalls = [];
const controls = vm.createContext({ URL, scrollCalls });
vm.runInContext(`
  const urlInput = { value: "https://neria.lol" };
  let editingId = "neria", activeTab = "edit", readFilesOrigin = "https://neria.lol", readFiles = [], loaLogsSync = null, busy = false;
  const titleEl = { hidden: false }, editorTabs = { hidden: true }, panelEdit = { hidden: false }, panelCss = { hidden: true };
  const tabEditBtn = ${JSON.stringify(null)} || { attrs: {}, setAttribute(k, v) { this.attrs[k] = String(v); }, getAttribute(k) { return this.attrs[k]; } };
  const tabSyncBtn = { attrs: {}, setAttribute(k, v) { this.attrs[k] = String(v); }, getAttribute(k) { return this.attrs[k]; } };
  const tabCssBtn = { attrs: {}, setAttribute(k, v) { this.attrs[k] = String(v); }, getAttribute(k) { return this.attrs[k]; } };
  const tabButtons = { edit: tabEditBtn, css: tabCssBtn, sync: tabSyncBtn };
  const modalBody = { scrollTo: (x, y) => scrollCalls.push([x, y]) };
  const readFilesSection = {}, readFilesNote = {}, linkReadFileBtn = {};
  const autoSyncCard = { dataset: {} }, autoSyncStatus = {}, autoSyncPath = {}, autoSyncBtn = {};
  const readFilesDropzone = { classList: { remove() {} } };
  const readFilesList = { querySelectorAll: () => [] };
  ${editor.slice(editor.indexOf("function httpsOrigin("), editor.indexOf("function renderReadFiles("))}
`, controls);
for (const [url, allowed] of [
  ["https://neria.lol", true], ["https://NERIA.LOL:443/path", true],
  ["https://maxroll.gg", false], ["https://evil.neria.lol", false],
  ["http://neria.lol", false], ["https://neria.lol:444", false],
  ["https://neria.lol.evil.test", false], ["https://neria.lol./", false],
]) {
  vm.runInContext(`urlInput.value = ${JSON.stringify(url)}; activeTab = "edit"; updateReadFilesControls();`, controls);
  assert.equal(vm.runInContext("!tabSyncBtn.hidden", controls), allowed, url);
  assert.equal(vm.runInContext("!editorTabs.hidden && titleEl.hidden && !tabCssBtn.hidden && panelCss.hidden", controls), true, url);
  assert.equal(vm.runInContext("!panelEdit.hidden", controls), true, url);
  assert.equal(vm.runInContext("readFilesSection.hidden", controls), true, url);
  assert.equal(vm.runInContext("!linkReadFileBtn.disabled", controls), allowed, url);
}
vm.runInContext('urlInput.value = "https://neria.lol"; readFilesOrigin = "https://neria.lol"; setActiveTab("sync");', controls);
assert.equal(vm.runInContext("activeTab", controls), "sync");
assert.equal(vm.runInContext("panelEdit.hidden", controls), true);
assert.equal(vm.runInContext("readFilesSection.hidden", controls), false);
assert.equal(vm.runInContext('tabSyncBtn.getAttribute("aria-selected")', controls), "true");
assert.equal(vm.runInContext('tabEditBtn.getAttribute("aria-selected")', controls), "false");
assert.equal(scrollCalls.length, 1);

vm.runInContext('urlInput.value = "https://maxroll.gg"; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("activeTab", controls), "edit");
assert.equal(vm.runInContext("tabSyncBtn.hidden", controls), true);
assert.equal(vm.runInContext("panelEdit.hidden", controls), false);
assert.equal(vm.runInContext("readFilesSection.hidden", controls), true);

vm.runInContext('urlInput.value = "https://neria.lol"; readFilesOrigin = null; setActiveTab("sync");', controls);
assert.equal(vm.runInContext("activeTab", controls), "edit");
assert.equal(vm.runInContext("tabSyncBtn.hidden", controls), true);
assert.equal(vm.runInContext("readFilesSection.hidden", controls), true);

vm.runInContext('urlInput.value = "https://neria.lol"; readFilesOrigin = "https://maxroll.gg"; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("tabSyncBtn.hidden", controls), true);
assert.equal(vm.runInContext("readFilesSection.hidden", controls), true);
vm.runInContext('readFilesOrigin = "https://neria.lol"; readFiles = Array(8); updateReadFilesControls();', controls);
assert.equal(vm.runInContext("linkReadFileBtn.disabled", controls), true);

// Auto-Sync card states: missing -> detected -> linked (including legacy NeriaData link).
vm.runInContext('readFiles = []; loaLogsSync = { detectedPath: "C:\\\\Users\\\\Heitor\\\\AppData\\\\Local\\\\LOA Logs\\\\encounters.db", legacyLinkPath: "C:\\\\Users\\\\Heitor\\\\NeriaData\\\\encounters.db", exists: false }; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("autoSyncCard.dataset.state", controls), "missing");
assert.equal(vm.runInContext("autoSyncBtn.disabled", controls), true);

vm.runInContext('loaLogsSync.exists = true; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("autoSyncCard.dataset.state", controls), "detected");
assert.equal(vm.runInContext("autoSyncBtn.disabled", controls), false);
assert.equal(vm.runInContext("autoSyncBtn.textContent", controls), "Enable Auto-Sync");

vm.runInContext('readFiles = ["C:\\\\Users\\\\Heitor\\\\AppData\\\\Local\\\\LOA Logs\\\\encounters.db"]; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("autoSyncCard.dataset.state", controls), "linked");
assert.equal(vm.runInContext("autoSyncBtn.disabled", controls), false);
assert.equal(vm.runInContext("autoSyncBtn.textContent", controls), "Unlink");

vm.runInContext('readFiles = ["c:\\\\users\\\\heitor\\\\neriadata\\\\encounters.db"]; updateReadFilesControls();', controls);
assert.equal(vm.runInContext("autoSyncCard.dataset.state", controls), "linked");
assert.equal(vm.runInContext("autoSyncBtn.textContent", controls), "Unlink");
vm.runInContext('readFiles = []; loaLogsSync = null;', controls);

// The CSS tab is available for every saved website, and no tabs appear while adding one.
vm.runInContext('urlInput.value = readFilesOrigin = "https://maxroll.gg"; setActiveTab("css");', controls);
assert.equal(vm.runInContext("activeTab", controls), "css");
assert.equal(vm.runInContext("!panelCss.hidden && panelEdit.hidden && readFilesSection.hidden", controls), true);
vm.runInContext('editingId = null; setActiveTab("css");', controls);
assert.equal(vm.runInContext("activeTab", controls), "edit");
assert.equal(vm.runInContext("editorTabs.hidden && !titleEl.hidden && panelCss.hidden", controls), true);

// Exercise native drag-over and drop auto-switching to Sync tab.
const listeners = new Map();
const dragClasses = new Set();
const dropContext = vm.createContext({
  URL,
  listen: async (name, fn) => { listeners.set(name, fn); },
  loadContext: async () => {},
  editorGeneration: 5,
  busy: false,
  activeTab: "edit",
  readFilesOrigin: "https://neria.lol",
  readFiles: [],
  urlInput: { value: "https://neria.lol" },
  readFilesSection: { hidden: true },
  readFilesDropzone: { classList: { toggle: (c, on) => (on ? dragClasses.add(c) : dragClasses.delete(c)), remove: (c) => dragClasses.delete(c) } },
  setActiveTab(tab) { dropContext.activeTab = tab; dropContext.readFilesSection.hidden = tab !== "sync"; },
  isNeriaSyncAvailable() { return dropContext.urlInput.value === "https://neria.lol" && dropContext.readFilesOrigin === "https://neria.lol"; },
  renderReadFiles() {},
  showError() {},
});
await vm.runInContext(editor.slice(editor.indexOf("async function init(")), dropContext);
await listeners.get("editor-drag-state")({ payload: { editorGeneration: 5, hovering: true } });
assert.equal(dropContext.activeTab, "sync");
assert.equal(dragClasses.has("is-dragover"), true);
dropContext.activeTab = "edit";
dropContext.readFilesSection.hidden = true;
await listeners.get("editor-read-files-dropped")({ payload: { editorGeneration: 5, files: ["C:\\Users\\Heitor\\NeriaData\\encounters.db"] } });
assert.equal(dropContext.activeTab, "sync");
assert.equal(dropContext.readFiles.length, 1);
assert.equal(dragClasses.has("is-dragover"), false);

let submit, resolveSave, rejectSave;
const calls = [], errors = [];
function eventTarget() {
  const handlers = new Map();
  return { disabled: false, hidden: true,
    addEventListener: (type, handler) => handlers.set(type, handler),
    fire: (type, event = {}) => handlers.get(type)?.(event),
  };
}
const closeTarget = eventTarget(), cancelTarget = eventTarget();
const backdropTarget = eventTarget(), settingsTarget = eventTarget(), windowTarget = eventTarget();
const submitContext = vm.createContext({
  form: { addEventListener: (type, callback) => { if (type === "submit") submit = callback; } },
  busy: false, showError: (error) => errors.push(error), clearTimeout() {}, fetchTimer: null,
  contextRequest: 0, overlayGeneration: 1, discardOverlayBackdrop() {},
  urlInput: { value: "https://neria.lol", focus() {} },
  nameInput: { value: "Neria" }, keepAliveInput: { checked: false },
  editingId: "neria", currentIconRef: "", iconManuallySet: false,
  editorGeneration: 7, readFiles: ["C:\\data\\encounters.db"],
  saveBtn: {}, closeBtn: closeTarget, cancelBtn: cancelTarget,
  tabEditBtn: eventTarget(), tabCssBtn: eventTarget(), tabSyncBtn: eventTarget(),
  customCssInput: { value: "a{}" }, savedCustomCss: "a{}", editorTabs: eventTarget(),
  setActiveTab() {},
  fetchIconBtn: {}, uploadIconBtn: {}, deleteBtn: {}, resetDefaultsBtn: {},
  backdrop: backdropTarget, settingsBackdrop: settingsTarget, window: windowTarget,
  document: { getElementById: () => eventTarget() },
  updateReadFilesControls() {}, httpsOrigin: () => "https://neria.lol",
  invoke: (name, args) => {
    calls.push({ name, args });
    if (name === "save_app_entry") {
      return new Promise((resolve, reject) => { resolveSave = resolve; rejectSave = reject; });
    }
    return Promise.resolve();
  },
});
vm.runInContext(editor.slice(editor.indexOf("function closeEditor("), editor.indexOf("function showError(")), submitContext);
vm.runInContext(editor.slice(editor.indexOf("function setBusy("), editor.indexOf("function httpsOrigin(")), submitContext);
vm.runInContext(editor.slice(editor.indexOf('settingsBackdrop.addEventListener("mousedown"'), editor.indexOf('urlInput.addEventListener("input"')), submitContext);
vm.runInContext(editor.slice(editor.indexOf('window.addEventListener("keydown"'), editor.indexOf('window.addEventListener("pagehide"')), submitContext);
vm.runInContext(editor.slice(editor.indexOf('form.addEventListener("submit"'), editor.indexOf('deleteBtn.addEventListener("click"')), submitContext);
const dismissals = [
  ["Cancel", () => cancelTarget.fire("click")],
  ["X", () => closeTarget.fire("click")],
  ["backdrop", () => backdropTarget.fire("mousedown", { target: backdropTarget })],
  ["Escape", () => windowTarget.fire("keydown", { key: "Escape", preventDefault() {} })],
];
function dismissWhileSaving() {
  assert.equal(closeTarget.disabled, true);
  assert.equal(cancelTarget.disabled, true);
  for (const [name, dismiss] of dismissals) {
    const before = calls.length;
    dismiss();
    assert.equal(calls.length, before, `${name} must not dismiss during held-open Save`);
  }
}
function dismissWhenIdle() {
  assert.equal(closeTarget.disabled, false);
  assert.equal(cancelTarget.disabled, false);
  for (const [name, dismiss] of dismissals) {
    const before = calls.length;
    dismiss();
    assert.equal(calls.length, before + 1, `${name} should dismiss when no longer busy`);
    assert.equal(calls.at(-1).name, "close_app_editor");
    assert.equal(calls.at(-1).args.savedEditorGeneration, null);
  }
}
const saving = submit({ preventDefault() {} });
assert.equal(calls.length, 1);
assert.equal(calls[0].name, "save_app_entry");
dismissWhileSaving();
assert.equal(vm.runInContext("contextRequest", submitContext), 0);
resolveSave("neria");
await saving;
assert.equal(calls.length, 2);
assert.equal(calls[1].name, "close_app_editor");
assert.equal(calls[1].args.savedEditorGeneration, 7);
assert.equal(errors.at(-1), "");
dismissWhenIdle();
calls.length = 0;
const failedSave = submit({ preventDefault() {} });
dismissWhileSaving();
rejectSave(new Error("synthetic save failure"));
await failedSave;
assert.equal(calls.length, 1);
assert.match(errors.at(-1), /synthetic save failure/);
dismissWhenIdle();
console.log("Editor checks passed: exact origin visibility, cap, fixed tutorial constants, Save reply/close ordering, save failure leaves editor open, and Cancel/X/backdrop/Escape busy guards with idle recovery.");
