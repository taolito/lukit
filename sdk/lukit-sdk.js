/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（零构建浏览器版 JS，Protocol v2）
 * Auto-generated from sdk/lukit-sdk.ts & sdk/src/client/* by scripts/build-browser.mjs. Do not edit manually.
 *
 * 用法（无需打包器，直接在插件 index.html 中引入）：
 *   <script src="lukit-sdk.js"></script>
 *   <script>
 *     const lukit = window.LukitSDK.createClient();
 *     lukit.onEnter((ev) => console.log(ev));
 *   </script>
 */
(function (globalScope) {
"use strict";

// --- src/client/standalone.js ---
const __mod_0 = (() => {
function getStandaloneBridge() {
    if (typeof window === "undefined")
        return null;
    const w = window;
    return typeof w.__lukitNativeInvoke === "function" ? w : null;
}
function createPostToHost(protocolVersion) {
    return (payload) => {
        window.parent.postMessage({ protocolVersion, ...payload }, "*");
    };
}
function getStandaloneWindowContext(lastEnterEvent) {
    const bridge = getStandaloneBridge();
    if (bridge?.__LUKIT_STANDALONE__) {
        return {
            standalone: true,
            pluginId: bridge.__LUKIT_STANDALONE__.pluginId,
            featureCode: bridge.__LUKIT_STANDALONE__.featureCode,
            label: bridge.__LUKIT_STANDALONE__.label,
            mode: bridge.__LUKIT_STANDALONE__.mode,
            params: bridge.__LUKIT_STANDALONE__.params !== undefined
                ? bridge.__LUKIT_STANDALONE__.params
                : lastEnterEvent?.params ?? null,
        };
    }
    return { standalone: false };
}
function sendEscapeToHost(postToHost) {
    const bridge = getStandaloneBridge();
    if (bridge?.__lukitNativeInvoke) {
        const label = bridge.__LUKIT_STANDALONE__?.label;
        if (bridge.__LUKIT_STANDALONE__?.reusable) {
            bridge
                .__lukitNativeInvoke("window.hide", { label, target: "plugin" })
                .catch(() => { });
        }
        else {
            bridge.__lukitNativeInvoke("window.close", { label }).catch(() => { });
        }
        return;
    }
    postToHost({ type: "lukit:escape" });
}
function createInvokeTransport(options) {
    const { defaultTimeoutMs, postToHost } = options;
    let seq = 1;
    const pending = new Map();
    const invoke = (action, payload, timeoutMs) => {
        const bridge = getStandaloneBridge();
        if (bridge?.__lukitNativeInvoke) {
            return bridge.__lukitNativeInvoke(action, payload ?? {});
        }
        return new Promise((resolve, reject) => {
            const reqId = seq++;
            // 交互式弹窗/菜单（文件/目录选择、凭证录入、右键菜单、交互截图）默认不强制超时
            const isInteractive = action === "dialog.openFile" ||
                action === "dialog.saveFile" ||
                action === "dialog.pickSavePath" ||
                action === "fs.pickDirectory" ||
                action === "window.showContextMenu" ||
                action === "secrets.requestInput" ||
                action === "screen.capture";
            const effectiveTimeout = timeoutMs ?? (isInteractive ? 0 : defaultTimeoutMs);
            const entry = {
                resolve: resolve,
                reject,
            };
            if (effectiveTimeout > 0) {
                entry.timer = setTimeout(() => {
                    pending.delete(reqId);
                    reject(new Error(`Lukit invoke timeout (${effectiveTimeout}ms): ${action}`));
                }, effectiveTimeout);
            }
            pending.set(reqId, entry);
            postToHost({
                type: "lukit:invoke",
                reqId,
                action,
                payload: payload ?? {},
            });
        });
    };
    const handleResponse = (msg) => {
        if (typeof msg.reqId !== "number")
            return;
        const entry = pending.get(msg.reqId);
        if (!entry)
            return;
        pending.delete(msg.reqId);
        if (entry.timer)
            clearTimeout(entry.timer);
        if (msg.ok) {
            entry.resolve(msg.data);
        }
        else {
            entry.reject(new Error(String(msg.error ?? "Lukit host call failed")));
        }
    };
    const rejectAllPending = (reason) => {
        pending.forEach((entry) => {
            if (entry.timer)
                clearTimeout(entry.timer);
            entry.reject(new Error(reason));
        });
        pending.clear();
    };
    return {
        invoke,
        handleResponse,
        rejectAllPending,
    };
}
return { getStandaloneBridge, createPostToHost, getStandaloneWindowContext, sendEscapeToHost, createInvokeTransport };
})();

// --- src/client/events.js ---
const __mod_1 = (() => {
function addListener(set, listener) {
    set.add(listener);
    return () => {
        set.delete(listener);
    };
}
function subscribeHostOrTauriEvent(channel, listener) {
    if (typeof window === "undefined")
        return () => { };
    const onMsg = (ev) => {
        if (window.parent !== window && ev.source !== window.parent) {
            return;
        }
        if (ev.data && typeof ev.data === "object" && ev.data.type === channel) {
            listener((ev.data.payload ?? ev.data));
        }
    };
    window.addEventListener("message", onMsg);
    let unlistenTauri = null;
    let disposed = false;
    const tauriListen = window.__TAURI__?.event
        ?.listen;
    if (typeof tauriListen === "function") {
        tauriListen(channel, (e) => listener(e.payload))
            .then((fn) => {
            if (disposed)
                fn();
            else
                unlistenTauri = fn;
        })
            .catch(() => { });
    }
    return () => {
        disposed = true;
        window.removeEventListener("message", onMsg);
        if (unlistenTauri)
            unlistenTauri();
    };
}
function parseModifiers(raw) {
    const mods = raw && typeof raw === "object" ? raw : {};
    return {
        ctrl: Boolean(mods.ctrl),
        meta: Boolean(mods.meta),
        shift: Boolean(mods.shift),
        alt: Boolean(mods.alt),
    };
}
function createClientEvents(options) {
    const { protocolVersion, onResponse } = options;
    let lastAppliedInputRev = 0;
    let lastEnterEvent = null;
    const enterListeners = new Set();
    const inputListeners = new Set();
    const inputSubmitListeners = new Set();
    const inputKeyDownListeners = new Set();
    const themeListeners = new Set();
    const routeListeners = new Set();
    const lifecycleListeners = new Set();
    const pinnedListeners = new Set();
    const clipboardChangedListeners = new Set();
    const windowMessageListeners = new Set();
    const sidecarEventListeners = new Set();
    const windowBoundsListeners = new Set();
    const fullscreenListeners = new Set();
    const trayMenuClickListeners = new Set();
    const displayChangeListeners = new Set();
    const powerEventListeners = new Set();
    const settingsChangedListeners = new Set();
    const streamEventListeners = new Set();
    const onMessage = (event) => {
        if (typeof window !== "undefined" &&
            window.parent !== window &&
            event.source !== window.parent) {
            return;
        }
        const msg = event.data;
        if (!msg || typeof msg !== "object")
            return;
        if (msg.type === "lukit:response" && typeof msg.reqId === "number") {
            onResponse(msg);
            return;
        }
        if (msg.type === "lukit:stream-event" && typeof msg.streamId === "string") {
            streamEventListeners.forEach((fn) => fn(msg));
            return;
        }
        if (msg.type === "lukit:enter") {
            const inputObj = msg.input && typeof msg.input === "object"
                ? msg.input
                : {};
            const inputRev = typeof inputObj.rev === "number" ? inputObj.rev : 0;
            if (inputRev > lastAppliedInputRev) {
                lastAppliedInputRev = inputRev;
            }
            const themeObj = msg.theme && typeof msg.theme === "object"
                ? msg.theme
                : {};
            const enterEvent = {
                protocolVersion: typeof msg.protocolVersion === "number"
                    ? msg.protocolVersion
                    : protocolVersion,
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : "",
                featureCode: typeof msg.featureCode === "string" ? msg.featureCode : "",
                name: typeof msg.name === "string" ? msg.name : "",
                version: typeof msg.version === "string" ? msg.version : "",
                route: typeof msg.route === "string" ? msg.route : null,
                params: msg.params ?? null,
                attachment: msg.attachment ?? null,
                attachmentSeq: typeof msg.attachmentSeq === "number" ? msg.attachmentSeq : null,
                input: {
                    value: typeof inputObj.value === "string" ? inputObj.value : "",
                    rev: inputRev,
                    source: typeof inputObj.source === "string"
                        ? inputObj.source
                        : "enter",
                },
                theme: {
                    theme: themeObj.theme === "light" ? "light" : "dark",
                    resolvedTheme: themeObj.resolvedTheme === "light" ? "light" : "dark",
                    material: themeObj.material === "acrylic" ? "acrylic" : "mica",
                    accent: typeof themeObj.accent === "string" ? themeObj.accent : "#68c6f8",
                },
                visible: Boolean(msg.visible),
                pinned: Boolean(msg.pinned),
                standalone: Boolean(msg.standalone),
            };
            lastEnterEvent = enterEvent;
            enterListeners.forEach((fn) => fn(enterEvent));
            return;
        }
        if (msg.type === "lukit:input" && typeof msg.value === "string") {
            const rev = typeof msg.rev === "number" ? msg.rev : 0;
            if (rev > 0 && rev <= lastAppliedInputRev)
                return;
            if (rev > lastAppliedInputRev)
                lastAppliedInputRev = rev;
            const meta = {
                rev,
                source: typeof msg.source === "string"
                    ? msg.source
                    : "user",
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
            };
            inputListeners.forEach((fn) => fn(msg.value, meta));
            return;
        }
        if (msg.type === "lukit:input-submit") {
            const submitEvent = {
                value: typeof msg.value === "string" ? msg.value : "",
                seq: typeof msg.seq === "number" ? msg.seq : 0,
                inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                modifiers: parseModifiers(msg.modifiers),
                featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
                timestamp: typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
            };
            inputSubmitListeners.forEach((fn) => fn(submitEvent));
            return;
        }
        if (msg.type === "lukit:window-message") {
            const wmEvent = {
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
                from: typeof msg.from === "string" ? msg.from : null,
                target: typeof msg.target === "string" ? msg.target : null,
                payload: msg.payload,
            };
            windowMessageListeners.forEach((fn) => fn(wmEvent));
            return;
        }
        if (msg.type === "lukit:sidecar-event") {
            const scEvent = {
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
                sessionId: typeof msg.sessionId === "string" ? msg.sessionId : "",
                event: msg.event === "stderr" ||
                    msg.event === "exit" ||
                    msg.event === "restarting" ||
                    msg.event === "restarted"
                    ? msg.event
                    : "stdout",
                data: typeof msg.data === "string" ? msg.data : undefined,
                json: msg.json,
                code: typeof msg.code === "number" ? msg.code : null,
                attempt: typeof msg.attempt === "number" ? msg.attempt : undefined,
                delayMs: typeof msg.delayMs === "number" ? msg.delayMs : undefined,
                pid: typeof msg.pid === "number" ? msg.pid : undefined,
                restartCount: typeof msg.restartCount === "number" ? msg.restartCount : undefined,
                circuitBroken: typeof msg.circuitBroken === "boolean" ? msg.circuitBroken : undefined,
            };
            sidecarEventListeners.forEach((fn) => fn(scEvent));
            return;
        }
        if (msg.type === "lukit:window-bounds") {
            const boundsEvent = {
                label: typeof msg.label === "string" ? msg.label : "",
                visible: Boolean(msg.visible),
                scaleFactor: typeof msg.scaleFactor === "number" ? msg.scaleFactor : 1,
                x: typeof msg.x === "number" ? msg.x : 0,
                y: typeof msg.y === "number" ? msg.y : 0,
                width: typeof msg.width === "number" ? msg.width : 0,
                height: typeof msg.height === "number" ? msg.height : 0,
                physicalX: typeof msg.physicalX === "number" ? msg.physicalX : 0,
                physicalY: typeof msg.physicalY === "number" ? msg.physicalY : 0,
                physicalWidth: typeof msg.physicalWidth === "number" ? msg.physicalWidth : 0,
                physicalHeight: typeof msg.physicalHeight === "number" ? msg.physicalHeight : 0,
                reason: msg.reason === "resized" ? "resized" : "moved",
            };
            windowBoundsListeners.forEach((fn) => fn(boundsEvent));
            return;
        }
        if (msg.type === "lukit:fullscreen-changed") {
            const fsEvent = {
                fullscreen: Boolean(msg.fullscreen),
                state: typeof msg.state === "string" ? msg.state : "unknown",
                supported: Boolean(msg.supported),
            };
            fullscreenListeners.forEach((fn) => fn(fsEvent));
            return;
        }
        if (msg.type === "lukit:tray-menu-click") {
            const trayEvent = {
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
                itemId: typeof msg.itemId === "string" ? msg.itemId : "",
            };
            trayMenuClickListeners.forEach((fn) => fn(trayEvent));
            return;
        }
        if (msg.type === "lukit:display-changed") {
            const dispEvent = {
                reason: typeof msg.reason === "string" ? msg.reason : "display-change",
            };
            displayChangeListeners.forEach((fn) => fn(dispEvent));
            return;
        }
        if (msg.type === "lukit:power-event") {
            const powerEvent = {
                event: typeof msg.event === "string" ? msg.event : "resume",
            };
            powerEventListeners.forEach((fn) => fn(powerEvent));
            return;
        }
        if (msg.type === "lukit:input-keydown" && typeof msg.key === "string") {
            const keyEvent = {
                key: msg.key,
                code: typeof msg.code === "string" ? msg.code : "",
                value: typeof msg.value === "string" ? msg.value : "",
                inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                modifiers: parseModifiers(msg.modifiers),
                repeat: Boolean(msg.repeat),
                featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
                timestamp: typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
            };
            inputKeyDownListeners.forEach((fn) => fn(keyEvent));
            return;
        }
        if (msg.type === "lukit:theme") {
            const theme = {
                theme: msg.theme === "light" ? "light" : "dark",
                resolvedTheme: msg.resolvedTheme === "light" ? "light" : "dark",
                material: msg.material === "acrylic" ? "acrylic" : "mica",
                accent: typeof msg.accent === "string" ? msg.accent : "#68c6f8",
            };
            themeListeners.forEach((fn) => fn(theme));
            return;
        }
        if (msg.type === "lukit:route") {
            const params = msg.params && typeof msg.params === "object"
                ? msg.params
                : {};
            const routeEvent = {
                route: typeof msg.route === "string" ? msg.route : "",
                params,
                pageId: typeof params.pageId === "string" ? params.pageId : undefined,
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
            };
            routeListeners.forEach((fn) => fn(routeEvent));
            return;
        }
        if (msg.type === "lukit:lifecycle") {
            const evt = {
                state: msg.state === "shown" ? "shown" : "hidden",
                reason: typeof msg.reason === "string" ? msg.reason : "",
                pinned: Boolean(msg.pinned),
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
            };
            lifecycleListeners.forEach((fn) => fn(evt));
            return;
        }
        if (msg.type === "lukit:pinned-changed") {
            const evt = {
                pinned: Boolean(msg.pinned),
                enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
            };
            pinnedListeners.forEach((fn) => fn(evt));
            return;
        }
        if (msg.type === "lukit:clipboard-changed") {
            const evt = {
                id: typeof msg.id === "string" ? msg.id : null,
                kind: typeof msg.kind === "string" ? msg.kind : null,
                updatedAt: typeof msg.updatedAt === "number" ? msg.updatedAt : Date.now(),
            };
            clipboardChangedListeners.forEach((fn) => fn(evt));
            return;
        }
        if (msg.type === "lukit:settings-changed") {
            const evt = {
                pluginId: typeof msg.pluginId === "string" ? msg.pluginId : "",
                values: msg.values && typeof msg.values === "object"
                    ? msg.values
                    : {},
            };
            settingsChangedListeners.forEach((fn) => fn(evt));
        }
    };
    const subscriptions = {
        /** 订阅宿主原子进入/重入事件（lukit:enter），默认回放最近一次已缓存的进入快照 */
        onEnter(listener, opts) {
            const unsub = addListener(enterListeners, listener);
            if (opts?.replayLatest !== false && lastEnterEvent !== null) {
                listener(lastEnterEvent);
            }
            return unsub;
        },
        /** 订阅主搜索框透传给插件的实时输入 */
        onInput: (listener) => addListener(inputListeners, listener),
        /** 订阅宿主生命周期可见性变化（lukit:lifecycle） */
        onLifecycle: (listener) => addListener(lifecycleListeners, listener),
        /** 订阅宿主钉住状态变化（lukit:pinned-changed） */
        onPinnedChange: (listener) => addListener(pinnedListeners, listener),
        /** 订阅系统剪贴板变更推送（需 clipboardHistory.read 权限） */
        onClipboardChange: (listener) => addListener(clipboardChangedListeners, listener),
        /** 订阅宿主主题（dark/light、mica/acrylic、accent）变化 */
        onThemeChange: (listener) => addListener(themeListeners, listener),
        /** 订阅宿主通过快捷键或深链下发的页面路由切换事件（lukit:route） */
        onRouteChange: (listener) => addListener(routeListeners, listener),
        /** 订阅外部双击/“打开方式”传入的已授权文件列表（热复用窗口触发；冷启动通过 onEnter params 传入） */
        onOpenFiles: (listener) => subscribeHostOrTauriEvent("lukit://open-files", listener),
        /** 订阅窗口原生文件拖放事件（宿主自动授予拖入文件同级目录作用域并生成 lukitmedia:// URL） */
        onFileDrop: (listener) => subscribeHostOrTauriEvent("lukit://file-drop", listener),
        /** 订阅 fs.watchDir 目录变更事件 */
        onFsDirChanged: (listener) => subscribeHostOrTauriEvent("lukit://fs-dir-changed", listener),
        /** 订阅同插件其他独立窗口通过 window.postMessage 发来的点对点消息 */
        onWindowMessage: (listener) => addListener(windowMessageListeners, listener),
        /** 订阅流式长驻 Sidecar 进程推送的 stdout / stderr / exit 事件 */
        onSidecarEvent: (listener) => addListener(sidecarEventListeners, listener),
        /** 订阅独立窗口位置或尺寸变化事件（用于悬浮窗拖拽后持久化位置） */
        onBoundsChange: (listener) => addListener(windowBoundsListeners, listener),
        /** 订阅系统全屏应用状态变化事件（全屏游戏/视频/PPT 时自动隐藏悬浮窗） */
        onFullscreenChange: (listener) => addListener(fullscreenListeners, listener),
        /** 订阅插件在 Lukit 系统托盘中挂载的快捷子菜单点击事件 */
        onTrayMenuClick: (listener) => addListener(trayMenuClickListeners, listener),
        /** 订阅显示器拓扑、DPI 或系统主题设置变化事件（用于重算任务栏坐标与深浅色） */
        onDisplayChange: (listener) => addListener(displayChangeListeners, listener),
        /** 订阅系统休眠/唤醒与电源状态变更事件（唤醒时可重置网速基线避免假峰值） */
        onPowerEvent: (listener) => addListener(powerEventListeners, listener),
        /** 订阅宿主设置面板修改插件声明式配置项后推送的实时变更事件（lukit:settings-changed） */
        onSettingsChanged: (listener) => addListener(settingsChangedListeners, listener),
        /** 订阅统一流式输出事件（`http.fetchStream` / `runtime.invokeStream`） */
        onStreamEvent: (listener) => addListener(streamEventListeners, listener),
    };
    return {
        onMessage,
        subscriptions,
        getLastEnterEvent: () => lastEnterEvent,
        getLastAppliedInputRev: () => lastAppliedInputRev,
        onInputSubmit: (listener) => addListener(inputSubmitListeners, listener),
        onInputKeyDown: (listener) => addListener(inputKeyDownListeners, listener),
        clearAll() {
            lastEnterEvent = null;
            enterListeners.clear();
            inputListeners.clear();
            inputSubmitListeners.clear();
            inputKeyDownListeners.clear();
            themeListeners.clear();
            routeListeners.clear();
            lifecycleListeners.clear();
            pinnedListeners.clear();
            clipboardChangedListeners.clear();
            windowMessageListeners.clear();
            sidecarEventListeners.clear();
            windowBoundsListeners.clear();
            fullscreenListeners.clear();
            trayMenuClickListeners.clear();
            displayChangeListeners.clear();
            powerEventListeners.clear();
            settingsChangedListeners.clear();
            streamEventListeners.clear();
        },
    };
}
return { createClientEvents };
})();

// --- src/client/streams.js ---
const __mod_2 = (() => {
/**
 * 将宿主 `lukit:stream-event` 推送事件桥接为标准 `AsyncIterable<LukitStreamEvent>`，
 * 支持 `AbortSignal` 与 `for await` 提前 `break` 时自动发送 `stream.cancel`。
 */
function createStreamHandle(openPromise, invoke, onStreamEvent, signal) {
    let targetStreamId = null;
    let closed = false;
    let cancelled = false;
    let cancelDispatched = false;
    const bufferedBeforeId = [];
    const queue = [];
    const waiters = [];
    const wakeAllDone = () => {
        while (waiters.length > 0) {
            const resolve = waiters.shift();
            resolve?.({ value: undefined, done: true });
        }
    };
    const pushEvent = (ev) => {
        if (closed)
            return;
        if (ev.kind === "done" || ev.kind === "error") {
            closed = true;
        }
        if (waiters.length > 0) {
            const resolve = waiters.shift();
            resolve?.({ value: ev, done: false });
            if (closed) {
                cleanup();
                wakeAllDone();
            }
            return;
        }
        queue.push(ev);
        if (closed) {
            cleanup();
        }
    };
    const unlisten = onStreamEvent((ev) => {
        if (!ev || typeof ev.streamId !== "string")
            return;
        if (targetStreamId === null) {
            bufferedBeforeId.push(ev);
            return;
        }
        if (ev.streamId === targetStreamId) {
            pushEvent(ev);
        }
    });
    const dispatchCancelOnce = async (sid) => {
        if (cancelDispatched)
            return false;
        cancelDispatched = true;
        try {
            const res = await invoke("stream.cancel", { streamId: sid });
            return Boolean(res?.cancelled);
        }
        catch {
            return false;
        }
    };
    const cancel = async () => {
        if (cancelled)
            return false;
        cancelled = true;
        closed = true;
        cleanup();
        wakeAllDone();
        try {
            const meta = await openPromise;
            return await dispatchCancelOnce(meta.streamId);
        }
        catch {
            return false;
        }
    };
    const onAbort = () => {
        void cancel();
    };
    const cleanup = () => {
        unlisten();
        if (signal) {
            signal.removeEventListener("abort", onAbort);
        }
    };
    if (signal) {
        if (signal.aborted) {
            void cancel();
        }
        else {
            signal.addEventListener("abort", onAbort, { once: true });
        }
    }
    openPromise.then((meta) => {
        targetStreamId = meta.streamId;
        for (const ev of bufferedBeforeId.splice(0)) {
            if (ev.streamId === targetStreamId) {
                pushEvent(ev);
            }
        }
        if (cancelled) {
            void dispatchCancelOnce(meta.streamId);
        }
    }, (err) => {
        pushEvent({
            streamId: "",
            kind: "error",
            error: err instanceof Error ? err.message : String(err),
            code: "OPEN_FAILED",
        });
    });
    const iterator = {
        next() {
            if (queue.length > 0) {
                const next = queue.shift();
                return Promise.resolve({ value: next, done: false });
            }
            if (closed) {
                return Promise.resolve({
                    value: undefined,
                    done: true,
                });
            }
            return new Promise((resolve) => {
                waiters.push(resolve);
            });
        },
        return() {
            if (!closed) {
                void cancel();
            }
            return Promise.resolve({
                value: undefined,
                done: true,
            });
        },
    };
    return {
        meta: openPromise,
        get streamId() {
            return openPromise.then((m) => m.streamId);
        },
        cancel,
        [Symbol.asyncIterator]() {
            return iterator;
        },
    };
}
return { createStreamHandle };
})();

// --- src/client/namespacesCore.js ---
const __mod_3 = (() => {
const { getStandaloneBridge } = __mod_0;
const { createStreamHandle } = __mod_2;
function createCoreNamespaces(deps) {
    const { invoke, postToHost, getLastAppliedInputRev, onInput, onInputSubmit, onInputKeyDown, onStreamEvent, } = deps;
    let clientOpSeq = 1;
    return {
        /** 双向控制 Lukit 宿主顶部输入框（独立窗口模式下自动安全静默跳过） */
        input: {
            /** 设置宿主顶部输入框内容（传 "" 等价于清空） */
            set(value, options) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({
                    type: "lukit:input-control",
                    action: "set",
                    value: String(value ?? ""),
                    baseRev: getLastAppliedInputRev(),
                    clientOpId: clientOpSeq++,
                    focus: Boolean(options?.focus),
                    select: Boolean(options?.select),
                    silent: Boolean(options?.silent),
                });
            },
            /** 清空宿主顶部输入框内容 */
            clear(options) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({
                    type: "lukit:input-control",
                    action: "clear",
                    value: "",
                    baseRev: getLastAppliedInputRev(),
                    clientOpId: clientOpSeq++,
                    focus: Boolean(options?.focus),
                    silent: Boolean(options?.silent),
                });
            },
            /** 聚焦宿主顶部输入框（可选全选） */
            focus(options) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({
                    type: "lukit:input-control",
                    action: "focus",
                    select: Boolean(options?.select),
                });
            },
            /** 使宿主顶部输入框失焦 */
            blur() {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({
                    type: "lukit:input-control",
                    action: "blur",
                });
            },
            /** 自定义当前插件停靠态下宿主输入框的占位提示（传 null 恢复默认） */
            setPlaceholder(placeholder) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({
                    type: "lukit:input-control",
                    action: "set-placeholder",
                    placeholder,
                });
            },
            /** 配置当前停靠插件的宿主输入派发策略（防抖时长、IME 组合态过滤） */
            configure(options) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                const payload = {
                    type: "lukit:input-control",
                    action: "configure",
                };
                if (options.debounceMs !== undefined) {
                    payload.debounceMs = options.debounceMs;
                }
                if (options.emitDuringComposition !== undefined) {
                    payload.emitDuringComposition = options.emitDuringComposition;
                }
                if (options.forwardKeys !== undefined) {
                    payload.forwardKeys = options.forwardKeys;
                }
                postToHost(payload);
            },
            /** 订阅宿主顶部输入框实时输入（onInput 的语义化别名） */
            onChange(listener) {
                return onInput(listener);
            },
            /** 订阅宿主顶部输入框按下 Enter（含修饰键）的提交事件 */
            onSubmit(listener) {
                return onInputSubmit(listener);
            },
            /** 订阅宿主顶部输入框按需转发的按键事件（需通过 configure({ forwardKeys }) 声明） */
            onKeyDown(listener) {
                return onInputKeyDown(listener);
            },
        },
        selection: {
            /** 读取当前前台应用所选中的文本（需声明 `selection.read` 权限） */
            read: (opts) => invoke("selection.read", opts),
        },
        clipboard: {
            read: () => invoke("clipboard.read"),
            write: (text) => invoke("clipboard.write", { text }),
            readImage: (opts) => invoke("clipboard.readImage", opts),
            writeImage: (payload) => invoke("clipboard.writeImage", payload),
            readFiles: () => invoke("clipboard.readFiles"),
            writeFiles: (paths) => invoke("clipboard.writeFiles", { paths }),
            /** 将图片（frameId/base64/dataUrl）写入插件临时缓存目录并以文件形式写入系统剪贴板（支持直接粘贴为文件，免目录授权） */
            writeImageFile: (payload) => invoke("clipboard.writeImageFile", payload),
        },
        clipboardHistory: {
            list: (opts) => invoke("clipboardHistory.list", opts),
            search: (query, limit) => invoke("clipboardHistory.search", { query, limit }),
            getImage: (id, opts) => invoke("clipboardHistory.getImage", { id, ...opts }),
            pin: (id, pinned) => invoke("clipboardHistory.pin", { id, pinned }),
            delete: (id) => invoke("clipboardHistory.delete", { id }),
            clear: (includePinned) => invoke("clipboardHistory.clear", { includePinned }),
            copy: (id) => invoke("clipboardHistory.copy", { id }),
            paste: (id) => invoke("clipboardHistory.paste", { id }),
        },
        dialog: {
            openFile: (opts) => invoke("dialog.openFile", opts),
            saveFile: (opts) => invoke("dialog.saveFile", opts),
            /** 立即弹出系统保存路径选择框并返回插件隔离的 saveToken（不阻塞前端异步编码） */
            pickSavePath: (opts) => invoke("dialog.pickSavePath", opts),
            /** 将内容（frameId+region / base64 / dataUrl / text）安全原子写入 pickSavePath 返回的 saveToken 目标 */
            writeSaveTarget: (opts) => invoke("dialog.writeSaveTarget", opts),
        },
        shell: {
            openExternal: (url) => invoke("shell.openExternal", { url }),
            revealInExplorer: (path) => invoke("shell.revealInExplorer", { path }),
            showFileProperties: (filePath) => invoke("shell.showFileProperties", { filePath }),
            openWith: (filePath) => invoke("shell.openWith", { filePath }),
            exec: (command, args, options) => invoke("shell.exec", { command, args, ...options }),
        },
        http: {
            fetch: (opts) => invoke("http.fetch", opts),
            /** 流式 HTTP 请求（支持 SSE / NDJSON / UTF-8 文本 / Base64 与 AbortSignal，返回 AsyncIterable 句柄） */
            fetchStream: (opts) => {
                const { signal, ...rest } = opts;
                return createStreamHandle(invoke("http.fetchStream", rest), invoke, onStreamEvent, signal);
            },
        },
        stream: {
            cancel: (streamId) => invoke("stream.cancel", { streamId }),
        },
        /** 0-WebView 搜索行内预览本地索引（需声明 `search.inline` 权限） */
        search: {
            setInlineItems: (items) => invoke("search.setInlineItems", { items }),
            clearInlineItems: () => invoke("search.clearInlineItems", {}),
        },
        ui: {
            notify: (message, optsOrDuration) => invoke("ui.notify", typeof optsOrDuration === "number"
                ? { message, durationMs: optsOrDuration }
                : { message, ...(optsOrDuration ?? {}) }),
        },
        notification: {
            send: (opts) => invoke("notification.send", opts),
        },
        theme: {
            get: () => invoke("theme.get"),
        },
        window: {
            open: (opts) => invoke("window.open", opts),
            prewarm: (opts) => invoke("window.prewarm", opts),
            close: (label) => invoke("window.close", label ? { label } : {}),
            setFullscreen: (fullscreen, label) => invoke("window.setFullscreen", label ? { fullscreen, label } : { fullscreen }),
            isFullscreen: (label) => invoke("window.isFullscreen", label ? { label } : {}),
            maximize: (label) => invoke("window.maximize", label ? { label } : {}),
            unmaximize: (label) => invoke("window.unmaximize", label ? { label } : {}),
            isMaximized: (label) => invoke("window.isMaximized", label ? { label } : {}),
            minimize: (label) => invoke("window.minimize", label ? { label } : {}),
            setTitle: (title, label) => invoke("window.setTitle", label ? { title, label } : { title }),
            setBounds: (bounds) => invoke("window.setBounds", bounds),
            getBounds: (label) => invoke("window.getBounds", label ? { label } : {}),
            setIgnoreCursorEvents: (ignore, label) => invoke("window.setIgnoreCursorEvents", label ? { ignore, label } : { ignore }),
            startDragging: (label) => invoke("window.startDragging", label ? { label } : {}),
            setAlwaysOnTop: (alwaysOnTop, labelOrOpts) => {
                if (typeof labelOrOpts === "string") {
                    return invoke("window.setAlwaysOnTop", {
                        alwaysOnTop,
                        label: labelOrOpts,
                    });
                }
                return invoke("window.setAlwaysOnTop", {
                    alwaysOnTop,
                    ...(labelOrOpts ?? {}),
                });
            },
            showContextMenu: (items, opts) => invoke("window.showContextMenu", { items, ...(opts ?? {}) }),
            setExcludeFromCapture: (exclude, label) => invoke("window.setExcludeFromCapture", label ? { exclude, label } : { exclude }),
            setOpacity: (opacity, label) => invoke("window.setOpacity", label ? { opacity, label } : { opacity }),
            postMessage: (targetLabel, payload, from) => invoke("window.postMessage", {
                targetLabel,
                payload,
                from: from ?? getStandaloneBridge()?.__LUKIT_STANDALONE__?.label,
            }),
            list: () => invoke("window.list"),
            hide: (opts) => invoke("window.hide", typeof opts === "string"
                ? { label: opts, target: "plugin" }
                : opts ?? {}),
            setPinned: (pinned, opts) => invoke("window.setPinned", typeof opts === "string"
                ? { pinned, label: opts, target: "plugin" }
                : { pinned, ...(opts ?? {}) }),
            getPinned: (opts) => invoke("window.getPinned", typeof opts === "string"
                ? { label: opts, target: "plugin" }
                : opts ?? {}),
            setLayout: (layout) => invoke("window.setLayout", layout),
            getLayout: (featureCode) => invoke("window.getLayout", featureCode ? { featureCode } : {}),
            openMain: (opts) => invoke("window.openMain", opts ?? {}),
            hideAndPaste: (payload) => invoke("window.hideAndPaste", payload),
            /** 动态调整当前停靠插件的宿主窗口高度（独立窗口模式下自动安全静默跳过） */
            setHeight(height, options) {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                if (!Number.isFinite(height))
                    return;
                postToHost({
                    type: "lukit:resize",
                    height: Math.ceil(height),
                    mode: options?.mode === "window" ? "window" : "content",
                });
            },
            /** 恢复当前停靠插件为宿主默认高度 */
            resetHeight() {
                if (typeof window === "undefined" || getStandaloneBridge())
                    return;
                postToHost({ type: "lukit:resize", reset: true });
            },
            /** 自动监听指定容器（默认 document.body）的高度变化并实时同步给宿主窗口 */
            observeAutoHeight(target, options) {
                if (typeof window === "undefined" ||
                    typeof document === "undefined" ||
                    getStandaloneBridge()) {
                    return () => { };
                }
                const el = target ?? document.body ?? document.documentElement;
                if (!el)
                    return () => { };
                const padding = typeof options?.padding === "number" &&
                    Number.isFinite(options.padding)
                    ? options.padding
                    : 0;
                let lastSent = null;
                const measureAndSend = () => {
                    const rectH = el.getBoundingClientRect().height;
                    const scrollH = el.scrollHeight;
                    let h = Math.max(0, Math.ceil(Math.max(rectH, scrollH) + padding));
                    if (typeof options?.minHeight === "number" &&
                        Number.isFinite(options.minHeight)) {
                        h = Math.max(Math.ceil(options.minHeight), h);
                    }
                    if (typeof options?.maxHeight === "number" &&
                        Number.isFinite(options.maxHeight)) {
                        h = Math.min(Math.ceil(options.maxHeight), h);
                    }
                    if (lastSent !== null &&
                        !(h === 0 && lastSent !== 0) &&
                        !(lastSent === 0 && h !== 0) &&
                        Math.abs(h - lastSent) <= 1) {
                        return;
                    }
                    lastSent = h;
                    postToHost({ type: "lukit:resize", height: h, mode: "content" });
                };
                measureAndSend();
                if (typeof ResizeObserver === "undefined") {
                    return () => { };
                }
                const ro = new ResizeObserver(() => measureAndSend());
                ro.observe(el);
                return () => ro.disconnect();
            },
        },
        /** 宿主能力探测与跨插件动作接力（零额外权限） */
        host: {
            getCapabilities: () => invoke("host.getCapabilities"),
            handoff: (opts) => invoke("host.handoff", opts),
        },
        /** 通用本地 AI / 二进制运行时状态查询与按需调用（OCR / TTS / STT / LLM / Embedding / ASR） */
        runtime: {
            listCapabilities: () => invoke("runtime.listCapabilities"),
            getStatus: (capability) => invoke("runtime.getStatus", { capability }),
            invoke: (opts) => invoke("runtime.invoke", opts),
            /** 流式调用本地共享运行时（支持进度/增量分块与 AbortSignal） */
            invokeStream: (opts) => {
                const { signal, ...rest } = opts;
                return createStreamHandle(invoke("runtime.invokeStream", rest), invoke, onStreamEvent, signal);
            },
        },
        sidecar: {
            invoke: (method, params) => invoke("sidecar.invoke", { method, params }),
            spawn: (opts) => invoke("sidecar.spawn", opts ?? {}),
            ensure: (opts) => invoke("sidecar.ensure", opts ?? {}),
            send: (sessionId, payload) => invoke("sidecar.send", typeof payload === "string"
                ? { sessionId, data: payload }
                : { sessionId, json: payload }),
            kill: (sessionId) => invoke("sidecar.kill", sessionId ? { sessionId } : {}),
            list: () => invoke("sidecar.list"),
        },
    };
}
return { createCoreNamespaces };
})();

