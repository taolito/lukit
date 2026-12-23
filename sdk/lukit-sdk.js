/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（零构建浏览器版 JS）
 *
 * 用法（无需打包器，直接在插件 index.html 中引入）：
 *   <script src="lukit-sdk.js"></script>
 *   <script>
 *     const lukit = window.LukitSDK.createClient();
 *     lukit.onThemeChange((t) => console.log(t));
 *     lukit.clipboard.read().then(({ text }) => console.log(text));
 *   </script>
 */
(function (globalScope) {
  function createClient(options) {
    const opts = options || {};
    const defaultTimeoutMs =
      typeof opts.defaultTimeoutMs === "number" ? opts.defaultTimeoutMs : 30000;
    const bindEscapeKey =
      typeof opts.bindEscapeKey === "boolean" ? opts.bindEscapeKey : true;

    let seq = 1;
    const pending = new Map();
    const inputListeners = new Set();
    const inputSubmitListeners = new Set();
    const inputKeyDownListeners = new Set();
    const themeListeners = new Set();
    const routeListeners = new Set();

    function onMessage(event) {
      const msg = event.data;
      if (!msg || typeof msg !== "object") return;

      if (msg.type === "lukit:response" && typeof msg.reqId === "number") {
        const entry = pending.get(msg.reqId);
        if (!entry) return;
        pending.delete(msg.reqId);
        if (entry.timer) clearTimeout(entry.timer);
        if (msg.ok) {
          entry.resolve(msg.data);
        } else {
          entry.reject(new Error(String(msg.error || "Lukit host call failed")));
        }
        return;
      }

      if (msg.type === "lukit:input" && typeof msg.value === "string") {
        inputListeners.forEach(function (fn) {
          fn(msg.value);
        });
        return;
      }

      if (msg.type === "lukit:input-submit") {
        var submitVal =
          typeof msg.value === "string"
            ? msg.value
            : typeof msg.text === "string"
            ? msg.text
            : "";
        var rawSubmitMods =
          msg.modifiers && typeof msg.modifiers === "object"
            ? msg.modifiers
            : {};
        var submitEvent = {
          value: submitVal,
          seq: typeof msg.seq === "number" ? msg.seq : 0,
          modifiers: {
            ctrl: Boolean(rawSubmitMods.ctrl),
            meta: Boolean(rawSubmitMods.meta),
            shift: Boolean(rawSubmitMods.shift),
            alt: Boolean(rawSubmitMods.alt),
          },
          featureCode:
            typeof msg.featureCode === "string" ? msg.featureCode : null,
          pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
          timestamp:
            typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
        };
        inputSubmitListeners.forEach(function (fn) {
          fn(submitEvent);
        });
        return;
      }

      if (msg.type === "lukit:input-keydown" && typeof msg.key === "string") {
        var rawKeyMods =
          msg.modifiers && typeof msg.modifiers === "object"
            ? msg.modifiers
            : {};
        var keyEvent = {
          key: msg.key,
          code: typeof msg.code === "string" ? msg.code : "",
          value: typeof msg.value === "string" ? msg.value : "",
          modifiers: {
            ctrl: Boolean(rawKeyMods.ctrl),
            meta: Boolean(rawKeyMods.meta),
            shift: Boolean(rawKeyMods.shift),
            alt: Boolean(rawKeyMods.alt),
          },
          repeat: Boolean(msg.repeat),
          featureCode:
            typeof msg.featureCode === "string" ? msg.featureCode : null,
          pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
          timestamp:
            typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
        };
        inputKeyDownListeners.forEach(function (fn) {
          fn(keyEvent);
        });
        return;
      }

      if (msg.type === "lukit:theme") {
        const theme = {
          theme: msg.theme === "light" ? "light" : "dark",
          resolvedTheme: msg.resolvedTheme === "light" ? "light" : "dark",
          material: msg.material === "acrylic" ? "acrylic" : "mica",
          accent: typeof msg.accent === "string" ? msg.accent : "#68c6f8",
        };
        themeListeners.forEach(function (fn) {
          fn(theme);
        });
        return;
      }

      if (msg.type === "lukit:route") {
        const params =
          msg.params && typeof msg.params === "object" ? msg.params : {};
        const routeEvent = {
          route: typeof msg.route === "string" ? msg.route : "",
          params: params,
          pageId: typeof params.pageId === "string" ? params.pageId : undefined,
        };
        routeListeners.forEach(function (fn) {
          fn(routeEvent);
        });
      }
    }

    function isStandalone() {
      return typeof globalScope.__lukitNativeInvoke === "function";
    }

    function onKeyDown(event) {
      if (event.key === "Escape") {
        if (isStandalone()) {
          var ctx = globalScope.__LUKIT_STANDALONE__ || {};
          globalScope
            .__lukitNativeInvoke("window.close", { label: ctx.label })
            .catch(function () {});
        } else {
          globalScope.parent.postMessage({ type: "lukit:escape" }, "*");
        }
      }
    }

    if (typeof globalScope.addEventListener === "function") {
      globalScope.addEventListener("message", onMessage);
      if (bindEscapeKey) {
        globalScope.addEventListener("keydown", onKeyDown);
      }
    }

    function invoke(action, payload, timeoutMs) {
      if (isStandalone()) {
        return globalScope.__lukitNativeInvoke(action, payload || {});
      }
      return new Promise(function (resolve, reject) {
        const reqId = seq++;
        const isInteractive =
          action === "dialog.openFile" ||
          action === "dialog.saveFile" ||
          action === "secrets.requestInput" ||
          action === "screen.capture";
        const effectiveTimeout =
          typeof timeoutMs === "number"
            ? timeoutMs
            : isInteractive
              ? 0
              : defaultTimeoutMs;

        const entry = { resolve: resolve, reject: reject, timer: null };
        if (effectiveTimeout > 0) {
          entry.timer = setTimeout(function () {
            pending.delete(reqId);
            reject(
              new Error(
                "Lukit invoke timeout (" + effectiveTimeout + "ms): " + action
              )
            );
          }, effectiveTimeout);
        }
        pending.set(reqId, entry);

        globalScope.parent.postMessage(
          {
            type: "lukit:invoke",
            reqId: reqId,
            action: action,
            payload: payload || {},
          },
          "*"
        );
      });
    }

    return {
      invoke: invoke,
      getWindowContext: function () {
        if (isStandalone() && globalScope.__LUKIT_STANDALONE__) {
          return {
            standalone: true,
            pluginId: globalScope.__LUKIT_STANDALONE__.pluginId,
            featureCode: globalScope.__LUKIT_STANDALONE__.featureCode,
            label: globalScope.__LUKIT_STANDALONE__.label,
            mode: globalScope.__LUKIT_STANDALONE__.mode,
          };
        }
        return { standalone: false };
      },
      escape: function () {
        if (isStandalone()) {
          var ctx = globalScope.__LUKIT_STANDALONE__ || {};
          globalScope
            .__lukitNativeInvoke("window.close", { label: ctx.label })
            .catch(function () {});
          return;
        }
        globalScope.parent.postMessage({ type: "lukit:escape" }, "*");
      },
      onInput: function (fn) {
        inputListeners.add(fn);
        return function () {
          inputListeners.delete(fn);
        };
      },
      onThemeChange: function (fn) {
        themeListeners.add(fn);
        return function () {
          themeListeners.delete(fn);
        };
      },
      onRouteChange: function (fn) {
        routeListeners.add(fn);
        return function () {
          routeListeners.delete(fn);
        };
      },
      input: {
        set: function (value, options) {
          if (isStandalone() || !globalScope.parent) return;
          var opts = options || {};
          globalScope.parent.postMessage(
            {
              type: "lukit:set-input",
              value: value == null ? "" : String(value),
              focus: Boolean(opts.focus),
              select: Boolean(opts.select),
              silent: Boolean(opts.silent),
            },
            "*"
          );
        },
        clear: function (options) {
          if (isStandalone() || !globalScope.parent) return;
          var opts = options || {};
          globalScope.parent.postMessage(
            {
              type: "lukit:set-input",
              value: "",
              focus: Boolean(opts.focus),
              silent: Boolean(opts.silent),
            },
            "*"
          );
        },
        focus: function (options) {
          if (isStandalone() || !globalScope.parent) return;
          var opts = options || {};
          globalScope.parent.postMessage(
            {
              type: "lukit:input-control",
              action: "focus",
              select: Boolean(opts.select),
            },
            "*"
          );
        },
        blur: function () {
          if (isStandalone() || !globalScope.parent) return;
          globalScope.parent.postMessage(
            {
              type: "lukit:input-control",
              action: "blur",
            },
            "*"
          );
        },
        setPlaceholder: function (placeholder) {
          if (isStandalone() || !globalScope.parent) return;
          globalScope.parent.postMessage(
            {
              type: "lukit:input-control",
              action: "set-placeholder",
              placeholder: placeholder == null ? null : String(placeholder),
            },
            "*"
          );
        },
        configure: function (options) {
          if (isStandalone() || !globalScope.parent) return;
          var opts = options || {};
          var payload = {
            type: "lukit:input-control",
            action: "configure",
          };
          if (opts.debounceMs !== undefined) {
            payload.debounceMs = opts.debounceMs;
          }
          if (opts.emitDuringComposition !== undefined) {
            payload.emitDuringComposition = opts.emitDuringComposition;
          }
          if (opts.forwardKeys !== undefined) {
            payload.forwardKeys = opts.forwardKeys;
          }
          globalScope.parent.postMessage(payload, "*");
        },
        onChange: function (fn) {
          inputListeners.add(fn);
          return function () {
            inputListeners.delete(fn);
          };
        },
        onSubmit: function (fn) {
          inputSubmitListeners.add(fn);
          return function () {
            inputSubmitListeners.delete(fn);
          };
        },
        onKeyDown: function (fn) {
          inputKeyDownListeners.add(fn);
          return function () {
            inputKeyDownListeners.delete(fn);
          };
        },
      },
      dispose: function () {
        if (typeof globalScope.removeEventListener === "function") {
          globalScope.removeEventListener("message", onMessage);
          if (bindEscapeKey) {
            globalScope.removeEventListener("keydown", onKeyDown);
          }
        }
        pending.forEach(function (entry) {
          if (entry.timer) clearTimeout(entry.timer);
          entry.reject(new Error("Lukit client disposed"));
        });
        pending.clear();
        inputListeners.clear();
        inputSubmitListeners.clear();
        inputKeyDownListeners.clear();
        themeListeners.clear();
        routeListeners.clear();
      },
      clipboard: {
        read: function () {
          return invoke("clipboard.read");
        },
        write: function (text) {
          return invoke("clipboard.write", { text: text });
        },
        readImage: function () {
          return invoke("clipboard.readImage");
        },
        writeImage: function (payload) {
          return invoke("clipboard.writeImage", payload);
        },
        readFiles: function () {
          return invoke("clipboard.readFiles");
        },
        writeFiles: function (paths) {
          return invoke("clipboard.writeFiles", { paths: paths });
        },
      },
      clipboardHistory: {
        list: function (opts) {
          return invoke("clipboardHistory.list", opts);
        },
        search: function (query, limit) {
          return invoke("clipboardHistory.search", { query: query, limit: limit });
        },
        getImage: function (id, opts) {
          var payload = { id: id };
          if (opts && typeof opts === "object") {
            if (typeof opts.full === "boolean") payload.full = opts.full;
            if (typeof opts.fileIndex === "number") payload.fileIndex = opts.fileIndex;
          }
          return invoke("clipboardHistory.getImage", payload);
        },
        copy: function (id) {
          return invoke("clipboardHistory.copy", { id: id });
        },
        pin: function (id, pinned) {
          return invoke("clipboardHistory.pin", { id: id, pinned: pinned });
        },
        delete: function (id) {
          return invoke("clipboardHistory.delete", { id: id });
        },
        clear: function (includePinned) {
          return invoke("clipboardHistory.clear", { includePinned: includePinned });
        },
        paste: function (id) {
          return invoke("clipboardHistory.paste", { id: id });
        },
      },
      dialog: {
        openFile: function (opts) {
          return invoke("dialog.openFile", opts);
        },
        saveFile: function (opts) {
          return invoke("dialog.saveFile", opts);
        },
      },
      shell: {
        openExternal: function (url) {
          return invoke("shell.openExternal", { url: url });
        },
        revealInExplorer: function (path) {
          return invoke("shell.revealInExplorer", { path: path });
        },
        exec: function (command, args) {
          return invoke("shell.exec", { command: command, args: args });
        },
      },
      http: {
        fetch: function (opts) {
          return invoke("http.fetch", opts);
        },
      },
      ui: {
        notify: function (message, durationMs) {
          return invoke("ui.notify", { message: message, durationMs: durationMs });
        },
      },
      theme: {
        get: function () {
          return invoke("theme.get");
        },
      },
      window: {
        open: function (opts) {
          return invoke("window.open", opts);
        },
        close: function (label) {
          return invoke("window.close", label ? { label: label } : {});
        },
        setBounds: function (bounds) {
          return invoke("window.setBounds", bounds);
        },
        list: function () {
          return invoke("window.list");
        },
        hide: function () {
          return invoke("window.hide");
        },
        hideAndPaste: function (payload) {
          return invoke("window.hideAndPaste", payload);
        },
        setHeight: function (height, options) {
          if (isStandalone() || !globalScope.parent) return;
          if (typeof height !== "number" || !isFinite(height)) return;
          var opts = options || {};
          globalScope.parent.postMessage(
            {
              type: "lukit:resize",
              height: Math.ceil(height),
              mode: opts.mode === "window" ? "window" : "content",
            },
            "*"
          );
        },
        resetHeight: function () {
          if (isStandalone() || !globalScope.parent) return;
          globalScope.parent.postMessage(
            { type: "lukit:resize", reset: true },
            "*"
          );
        },
        observeAutoHeight: function (target, options) {
          if (
            isStandalone() ||
            !globalScope.parent ||
            typeof document === "undefined"
          ) {
            return function () {};
          }
          var el = target || document.body || document.documentElement;
          if (!el) return function () {};
          var opts = options || {};
          var padding =
            typeof opts.padding === "number" && isFinite(opts.padding)
              ? opts.padding
              : 0;
          var lastSent = null;
          var measureAndSend = function () {
            var rectH = el.getBoundingClientRect().height;
            var scrollH = el.scrollHeight;
            var h = Math.max(0, Math.ceil(Math.max(rectH, scrollH) + padding));
            if (typeof opts.minHeight === "number" && isFinite(opts.minHeight)) {
              h = Math.max(Math.ceil(opts.minHeight), h);
            }
            if (typeof opts.maxHeight === "number" && isFinite(opts.maxHeight)) {
              h = Math.min(Math.ceil(opts.maxHeight), h);
            }
            if (
              lastSent !== null &&
              !(h === 0 && lastSent !== 0) &&
              !(lastSent === 0 && h !== 0) &&
              Math.abs(h - lastSent) <= 1
            ) {
              return;
            }
            lastSent = h;
            globalScope.parent.postMessage(
              { type: "lukit:resize", height: h, mode: "content" },
              "*"
            );
          };
          measureAndSend();
          if (typeof ResizeObserver === "undefined") {
            return function () {};
          }
          var ro = new ResizeObserver(function () {
            measureAndSend();
          });
          ro.observe(el);
          return function () {
            ro.disconnect();
          };
        },
      },
      storage: {
        writeBlob: function (payload) {
          return invoke("storage.writeBlob", payload);
        },
        readBlob: function (key) {
          return invoke("storage.readBlob", { key: key });
        },
        deleteBlob: function (key) {
          return invoke("storage.deleteBlob", { key: key });
        },
        listBlobs: function () {
          return invoke("storage.listBlobs");
        },
      },
      screen: {
        capture: function (opts) {
          return invoke("screen.capture", opts);
        },
      },
      secrets: {
        requestInput: function (opts) {
          return invoke("secrets.requestInput", opts);
        },
        list: function () {
          return invoke("secrets.list"),
        },
        delete: function (key) {
          return invoke("secrets.delete", { key: key });
        },
        get: function (key) {
          return invoke("secrets.get", { key: key });
        },
      },
      sidecar: {
        invoke: function (method, params) {
          return invoke("sidecar.invoke", { method: method, params: params });
        },
      },
      fs: {
        read: function () {
          return invoke("fs.read");
        },
        write: function (data) {
          return invoke("fs.write", { data: data });
        },
      },
      sync: {
        read: function () {
          return invoke("sync.read");
        },
        write: function (data, secretFields) {
          return invoke("sync.write", { data: data, secretFields: secretFields });
        },
        delete: function () {
          return invoke("sync.delete");
        },
        quota: function () {
          return invoke("sync.quota");
        },
      },
      shortcuts: {
        list: function () {
          return invoke("shortcuts.list");
        },
        bind: function (opts) {
          return invoke("shortcuts.bind", opts || {});
        },
        unbind: function (opts) {
          return invoke("shortcuts.unbind", opts || {});
        },
      },
      crypto: {
        encrypt: function (plaintext) {
          return invoke("crypto.encrypt", { plaintext: plaintext });
        },
        decrypt: function (ciphertext) {
          return invoke("crypto.decrypt", { ciphertext: ciphertext });
        },
      },
    };
  }

  globalScope.LukitSDK = { createClient: createClient };
})(typeof window !== "undefined" ? window : globalThis);
