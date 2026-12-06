((origin, nonce, names) => {
  if (window.top !== window || window.location.origin !== origin) return;
  const bridge = window.chrome?.webview;
  if (!bridge || !window.FileSystemFileHandle || !window.IDBRequest) return;

  const fresh = new Map();
  const stored = new WeakSet();
  const approved = new Set(names.map((name) => name.toLowerCase()));
  const kind = Object.getOwnPropertyDescriptor(FileSystemHandle.prototype, "kind").get;
  const name = Object.getOwnPropertyDescriptor(FileSystemHandle.prototype, "name").get;
  const send = bridge.postMessage.bind(bridge);
  let ready;
  const handlesReady = new Promise((resolve) => { ready = resolve; });
  let settled = false;
  let revoked = false;

  function fileKey(handle) {
    try {
      return kind.call(handle) === "file" ? name.call(handle).toLowerCase() : undefined;
    } catch {
      return undefined;
    }
  }

  bridge.addEventListener("message", (event) => {
    if (!event.isTrusted || revoked) return;
    switch (event.data?.type) {
      case "loa-read-files-challenge":
        send({ type: "loa-read-files-ready", nonce, navigation: event.data.navigation });
        break;
      case "loa-read-files":
        for (const handle of Array.from(event.additionalObjects ?? [])) {
          const key = fileKey(handle);
          if (approved.has(key) && !fresh.has(key)) fresh.set(key, handle);
        }
        settled = true;
        ready();
        break;
      case "loa-read-files-clear":
        revoked = settled = true;
        fresh.clear();
        ready();
        break;
    }
  });

  const result = Object.getOwnPropertyDescriptor(IDBRequest.prototype, "result");
  Object.defineProperty(IDBRequest.prototype, "result", {
    ...result,
    get() {
      const value = result.get.call(this);
      const key = fileKey(value);
      if (approved.has(key)) stored.add(value);
      return fresh.get(key) ?? value;
    },
  });

  function afterHandles(callback) {
    return new Promise((resolve) => {
      const timer = setTimeout(resolve, 300);
      handlesReady.then(() => {
        clearTimeout(timer);
        resolve();
      });
    }).then(callback);
  }

  for (const [proto, method] of [
    [FileSystemHandle.prototype, "queryPermission"],
    [FileSystemFileHandle.prototype, "getFile"],
  ]) {
    const descriptor = Object.getOwnPropertyDescriptor(proto, method);
    if (typeof descriptor?.value !== "function") continue;
    const original = descriptor.value;
    Object.defineProperty(proto, method, {
      ...descriptor,
      value(...args) {
        const key = stored.has(this) ? fileKey(this) : undefined;
        const run = () => original.apply(fresh.get(key) ?? this, args);
        return !settled && approved.has(key) ? afterHandles(run) : run();
      },
    });
  }

  if (window.Worker) {
    const original = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function postMessage(...args) {
      const message = args[0];
      const direct = stored.has(message) ? fileKey(message) : undefined;
      const object = message && typeof message === "object" &&
        Object.getPrototypeOf(message) === Object.prototype;
      const source = object ? Object.getOwnPropertyDescriptor(message, "source") : undefined;
      const key = direct ?? (source?.enumerable && stored.has(source.value)
        ? fileKey(source.value) : undefined);
      const run = () => {
        const replacement = fresh.get(key);
        if (replacement && direct) args[0] = replacement;
        if (replacement && !direct && source.value !== replacement) {
          args[0] = { ...args[0], source: replacement };
        }
        return original.apply(this, args);
      };
      // Preserve synchronous transfer, validation and detachment for the transfer overloads.
      if (settled || !approved.has(key) || args.length > 1 || !(this instanceof Worker)) {
        return run();
      }
      if (!direct && typeof structuredClone === "function") args[0] = structuredClone(message);
      afterHandles(run).catch((error) => { throw error; });
    };
  }

  send({ type: "loa-read-files-hello", nonce });
})