// --- src/client/namespacesMedia.js ---
const __mod_4 = (() => {
function createMediaNamespaces(invoke) {
    return {
        storage: {
            writeBlob: (payload) => invoke("storage.writeBlob", payload),
            readBlob: (key) => invoke("storage.readBlob", { key }),
            deleteBlob: (key) => invoke("storage.deleteBlob", { key }),
            listBlobs: () => invoke("storage.listBlobs"),
        },
        screen: {
            listDisplays: () => invoke("screen.listDisplays"),
            getCursor: () => invoke("screen.getCursor"),
            getTaskbarRect: () => invoke("screen.getTaskbarRect"),
            capture: (opts) => invoke("screen.capture", opts),
            /** 原生零拷贝裁剪内存帧并生成新 frameId/frameUrl */
            cropFrame: (opts) => invoke("screen.cropFrame", opts),
            releaseFrame: (opts) => invoke("screen.releaseFrame", opts ?? { all: true }),
            listWindows: (opts) => invoke("screen.listWindows", opts ?? {}),
            inspectElementAt: (x, y, opts) => invoke("screen.inspectElementAt", { x, y, ...(opts ?? {}) }),
            /** 一次性批量抓取全屏或指定视口内的可见窗口与 UI 控件树快照（Windows UIA Batch CacheRequest + Win32 回退） */
            getUiTreeSnapshot: (opts) => invoke("screen.getUiTreeSnapshot", opts ?? {}),
        },
        /** 通用宿主 UI 探测服务（常驻 UIA 线程 latest-wins + 内存空间索引 hit-test，需 screen.capture 权限） */
        uiProbe: {
            inspectAt: (x, y, opts) => invoke("ui.inspectAt", { x, y, ...(opts ?? {}) }),
            probeSnapshot: (opts) => invoke("ui.probeSnapshot", opts ?? {}),
            hitTest: (x, y, opts) => invoke("ui.hitTest", { x, y, ...(opts ?? {}) }),
            clearSnapshot: () => invoke("ui.clearSnapshot", {}),
        },
        system: {
            setWallpaper: (filePath, fitMode) => invoke("system.setWallpaper", fitMode ? { filePath, fitMode } : { filePath }),
            getFullscreenState: () => invoke("system.getFullscreenState"),
            getTaskbarAppearance: () => invoke("system.getTaskbarAppearance"),
            getPrivilegeStatus: () => invoke("system.getPrivilegeStatus"),
        },
        tray: {
            setMenu: (items) => invoke("tray.setMenu", { items }),
            updateMenuItem: (patch) => invoke("tray.updateMenuItem", Array.isArray(patch) ? { items: patch } : patch),
            clearMenu: () => invoke("tray.clearMenu"),
        },
        autostart: {
            getStatus: () => invoke("autostart.getStatus"),
            openSettings: () => invoke("autostart.openSettings"),
        },
        attachment: {
            listFiles: () => invoke("attachment.listFiles"),
            stat: (opts) => invoke("attachment.stat", opts),
            readFile: (opts) => invoke("attachment.readFile", opts),
        },
        secrets: {
            requestInput: (opts) => invoke("secrets.requestInput", opts),
            list: () => invoke("secrets.list"),
            delete: (key) => invoke("secrets.delete", { key }),
            get: (key) => invoke("secrets.get", { key }),
        },
        ocr: {
            getCapabilities: () => invoke("ocr.getCapabilities"),
            recognize: (opts) => invoke("ocr.recognize", opts),
        },
        mouse: {
            sendWheel: (opts) => invoke("input.sendWheel", opts),
        },
        fs: {
            read: () => invoke("fs.read"),
            write: (data) => invoke("fs.write", { data }),
            pickDirectory: (title) => invoke("fs.pickDirectory", title ? { title } : {}),
            listAuthorizedDirs: () => invoke("fs.listAuthorizedDirs"),
            revokeDirectory: (dirId) => invoke("fs.revokeDirectory", { dirId }),
            writeAuthorizedFile: (opts) => invoke("fs.writeAuthorizedFile", opts),
            grantSiblingScope: (filePath, thumbWidth) => invoke("fs.grantSiblingScope", thumbWidth ? { filePath, thumbWidth } : { filePath }),
            listDir: (opts) => invoke("fs.listDir", opts),
            watchDir: (dirPath, extensions) => invoke("fs.watchDir", extensions ? { dirPath, extensions } : { dirPath }),
            unwatchDir: (dirPath) => invoke("fs.unwatchDir", dirPath ? { dirPath } : {}),
            trashFile: (filePath) => invoke("fs.trashFile", { filePath }),
            renameFile: (filePath, newName) => invoke("fs.renameFile", { filePath, newName }),
            copyFile: (srcPath, destPath, overwrite) => invoke("fs.copyFile", { srcPath, destPath, overwrite }),
            moveFile: (srcPath, destPath, overwrite) => invoke("fs.moveFile", { srcPath, destPath, overwrite }),
        },
        media: {
            getUrls: (filePath, thumbWidth) => invoke("media.getUrls", thumbWidth ? { filePath, thumbWidth } : { filePath }),
        },
        image: {
            getMetadata: (filePath) => invoke("image.getMetadata", { filePath }),
            save: (opts) => invoke("image.save", opts),
        },
        fileAssociations: {
            getStatus: () => invoke("fileAssociations.getStatus", {}),
            register: (extensions) => invoke("fileAssociations.register", extensions ? { extensions } : {}),
            unregister: () => invoke("fileAssociations.unregister", {}),
            openDefaultApps: () => invoke("fileAssociations.openDefaultApps", {}),
        },
        sync: {
            read: () => invoke("sync.read"),
            write: (data, secretFields) => invoke("sync.write", { data, secretFields }),
            delete: () => invoke("sync.delete"),
            quota: () => invoke("sync.quota"),
        },
        shortcuts: {
            list: () => invoke("shortcuts.list"),
            bind: (opts) => invoke("shortcuts.bind", opts),
            unbind: (opts) => invoke("shortcuts.unbind", opts ?? {}),
        },
        crypto: {
            encrypt: (plaintext) => invoke("crypto.encrypt", { plaintext }),
            decrypt: (ciphertext) => invoke("crypto.decrypt", { ciphertext }),
            /** 跨平台无状态哈希/校验和（md5 / sha1 / sha256 / sha384 / sha512 / crc32），不依赖浏览器 Secure Context */
            hash: (opts) => invoke("crypto.hash", opts),
            /** 跨平台无状态 HMAC（md5 / sha1 / sha256 / sha384 / sha512），支持 hex / base64 / base64url 输出 */
            hmac: (opts) => invoke("crypto.hmac", opts),
        },
        codec: {
            /** 跨平台通用压缩（gzip / deflate / deflate-raw），不依赖 WebView CompressionStream */
            compress: (opts) => invoke("codec.compress", opts),
            /** 跨平台通用解压（gzip / deflate / deflate-raw，带 Zip Bomb 体积保护） */
            decompress: (opts) => invoke("codec.decompress", opts),
        },
    };
}
return { createMediaNamespaces };
})();

