import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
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

// Exercise the editor's own origin gate and save/close ordering. Node strips the types; runes become plain values.
globalThis.$state = (value) => value;
const { addReadFiles, httpsOrigin, linkedDatabase, MAX_READ_FILES, websiteTabs } =
  await import("../ui/src/editor/read-files.ts");
const { hotkeyFromKey, isHotkeyKeyIgnored } = await import("../ui/src/editor/hotkey.ts");
const { en } = await import("../ui/src/lib/i18n/en.ts");
const { ptBR } = await import("../ui/src/lib/i18n/pt-br.ts");
const { rustPtBR } = await import("../ui/src/lib/i18n/rust-pt-br.ts");
const { translateRust } = await import("../ui/src/lib/i18n/rust.ts");
const { EditorSession } = await import("../ui/src/editor/session.svelte.ts");
const tabNames = (saved, url, autoSync) =>
  websiteTabs(saved, url, autoSync).map(({ value }) => value).join();
// Linux has no Auto-Sync.
assert.equal(tabNames("https://neria.lol/", "https://neria.lol/", false), "app,css");

for (const [url, allowed] of [
  ["https://neria.lol", true], ["https://NERIA.LOL:443/path", true], ["neria.lol", true],
  ["https://maxroll.gg", false], ["https://evil.neria.lol", false],
  ["http://neria.lol", false], ["https://neria.lol:444", false],
  ["https://neria.lol.evil.test", false], ["https://neria.lol./", false],
  ["", false], ["https://", false],
]) {
  const expected = allowed ? "app,sync,css" : "app,css";
  assert.equal(httpsOrigin(url) === "https://neria.lol", allowed, url);
  assert.equal(tabNames("https://neria.lol/", url), expected, `edited URL ${url}`);
  assert.equal(tabNames(url, "https://neria.lol/"), expected, `saved URL ${url}`);
}
assert.equal(tabNames(null, "https://neria.lol/"), "app", "no tabs while adding a website");

const detectedPath = "C:\\Users\\Test\\AppData\\Local\\LOA Logs\\encounters.db";
const legacyLinkPath = "C:\\Users\\Test\\NeriaData\\encounters.db";
const sync = { detectedPath, legacyLinkPath, exists: true };
assert.equal(linkedDatabase([], sync), undefined);
assert.equal(linkedDatabase(["C:\\other.db"], sync), undefined);
assert.equal(linkedDatabase([detectedPath], sync), detectedPath);
assert.equal(linkedDatabase([legacyLinkPath.toLowerCase()], sync), legacyLinkPath.toLowerCase());
assert.equal(linkedDatabase([detectedPath], null), undefined);
assert.equal(linkedDatabase(["C:\\other.db"], { detectedPath: null, legacyLinkPath: null, exists: false }), undefined);

const press = (key, keyCode, mods = "", type = "keydown") => ({
  type, key, keyCode,
  ctrlKey: mods.includes("C"), altKey: mods.includes("A"), shiftKey: mods.includes("S"), metaKey: mods.includes("W"),
});
for (const [event, hotkey, held] of [
  [press("L", 76, "CS"), "Ctrl+Shift+L", ""], [press("k", 75, "CA"), "Ctrl+Alt+K", ""],
  [press("!", 49, "CS"), "Ctrl+Shift+1", ""], [press("F12", 123, "CASW"), "Ctrl+Alt+Shift+Win+F12", ""],
  [press("F9", 120, "S"), "Shift+F9", ""], [press(" ", 32, "A"), "Alt+Space", ""],
  [press("Tab", 9, "C"), "Ctrl+Tab", ""], [press("Dead", 192, "C"), "Ctrl+`", ""],
  [press("Shift", 16, "CS"), undefined, "Ctrl+Shift+"], [press("Shift", 16, "C", "keyup"), undefined, "Ctrl+"],
  [press("l", 76), undefined, ""], [press("F", 70, "S"), undefined, "Shift+"], [press("ArrowUp", 38, "C"), undefined, "Ctrl+"],
]) {
  const result = hotkeyFromKey(event);
  assert.equal(result.hotkey, hotkey, JSON.stringify(event));
  assert.equal(result.held, held, JSON.stringify(event));
}
for (const event of [press("Tab", 9), press("Tab", 9, "S"), press("Enter", 13), press("Escape", 27), press("F4", 115, "A")]) {
  assert.equal(isHotkeyKeyIgnored(event), true, JSON.stringify(event));
}
assert.equal(isHotkeyKeyIgnored(press("Tab", 9, "C")), false);

