((origin, nonce, hostToken, names, autoLinkAvailable = false) => {
  if (window.top !== window || window.location.origin !== origin) return;
  const bridge = window.chrome?.webview;
  if (!bridge || !window.FileSystemFileHandle || !window.IDBRequest) return;

  const reflectApply = Reflect.apply;
  const nav = window.navigator;
  const getUserActivation = typeof window.Navigator?.prototype === "object"
    ? Object.getOwnPropertyDescriptor(window.Navigator.prototype, "userActivation")?.get
    : undefined;
  const getIsActive = typeof window.UserActivation?.prototype === "object"
    ? Object.getOwnPropertyDescriptor(window.UserActivation.prototype, "isActive")?.get
    : undefined;
  const getDropItemKind = typeof window.DataTransferItem?.prototype === "object"
    ? Object.getOwnPropertyDescriptor(window.DataTransferItem.prototype, "kind")?.get
    : undefined;
  const dropItemGetAsFile = typeof window.DataTransferItem?.prototype?.getAsFile === "function"
    ? window.DataTransferItem.prototype.getAsFile
    : undefined;
  const getFileName = typeof window.File?.prototype === "object"
    ? Object.getOwnPropertyDescriptor(window.File.prototype, "name")?.get
    : undefined;

  const fresh = new Map();
  const stored = new WeakSet();
  const approved = new Set(names.map((name) => name.toLowerCase()));
  const canAutoLink = Boolean(autoLinkAvailable) && origin === "https://neria.lol";
  if (canAutoLink) approved.add("encounters.db");
  const kind = Object.getOwnPropertyDescriptor(FileSystemHandle.prototype, "kind").get;
  const name = Object.getOwnPropertyDescriptor(FileSystemHandle.prototype, "name").get;
  const send = bridge.postMessage.bind(bridge);
  const challenge = "loa-read-files-challenge";
  const files = "loa-read-files";
  const empty = "loa-read-files-empty";
  const autoLinkFailed = "loa-read-files-auto-link-failed";
  const clear = "loa-read-files-clear";
  let ready;
  const handlesReady = new Promise((resolve) => { ready = resolve; });
  let settled = false;
  let revoked = false;
  let autoLinkPromise = null;
  let resolveAutoLink = null;

  function settleAutoLink(handle) {
    const resolve = resolveAutoLink;
    resolveAutoLink = null;
    autoLinkPromise = null;
    if (resolve) resolve(handle);
  }

  function isAsciiDigits(value) {
    if (typeof value !== "string" || value.length === 0 || value.length > 20) return false;
    for (let i = 0; i < value.length; i += 1) {
      if (value[i] < "0" || value[i] > "9") return false;
    }
    return true;
  }

  function hasUserActivation() {
    try {
      if (typeof getUserActivation !== "function" || typeof getIsActive !== "function") {
        return false;
      }
      const activation = reflectApply(getUserActivation, nav, []);
      return reflectApply(getIsActive, activation, []) === true;
    } catch {
      return false;
    }
  }

  function requestAutoLink() {
    if (revoked || !canAutoLink) return Promise.resolve(undefined);
    const existing = fresh.get("encounters.db");
    if (existing) return Promise.resolve(existing);
    if (autoLinkPromise) return autoLinkPromise;
    autoLinkPromise = new Promise((resolve) => {
      let done = false;
      const finish = (handle) => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        if (resolveAutoLink === finish) resolveAutoLink = null;
        autoLinkPromise = null;
        resolve(handle);
      };
      resolveAutoLink = finish;
      const timer = setTimeout(() => finish(fresh.get("encounters.db")), 1500);
      try {
        send('{"type":"loa-read-files-auto-link","nonce":"' + nonce + '"}');
      } catch {
        finish(undefined);
      }
    });
    return autoLinkPromise;
  }

  function fileKey(handle) {
    try {
      return kind.call(handle) === "file" ? name.call(handle).toLowerCase() : undefined;
    } catch {
      return undefined;
    }
  }

  bridge.addEventListener("message", (event) => {
    const data = event.data;
    if (data?.hostToken !== hostToken ||
        (data.type !== challenge && data.type !== files &&
         data.type !== empty && data.type !== autoLinkFailed && data.type !== clear)) return;
    event.stopImmediatePropagation?.();
    if (revoked) return;

    switch (data.type) {
      case challenge:
        if (isAsciiDigits(data.navigation)) {
          send('{"type":"loa-read-files-ready","nonce":"' + nonce + '","navigation":"' + data.navigation + '"}');
        }
        break;
      case files:
        if (!Array.isArray(event.additionalObjects)) return;
        for (const handle of event.additionalObjects) {
          const key = fileKey(handle);
          if (approved.has(key) && !fresh.has(key)) fresh.set(key, handle);
        }
        settled = true;
        ready();
        settleAutoLink(fresh.get("encounters.db"));
        break;
      case empty:
        settled = true;
        ready();
        break;
      case autoLinkFailed:
        settleAutoLink(undefined);
        break;
      case clear:
        revoked = settled = true;
        fresh.clear();
        ready();
        settleAutoLink(undefined);
        break;
    }
  }, true);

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

  function pickerAcceptsDb(options) {
    if (options?.multiple) return false;
    const types = options?.types;
    if (!Array.isArray(types) || types.length === 0) return true;
    return types.some((entry) => {
      const accept = entry?.accept;
      if (!accept || typeof accept !== "object") return false;
      return Object.values(accept).some((exts) =>
        Array.isArray(exts)
          ? exts.some((ext) => typeof ext === "string" && ext.toLowerCase() === ".db")
          : typeof exts === "string" && exts.toLowerCase() === ".db"
      );
    });
  }

  if (typeof window.showOpenFilePicker === "function" && origin === "https://neria.lol") {
    const originalPicker = window.showOpenFilePicker;
    window.showOpenFilePicker = function showOpenFilePicker(...args) {
      if (!revoked && pickerAcceptsDb(args[0])) {
        const handle = settled ? fresh.get("encounters.db") : undefined;
        if (handle) return Promise.resolve([handle]);
        if (canAutoLink && hasUserActivation()) {
          return requestAutoLink().then((linked) =>
            linked ? [linked] : originalPicker.apply(this ?? window, args)
          );
        }
      }
      return originalPicker.apply(this ?? window, args);
    };
  }

  if (typeof window.addEventListener === "function" &&
      typeof window.DataTransferItem?.prototype?.getAsFileSystemHandle === "function" &&
      origin === "https://neria.lol") {
    const dropItems = new WeakMap();
    const originalGetHandle = window.DataTransferItem.prototype.getAsFileSystemHandle;
    window.DataTransferItem.prototype.getAsFileSystemHandle = function getAsFileSystemHandle() {
      const linkPromise = dropItems.get(this);
      if (!linkPromise || revoked) {
        return originalGetHandle.apply(this, arguments);
      }
      const fallback = originalGetHandle.apply(this, arguments);
      fallback.catch(() => {});
      return linkPromise.then((linked) => linked ?? fallback);
    };
    window.addEventListener("drop", (event) => {
      if (revoked || !canAutoLink || event?.isTrusted !== true || fresh.has("encounters.db")) return;
      const items = event.dataTransfer?.items;
      if (!items) return;
      for (let i = 0; i < items.length; i += 1) {
        const item = items[i];
        let itemKind;
        try {
          itemKind = typeof getDropItemKind === "function"
            ? reflectApply(getDropItemKind, item, [])
            : undefined;
        } catch {
          itemKind = undefined;
        }
        if (itemKind !== "file") continue;
        let fileName;
        try {
          const file = typeof dropItemGetAsFile === "function"
            ? reflectApply(dropItemGetAsFile, item, [])
            : undefined;
          fileName = file && typeof getFileName === "function"
            ? reflectApply(getFileName, file, [])
            : undefined;
        } catch {
          fileName = undefined;
        }
        if (typeof fileName === "string" && fileName.toLowerCase() === "encounters.db") {
          dropItems.set(item, requestAutoLink());
        }
      }
    }, true);
  }

  send('{"type":"loa-read-files-hello","nonce":"' + nonce + '"}');
})
