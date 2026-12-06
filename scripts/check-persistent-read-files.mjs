import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const source = readFileSync(
  new URL("../src-tauri/src/persistent-read-files.js", import.meta.url), "utf8",
);
const origin = "https://example.test:8443";
const nonce = "synthetic-nonce";
const hostToken = "synthetic-host-token";

function fixture({ pageOrigin = origin, top = true, names = ["fixture.db"] } = {}) {
  const sandbox = vm.createContext({ pageOrigin, top, hostToken });
  const run = (js) => vm.runInContext(js, sandbox);
  run(`
    const sent = [], deliveries = [], pageMessages = [], timers = new Set();
    let receive, capture;
    const window = { location: { origin: pageOrigin }, chrome: { webview: {
      addEventListener(type, listener, useCapture) { receive = listener; capture = useCapture; },
      postMessage(message) { sent.push(message); },
    } } };
    window.top = top ? window : {};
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
    const expired = new FileSystemFileHandle("FIXTURE.DB", "prompt");
    const granted = new FileSystemFileHandle("fixture.db", "granted");
    const unrelated = new FileSystemFileHandle("elsewhere.db", "prompt");
    const coincident = new FileSystemFileHandle("fixture.db", "prompt");
    const worker = new Worker();
  `);
  run(source.trimEnd() + "(" + [origin, nonce, hostToken, names].map(JSON.stringify).join(", ") + ");");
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

console.log("Persistent read-only file shim checks passed.");