// --- lukit-sdk.js ---
const __mod_5 = (() => {
/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（TypeScript）
 *
 * 零外部依赖，封装与 Lukit 宿主（PluginHostView + Rust 权限网关）之间的
 * postMessage 通信协议，完整覆盖 P0 / P1 / P2-P3 全部宿主能力。
 */
const { createInvokeTransport, createPostToHost, getStandaloneWindowContext, sendEscapeToHost } = __mod_0;
const { createClientEvents } = __mod_1;
const { createCoreNamespaces } = __mod_3;
const { createMediaNamespaces } = __mod_4;
const LUKIT_PROTOCOL_VERSION = 2;
/**
 * 创建强类型的 Lukit 插件客户端实例。
 */
function createLukitClient(options = {}) {
    const defaultTimeoutMs = options.defaultTimeoutMs ?? 30000;
    const bindEscapeKey = options.bindEscapeKey ?? true;
    const postToHost = createPostToHost(LUKIT_PROTOCOL_VERSION);
    const transport = createInvokeTransport({ defaultTimeoutMs, postToHost });
    const events = createClientEvents({
        protocolVersion: LUKIT_PROTOCOL_VERSION,
        onResponse: transport.handleResponse,
    });
    const onKeyDown = (event) => {
        if (event.key === "Escape") {
            sendEscapeToHost(postToHost);
        }
    };
    if (typeof window !== "undefined") {
        window.addEventListener("message", events.onMessage);
        if (bindEscapeKey) {
            window.addEventListener("keydown", onKeyDown);
        }
    }
    const coreNamespaces = createCoreNamespaces({
        invoke: transport.invoke,
        postToHost,
        getLastAppliedInputRev: events.getLastAppliedInputRev,
        onInput: events.subscriptions.onInput,
        onInputSubmit: events.onInputSubmit,
        onInputKeyDown: events.onInputKeyDown,
        onStreamEvent: events.subscriptions.onStreamEvent,
    });
    const mediaNamespaces = createMediaNamespaces(transport.invoke);
    return {
        invoke: transport.invoke,
        /** 获取当前运行上下文（停靠 iframe 还是独立窗口） */
        getWindowContext() {
            return getStandaloneWindowContext(events.getLastEnterEvent());
        },
        /** 通知宿主退出当前插件并返回主搜索框（在独立窗口内则关闭当前独立窗口） */
        escape() {
            sendEscapeToHost(postToHost);
        },
        ...events.subscriptions,
        /** 释放监听器（单页插件卸载时调用） */
        dispose() {
            if (typeof window !== "undefined") {
                window.removeEventListener("message", events.onMessage);
                if (bindEscapeKey) {
                    window.removeEventListener("keydown", onKeyDown);
                }
            }
            transport.rejectAllPending("Lukit client disposed");
            events.clearAll();
        },
        ...coreNamespaces,
        ...mediaNamespaces,
    };
}
return { LUKIT_PROTOCOL_VERSION, createLukitClient };
})();

globalScope.LukitSDK = {
  LUKIT_PROTOCOL_VERSION: __mod_5.LUKIT_PROTOCOL_VERSION,
  createClient: __mod_5.createLukitClient,
  createLukitClient: __mod_5.createLukitClient,
};
})(typeof window !== "undefined" ? window : globalThis);