const nine = Array.from({ length: 9 }, (_, index) => `C:\\file${index}.db`);
assert.equal(MAX_READ_FILES, 8);
assert.deepEqual(addReadFiles([], nine), nine.slice(0, 8));
assert.deepEqual(addReadFiles(["C:\\A.db"], ["c:\\a.DB", "C:\\b.db"]), ["C:\\A.db", "C:\\b.db"]);

function heldSave() {
  const session = new EditorSession();
  const closed = [];
  let settle;
  const saving = session.save(
    () => new Promise((resolve, reject) => { settle = { resolve, reject }; }),
    7,
    (generation) => { if (session.beginClose(generation)) closed.push(session.takeClose()); },
  );
  assert.equal(session.busy, true);
  assert.equal(session.beginClose(), false, "Cancel, X, Escape and outside clicks wait for the save");
  assert.deepEqual(closed, []);
  return { session, closed, saving, settle };
}

{
  const { session, closed, saving, settle } = heldSave();
  assert.equal(await session.run(() => assert.fail("a second request must not start")), false);
  settle.resolve();
  assert.equal(await saving, true);
  assert.deepEqual(closed, [{ savedEditorGeneration: 7 }], "closes once, after the save reply");
  assert.equal(session.error, "");
}
{
  const { session, closed, saving, settle } = heldSave();
  settle.reject(new Error("synthetic save failure"));
  assert.equal(await saving, false);
  assert.deepEqual(closed, [], "a failed save keeps the editor open");
  assert.match(session.error, /synthetic save failure/);
  assert.equal(session.beginClose(), true, "dismissal works again after the failure");
  assert.equal(session.beginClose(), false, "one exit at a time");
  assert.deepEqual(session.takeClose(), { savedEditorGeneration: null });
  assert.equal(session.takeClose(), null, "the exit finishes once");
}
{
  const session = new EditorSession();
  session.cssDirty = true;
  assert.equal(session.canDismiss("unsaved CSS"), false);
  assert.match(session.error, /unsaved CSS/);
  assert.equal(session.beginClose(), true, "Cancel still discards unsaved CSS");
}

// TypeScript checks that both languages have the same keys; the placeholders are checked here.
const placeholders = (text) => (text.match(/\{\w*\}/g) ?? []).sort().join();
for (const key of Object.keys(en)) {
  assert.ok(ptBR[key].trim(), `${key}: empty translation`);
  assert.equal(placeholders(ptBR[key]), placeholders(en[key]), `${key}: placeholders differ`);
}
const rustSource = readdirSync(new URL("../src-tauri/src/", import.meta.url), { recursive: true })
  .filter((file) => file.endsWith(".rs"))
  .map((file) => readFileSync(new URL(`../src-tauri/src/${file.replaceAll("\\", "/")}`, import.meta.url), "utf8"))
  .join("\n");
for (const [source, text] of Object.entries(rustPtBR)) {
  assert.ok(rustSource.includes(JSON.stringify(source)), `no longer in the Rust sources: ${source}`);
  assert.equal(placeholders(text), placeholders(source), `${source}: placeholders differ`);
}
const rust = (message) => translateRust(message, rustPtBR);
assert.equal(rust("Moved Up {x} to position 2"), "Up {x} movido para a posição 2");
assert.equal(
  rust("Invalid global hotkey: unsupported key."),
  "Atalho global inválido: tecla não compatível.",
);
assert.equal(rust("Could not save settings: os error 5"), "Não foi possível salvar as configurações: os error 5");
assert.equal(rust("Removed Website not found."), "Website not found. removido", "app names stay as they are");
assert.equal(rust("something new"), "something new");
console.log(`i18n checks passed: ${Object.keys(en).length} UI strings and ${Object.keys(rustPtBR).length} Rust messages.`);
console.log("Editor checks passed: exact origin gate, link states, file cap, shortcut keys, save/close ordering, failed-save recovery and busy guards.");
