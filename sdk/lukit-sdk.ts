/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（TypeScript）
 *
 * 零外部依赖，封装与 Lukit 宿主（PluginHostView + Rust 权限网关）之间的
 * postMessage 通信协议，完整覆盖 P0 / P1 / P2-P3 全部宿主能力。
 */


export type * from "./src/types/index";
import type {
  AttachmentReadFileOptions,
  ConfigureHostInputOptions,
  DisplayChangeEvent,
  FullscreenStateInfo,
  HostClipboardChangedEvent,
  HostEnterEvent,
  HostInputKeyEvent,
  HostInputMeta,
  HostInputSource,
  HostInputSubmitEvent,
  HostLifecycleEvent,
  HostPinnedChangedEvent,
  HttpFetchOptions,
  ImageTransferOptions,
  InspectElementOptions,
  LukitAction,
  LukitClientOptions,
  LukitPluginPermissionMap,
  NotificationSendOptions,
  ObserveAutoHeightOptions,
  OcrRecognizeOptions,
  CaptureRegion,
  CodecCompressOptions,
  CodecDecompressOptions,
  CryptoHashOptions,
  CryptoHmacOptions,
  OpenFileDialogOptions,
  OpenPluginWindowOptions,
  PickSavePathOptions,
  PngCompression,
  PluginContextMenuItem,
  PluginRouteEvent,
  PluginTrayMenuItem,
  PluginTrayMenuPatch,
  PluginWindowMessageEvent,
  PluginWindowMode,
  PowerEventInfo,
  SaveFileDialogOptions,
  ScreenCaptureOptions,
  SecretRequestInputOptions,
  SelectionReadOptions,
  SetHostHeightOptions,
  SetHostInputOptions,
  ShortcutOpenMode,
  SidecarSpawnOptions,
  SidecarStreamEvent,
  StandaloneWindowContext,
  ThemeInfo,
  TrayMenuClickEvent,
  UiProbeHitTestOptions,
  UiTreeSnapshotOptions,
  WindowBoundsChangeEvent,
  WriteAuthorizedFileOptions,
  WriteSaveTargetOptions
} from "./src/types/index";


export interface LukitMediaFileItem {
  path: string;
  name: string;
  ext: string;
  dir: string;
  token?: string | null;
  fileUrl?: string | null;
  thumbUrl?: string | null;
}

export interface LukitOpenFilesEvent {
  pluginId: string;
  featureCode?: string | null;
  files: LukitMediaFileItem[];
}

export interface LukitFileDropEvent {
  pluginId: string;
  position?: { x: number; y: number };
  files: LukitMediaFileItem[];
}

export interface LukitFsDirChangedEvent {
  dir: string;
  pluginId?: string;
  added?: string[];
  removed?: string[];
  modified?: string[];
}

export const LUKIT_PROTOCOL_VERSION = 2 as const;


interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (reason?: unknown) => void;
  timer?: ReturnType<typeof setTimeout>;
}

/**
 * 创建强类型的 Lukit 插件客户端实例。
 */
export function createLukitClient(options: LukitClientOptions = {}) {
  const defaultTimeoutMs = options.defaultTimeoutMs ?? 30_000;
  const bindEscapeKey = options.bindEscapeKey ?? true;

  let seq = 1;
  let clientOpSeq = 1;
  let lastAppliedInputRev = 0;
  let lastEnterEvent: HostEnterEvent | null = null;
  const pending = new Map<number, PendingCall>();
  const enterListeners = new Set<(event: HostEnterEvent) => void>();
  const inputListeners = new Set<(value: string, meta: HostInputMeta) => void>();
  const inputSubmitListeners = new Set<(event: HostInputSubmitEvent) => void>();
  const inputKeyDownListeners = new Set<(event: HostInputKeyEvent) => void>();
  const themeListeners = new Set<(theme: ThemeInfo) => void>();
  const routeListeners = new Set<(event: PluginRouteEvent) => void>();
  const lifecycleListeners = new Set<(event: HostLifecycleEvent) => void>();
  const pinnedListeners = new Set<(event: HostPinnedChangedEvent) => void>();
  const clipboardChangedListeners = new Set<(event: HostClipboardChangedEvent) => void>();
  const windowMessageListeners = new Set<(event: PluginWindowMessageEvent) => void>();
  const sidecarEventListeners = new Set<(event: SidecarStreamEvent) => void>();
  const windowBoundsListeners = new Set<(event: WindowBoundsChangeEvent) => void>();
  const fullscreenListeners = new Set<(event: FullscreenStateInfo) => void>();
  const trayMenuClickListeners = new Set<(event: TrayMenuClickEvent) => void>();
  const displayChangeListeners = new Set<(event: DisplayChangeEvent) => void>();
  const powerEventListeners = new Set<(event: PowerEventInfo) => void>();

  const postToHost = (payload: Record<string, unknown>) => {
    window.parent.postMessage(
      { protocolVersion: LUKIT_PROTOCOL_VERSION, ...payload },
      "*"
    );
  };

  const onMessage = (event: MessageEvent) => {
    if (
      typeof window !== "undefined" &&
      window.parent !== window &&
      event.source !== window.parent
    ) {
      return;
    }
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
        entry.reject(new Error(String(msg.error ?? "Lukit host call failed")));
      }
      return;
    }

    if (msg.type === "lukit:enter") {
      const inputObj =
        msg.input && typeof msg.input === "object"
          ? (msg.input as Record<string, unknown>)
          : {};
      const inputRev = typeof inputObj.rev === "number" ? inputObj.rev : 0;
      if (inputRev > lastAppliedInputRev) {
        lastAppliedInputRev = inputRev;
      }
      const themeObj =
        msg.theme && typeof msg.theme === "object"
          ? (msg.theme as Record<string, unknown>)
          : {};
      const enterEvent: HostEnterEvent = {
        protocolVersion:
          typeof msg.protocolVersion === "number"
            ? msg.protocolVersion
            : LUKIT_PROTOCOL_VERSION,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : "",
        featureCode: typeof msg.featureCode === "string" ? msg.featureCode : "",
        name: typeof msg.name === "string" ? msg.name : "",
        version: typeof msg.version === "string" ? msg.version : "",
        route: typeof msg.route === "string" ? msg.route : null,
        params: msg.params ?? null,
        attachment: msg.attachment ?? null,
        attachmentSeq:
          typeof msg.attachmentSeq === "number" ? msg.attachmentSeq : null,
        input: {
          value: typeof inputObj.value === "string" ? inputObj.value : "",
          rev: inputRev,
          source:
            typeof inputObj.source === "string"
              ? (inputObj.source as HostInputSource)
              : "enter",
        },
        theme: {
          theme: themeObj.theme === "light" ? "light" : "dark",
          resolvedTheme: themeObj.resolvedTheme === "light" ? "light" : "dark",
          material: themeObj.material === "acrylic" ? "acrylic" : "mica",
          accent:
            typeof themeObj.accent === "string" ? themeObj.accent : "#68c6f8",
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
      if (rev > 0 && rev <= lastAppliedInputRev) {
        return;
      }
      if (rev > lastAppliedInputRev) {
        lastAppliedInputRev = rev;
      }
      const meta: HostInputMeta = {
        rev,
        source:
          typeof msg.source === "string"
            ? (msg.source as HostInputSource)
            : "user",
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      inputListeners.forEach((fn) => fn(msg.value, meta));
      return;
    }

    if (msg.type === "lukit:input-submit") {
      const value = typeof msg.value === "string" ? msg.value : "";
      const rawMods =
        msg.modifiers && typeof msg.modifiers === "object"
          ? (msg.modifiers as Record<string, unknown>)
          : {};
      const submitEvent: HostInputSubmitEvent = {
        value,
        seq: typeof msg.seq === "number" ? msg.seq : 0,
        inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        modifiers: {
          ctrl: Boolean(rawMods.ctrl),
          meta: Boolean(rawMods.meta),
          shift: Boolean(rawMods.shift),
          alt: Boolean(rawMods.alt),
        },
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        timestamp:
          typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
      };
      inputSubmitListeners.forEach((fn) => fn(submitEvent));
      return;
    }

    if (msg.type === "lukit:window-message") {
      const wmEvent: PluginWindowMessageEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        from: typeof msg.from === "string" ? msg.from : null,
        target: typeof msg.target === "string" ? msg.target : null,
        payload: msg.payload,
      };
      windowMessageListeners.forEach((fn) => fn(wmEvent));
      return;
    }

    if (msg.type === "lukit:sidecar-event") {
      const scEvent: SidecarStreamEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        sessionId: typeof msg.sessionId === "string" ? msg.sessionId : "",
        event:
          msg.event === "stderr" ||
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
      const boundsEvent: WindowBoundsChangeEvent = {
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
      const fsEvent: FullscreenStateInfo = {
        fullscreen: Boolean(msg.fullscreen),
        state: typeof msg.state === "string" ? msg.state : "unknown",
        supported: Boolean(msg.supported),
      };
      fullscreenListeners.forEach((fn) => fn(fsEvent));
      return;
    }

    if (msg.type === "lukit:tray-menu-click") {
      const trayEvent: TrayMenuClickEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        itemId: typeof msg.itemId === "string" ? msg.itemId : "",
      };
      trayMenuClickListeners.forEach((fn) => fn(trayEvent));
      return;
    }

    if (msg.type === "lukit:display-changed") {
      const dispEvent: DisplayChangeEvent = {
        reason: typeof msg.reason === "string" ? msg.reason : "display-change",
      };
      displayChangeListeners.forEach((fn) => fn(dispEvent));
      return;
    }

    if (msg.type === "lukit:power-event") {
      const powerEvent: PowerEventInfo = {
        event: typeof msg.event === "string" ? msg.event : "resume",
      };
      powerEventListeners.forEach((fn) => fn(powerEvent));
      return;
    }

    if (msg.type === "lukit:input-keydown" && typeof msg.key === "string") {
      const rawMods =
        msg.modifiers && typeof msg.modifiers === "object"
          ? (msg.modifiers as Record<string, unknown>)
          : {};
      const keyEvent: HostInputKeyEvent = {
        key: msg.key,
        code: typeof msg.code === "string" ? msg.code : "",
        value: typeof msg.value === "string" ? msg.value : "",
        inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        modifiers: {
          ctrl: Boolean(rawMods.ctrl),
          meta: Boolean(rawMods.meta),
          shift: Boolean(rawMods.shift),
          alt: Boolean(rawMods.alt),
        },
        repeat: Boolean(msg.repeat),
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        timestamp:
          typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
      };
      inputKeyDownListeners.forEach((fn) => fn(keyEvent));
      return;
    }

    if (msg.type === "lukit:theme") {
      const theme: ThemeInfo = {
        theme: msg.theme === "light" ? "light" : "dark",
        resolvedTheme: msg.resolvedTheme === "light" ? "light" : "dark",
        material: msg.material === "acrylic" ? "acrylic" : "mica",
        accent: typeof msg.accent === "string" ? msg.accent : "#68c6f8",
      };
      themeListeners.forEach((fn) => fn(theme));
      return;
    }

    if (msg.type === "lukit:route") {
      const params =
        msg.params && typeof msg.params === "object"
          ? (msg.params as Record<string, unknown>)
          : {};
      const routeEvent: PluginRouteEvent = {
        route: typeof msg.route === "string" ? msg.route : "",
        params,
        pageId: typeof params.pageId === "string" ? params.pageId : undefined,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
      };
      routeListeners.forEach((fn) => fn(routeEvent));
      return;
    }

    if (msg.type === "lukit:lifecycle") {
      const evt: HostLifecycleEvent = {
        state: msg.state === "shown" ? "shown" : "hidden",
        reason: typeof msg.reason === "string" ? msg.reason : "",
        pinned: Boolean(msg.pinned),
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      lifecycleListeners.forEach((fn) => fn(evt));
      return;
    }

    if (msg.type === "lukit:pinned-changed") {
      const evt: HostPinnedChangedEvent = {
        pinned: Boolean(msg.pinned),
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      pinnedListeners.forEach((fn) => fn(evt));
      return;
    }

    if (msg.type === "lukit:clipboard-changed") {
      const evt: HostClipboardChangedEvent = {
        id: typeof msg.id === "string" ? msg.id : null,
        kind: typeof msg.kind === "string" ? msg.kind : null,
        updatedAt: typeof msg.updatedAt === "number" ? msg.updatedAt : Date.now(),
      };
      clipboardChangedListeners.forEach((fn) => fn(evt));
    }
  };

  type StandaloneHostWindow = Window & {
    __LUKIT_STANDALONE__?: {
      pluginId?: string;
      featureCode?: string;
      label?: string;
      mode?: PluginWindowMode;
      params?: unknown;
    };
    __lukitNativeInvoke?: (action: string, payload: unknown) => Promise<unknown>;
  };

  const getStandaloneBridge = (): StandaloneHostWindow | null => {
    if (typeof window === "undefined") return null;
    const w = window as StandaloneHostWindow;
    return typeof w.__lukitNativeInvoke === "function" ? w : null;
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      const bridge = getStandaloneBridge();
      if (bridge?.__lukitNativeInvoke) {
        bridge
          .__lukitNativeInvoke("window.close", {
            label: bridge.__LUKIT_STANDALONE__?.label,
          })
          .catch(() => {});
      } else {
        postToHost({ type: "lukit:escape" });
      }
    }
  };

  if (typeof window !== "undefined") {
    window.addEventListener("message", onMessage);
    if (bindEscapeKey) {
      window.addEventListener("keydown", onKeyDown);
    }
  }

  function invoke<K extends LukitAction>(
    action: K,
    payload?: LukitPluginPermissionMap[K]["args"],
    timeoutMs?: number
  ): Promise<LukitPluginPermissionMap[K]["result"]> {
    const bridge = getStandaloneBridge();
    if (bridge?.__lukitNativeInvoke) {
      return bridge.__lukitNativeInvoke(
        action,
        payload ?? {}
      ) as Promise<LukitPluginPermissionMap[K]["result"]>;
    }
    return new Promise((resolve, reject) => {
      const reqId = seq++;
      // 交互式弹窗（文件选择、凭证录入、交互截图）默认不强制超时
      const isInteractive =
        action === "dialog.openFile" ||
        action === "dialog.saveFile" ||
        action === "dialog.pickSavePath" ||
        action === "secrets.requestInput" ||
        action === "screen.capture";
      const effectiveTimeout =
        timeoutMs ?? (isInteractive ? 0 : defaultTimeoutMs);

      const entry: PendingCall = {
        resolve: resolve as (v: unknown) => void,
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
  }

  return {
    invoke,

    /** 获取当前运行上下文（停靠 iframe 还是独立窗口） */
    getWindowContext(): StandaloneWindowContext {
      const bridge = getStandaloneBridge();
      if (bridge?.__LUKIT_STANDALONE__) {
        return {
          standalone: true,
          pluginId: bridge.__LUKIT_STANDALONE__.pluginId,
          featureCode: bridge.__LUKIT_STANDALONE__.featureCode,
          label: bridge.__LUKIT_STANDALONE__.label,
          mode: bridge.__LUKIT_STANDALONE__.mode,
          params:
            bridge.__LUKIT_STANDALONE__.params !== undefined
              ? bridge.__LUKIT_STANDALONE__.params
              : lastEnterEvent?.params ?? null,
        };
      }
      return { standalone: false };
    },

    /** 通知宿主退出当前插件并返回主搜索框（在独立窗口内则关闭当前独立窗口） */
    escape() {
      const bridge = getStandaloneBridge();
      if (bridge?.__lukitNativeInvoke) {
        bridge
          .__lukitNativeInvoke("window.close", {
            label: bridge.__LUKIT_STANDALONE__?.label,
          })
          .catch(() => {});
        return;
      }
      postToHost({ type: "lukit:escape" });
    },

    /** 订阅宿主原子进入/重入事件（lukit:enter），默认回放最近一次已缓存的进入快照 */
    onEnter(
      listener: (event: HostEnterEvent) => void,
      opts?: { replayLatest?: boolean }
    ): () => void {
      enterListeners.add(listener);
      if (opts?.replayLatest !== false && lastEnterEvent !== null) {
        listener(lastEnterEvent);
      }
      return () => enterListeners.delete(listener);
    },

    /** 订阅主搜索框透传给插件的实时输入 */
    onInput(listener: (value: string, meta: HostInputMeta) => void): () => void {
      inputListeners.add(listener);
      return () => inputListeners.delete(listener);
    },

    /** 订阅宿主生命周期可见性变化（lukit:lifecycle） */
    onLifecycle(listener: (event: HostLifecycleEvent) => void): () => void {
      lifecycleListeners.add(listener);
      return () => lifecycleListeners.delete(listener);
    },

    /** 订阅宿主钉住状态变化（lukit:pinned-changed） */
    onPinnedChange(listener: (event: HostPinnedChangedEvent) => void): () => void {
      pinnedListeners.add(listener);
      return () => pinnedListeners.delete(listener);
    },

    /** 订阅系统剪贴板变更推送（需 clipboardHistory.read 权限） */
    onClipboardChange(listener: (event: HostClipboardChangedEvent) => void): () => void {
      clipboardChangedListeners.add(listener);
      return () => clipboardChangedListeners.delete(listener);
    },

    /** 订阅宿主主题（dark/light、mica/acrylic、accent）变化 */
    onThemeChange(listener: (theme: ThemeInfo) => void): () => void {
      themeListeners.add(listener);
      return () => themeListeners.delete(listener);
    },

    /** 订阅宿主通过快捷键或深链下发的页面路由切换事件（lukit:route） */
    onRouteChange(listener: (event: PluginRouteEvent) => void): () => void {
      routeListeners.add(listener);
      return () => routeListeners.delete(listener);
    },

    /** 订阅同插件其他独立窗口通过 window.postMessage 发来的点对点消息 */

    /** 订阅外部双击/“打开方式”传入的已授权文件列表（热复用窗口触发；冷启动通过 onEnter params 传入） */
    onOpenFiles(listener: (event: LukitOpenFilesEvent) => void): () => void {
      const onMsg = (ev: MessageEvent) => {
        if (ev.data && typeof ev.data === "object" && ev.data.type === "lukit://open-files") {
          listener(ev.data.payload ?? ev.data);
        }
      };
      window.addEventListener("message", onMsg);
      let unlistenTauri: (() => void) | null = null;
      const tauriListen = (window as unknown as { __TAURI__?: { event?: { listen?: (name: string, cb: (e: { payload: LukitOpenFilesEvent }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
      if (typeof tauriListen === "function") {
        tauriListen("lukit://open-files", (e) => listener(e.payload)).then((fn) => {
          unlistenTauri = fn;
        }).catch(() => {});
      }
      return () => {
        window.removeEventListener("message", onMsg);
        if (unlistenTauri) unlistenTauri();
      };
    },

    /** 订阅窗口原生文件拖放事件（宿主自动授予拖入文件同级目录作用域并生成 lukitmedia:// URL） */
    onFileDrop(listener: (event: LukitFileDropEvent) => void): () => void {
      const onMsg = (ev: MessageEvent) => {
        if (ev.data && typeof ev.data === "object" && ev.data.type === "lukit://file-drop") {
          listener(ev.data.payload ?? ev.data);
        }
      };
      window.addEventListener("message", onMsg);
      let unlistenTauri: (() => void) | null = null;
      const tauriListen = (window as unknown as { __TAURI__?: { event?: { listen?: (name: string, cb: (e: { payload: LukitFileDropEvent }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
      if (typeof tauriListen === "function") {
        tauriListen("lukit://file-drop", (e) => listener(e.payload)).then((fn) => {
          unlistenTauri = fn;
        }).catch(() => {});
      }
      return () => {
        window.removeEventListener("message", onMsg);
        if (unlistenTauri) unlistenTauri();
      };
    },

    /** 订阅 fs.watchDir 目录变更事件 */
    onFsDirChanged(listener: (event: LukitFsDirChangedEvent) => void): () => void {
      const onMsg = (ev: MessageEvent) => {
        if (ev.data && typeof ev.data === "object" && ev.data.type === "lukit://fs-dir-changed") {
          listener(ev.data.payload ?? ev.data);
        }
      };
      window.addEventListener("message", onMsg);
      let unlistenTauri: (() => void) | null = null;
      const tauriListen = (window as unknown as { __TAURI__?: { event?: { listen?: (name: string, cb: (e: { payload: LukitFsDirChangedEvent }) => void) => Promise<() => void> } } }).__TAURI__?.event?.listen;
      if (typeof tauriListen === "function") {
        tauriListen("lukit://fs-dir-changed", (e) => listener(e.payload)).then((fn) => {
          unlistenTauri = fn;
        }).catch(() => {});
      }
      return () => {
        window.removeEventListener("message", onMsg);
        if (unlistenTauri) unlistenTauri();
      };
    },

    onWindowMessage(listener: (event: PluginWindowMessageEvent) => void): () => void {
      windowMessageListeners.add(listener);
      return () => windowMessageListeners.delete(listener);
    },

    /** 订阅流式长驻 Sidecar 进程推送的 stdout / stderr / exit 事件 */
    onSidecarEvent(listener: (event: SidecarStreamEvent) => void): () => void {
      sidecarEventListeners.add(listener);
      return () => sidecarEventListeners.delete(listener);
    },

    /** 订阅独立窗口位置或尺寸变化事件（用于悬浮窗拖拽后持久化位置） */
    onBoundsChange(listener: (event: WindowBoundsChangeEvent) => void): () => void {
      windowBoundsListeners.add(listener);
      return () => windowBoundsListeners.delete(listener);
    },

    /** 订阅系统全屏应用状态变化事件（全屏游戏/视频/PPT 时自动隐藏悬浮窗） */
    onFullscreenChange(listener: (event: FullscreenStateInfo) => void): () => void {
      fullscreenListeners.add(listener);
      return () => fullscreenListeners.delete(listener);
    },

    /** 订阅插件在 Lukit 系统托盘中挂载的快捷子菜单点击事件 */
    onTrayMenuClick(listener: (event: TrayMenuClickEvent) => void): () => void {
      trayMenuClickListeners.add(listener);
      return () => trayMenuClickListeners.delete(listener);
    },

    /** 订阅显示器拓扑、DPI 或系统主题设置变化事件（用于重算任务栏坐标与深浅色） */
    onDisplayChange(listener: (event: DisplayChangeEvent) => void): () => void {
      displayChangeListeners.add(listener);
      return () => displayChangeListeners.delete(listener);
    },

    /** 订阅系统休眠/唤醒与电源状态变更事件（唤醒时可重置网速基线避免假峰值） */
    onPowerEvent(listener: (event: PowerEventInfo) => void): () => void {
      powerEventListeners.add(listener);
      return () => powerEventListeners.delete(listener);
    },

    /** 双向控制 Lukit 宿主顶部输入框（独立窗口模式下自动安全静默跳过） */
    input: {
      /** 设置宿主顶部输入框内容（传 "" 等价于清空） */
      set(value: string, options?: SetHostInputOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "set",
          value: String(value ?? ""),
          baseRev: lastAppliedInputRev,
          clientOpId: clientOpSeq++,
          focus: Boolean(options?.focus),
          select: Boolean(options?.select),
          silent: Boolean(options?.silent),
        });
      },
      /** 清空宿主顶部输入框内容 */
      clear(options?: Omit<SetHostInputOptions, "select">): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "clear",
          value: "",
          baseRev: lastAppliedInputRev,
          clientOpId: clientOpSeq++,
          focus: Boolean(options?.focus),
          silent: Boolean(options?.silent),
        });
      },
      /** 聚焦宿主顶部输入框（可选全选） */
      focus(options?: { select?: boolean }): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "focus",
          select: Boolean(options?.select),
        });
      },
      /** 使宿主顶部输入框失焦 */
      blur(): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "blur",
        });
      },
      /** 自定义当前插件停靠态下宿主输入框的占位提示（传 null 恢复默认） */
      setPlaceholder(placeholder: string | null): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "set-placeholder",
          placeholder,
        });
      },
      /** 配置当前停靠插件的宿主输入派发策略（防抖时长、IME 组合态过滤） */
      configure(options: ConfigureHostInputOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        const payload: Record<string, unknown> = {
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
      onChange(listener: (value: string, meta: HostInputMeta) => void): () => void {
        inputListeners.add(listener);
        return () => inputListeners.delete(listener);
      },
      /** 订阅宿主顶部输入框按下 Enter（含修饰键）的提交事件 */
      onSubmit(listener: (event: HostInputSubmitEvent) => void): () => void {
        inputSubmitListeners.add(listener);
        return () => inputSubmitListeners.delete(listener);
      },
      /** 订阅宿主顶部输入框按需转发的按键事件（需通过 configure({ forwardKeys }) 声明） */
      onKeyDown(listener: (event: HostInputKeyEvent) => void): () => void {
        inputKeyDownListeners.add(listener);
        return () => inputKeyDownListeners.delete(listener);
      },
    },

    /** 释放监听器（单页插件卸载时调用） */
    dispose() {
      if (typeof window !== "undefined") {
        window.removeEventListener("message", onMessage);
        if (bindEscapeKey) {
          window.removeEventListener("keydown", onKeyDown);
        }
      }
      pending.forEach((entry) => {
        if (entry.timer) clearTimeout(entry.timer);
        entry.reject(new Error("Lukit client disposed"));
      });
      pending.clear();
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
    },

    selection: {
      /** 读取当前前台应用所选中的文本（需声明 `selection.read` 权限） */
      read: (opts?: SelectionReadOptions) => invoke("selection.read", opts),
    },

    clipboard: {
      read: () => invoke("clipboard.read"),
      write: (text: string) => invoke("clipboard.write", { text }),
      readImage: (opts?: ImageTransferOptions) => invoke("clipboard.readImage", opts),
      writeImage: (payload: {
        frameId?: string;
        region?: CaptureRegion;
        base64?: string;
        dataUrl?: string;
      }) => invoke("clipboard.writeImage", payload),
      readFiles: () => invoke("clipboard.readFiles"),
      writeFiles: (paths: string[]) => invoke("clipboard.writeFiles", { paths }),
      /** 将图片（frameId/base64/dataUrl）写入插件临时缓存目录并以文件形式写入系统剪贴板（支持直接粘贴为文件，免目录授权） */
      writeImageFile: (payload: {
        frameId?: string;
        region?: CaptureRegion;
        compression?: PngCompression;
        base64?: string;
        dataUrl?: string;
        fileName?: string;
      }) => invoke("clipboard.writeImageFile", payload),
    },

    clipboardHistory: {
      list: (opts?: {
        limit?: number;
        offset?: number;
        kind?: "text" | "image" | "files";
      }) => invoke("clipboardHistory.list", opts),
      search: (query: string, limit?: number) =>
        invoke("clipboardHistory.search", { query, limit }),
      getImage: (
        id: string,
        opts?: { full?: boolean; fileIndex?: number } & ImageTransferOptions
      ) => invoke("clipboardHistory.getImage", { id, ...opts }),
      pin: (id: string, pinned: boolean) =>
        invoke("clipboardHistory.pin", { id, pinned }),
      delete: (id: string) => invoke("clipboardHistory.delete", { id }),
      clear: (includePinned?: boolean) =>
        invoke("clipboardHistory.clear", { includePinned }),
      copy: (id: string) => invoke("clipboardHistory.copy", { id }),
      paste: (id: string) => invoke("clipboardHistory.paste", { id }),
    },

    dialog: {
      openFile: (opts?: OpenFileDialogOptions) => invoke("dialog.openFile", opts),
      saveFile: (opts: SaveFileDialogOptions) => invoke("dialog.saveFile", opts),
      /** 立即弹出系统保存路径选择框并返回插件隔离的 saveToken（不阻塞前端异步编码） */
      pickSavePath: (opts?: PickSavePathOptions) => invoke("dialog.pickSavePath", opts),
      /** 将内容（frameId+region / base64 / dataUrl / text）安全原子写入 pickSavePath 返回的 saveToken 目标 */
      writeSaveTarget: (opts: WriteSaveTargetOptions) =>
        invoke("dialog.writeSaveTarget", opts),
    },

    shell: {
      openExternal: (url: string) => invoke("shell.openExternal", { url }),
      revealInExplorer: (path: string) =>
        invoke("shell.revealInExplorer", { path }),
      showFileProperties: (filePath: string) =>
        invoke("shell.showFileProperties", { filePath }),
      openWith: (filePath: string) =>
        invoke("shell.openWith", { filePath }),
      exec: (command: string, args?: string[]) =>
        invoke("shell.exec", { command, args }),
    },

    http: {
      fetch: (opts: HttpFetchOptions) => invoke("http.fetch", opts),
    },

    ui: {
      notify: (
        message: string,
        optsOrDuration?: number | Omit<NotificationSendOptions, "body">
      ) =>
        invoke(
          "ui.notify",
          typeof optsOrDuration === "number"
            ? { message, durationMs: optsOrDuration }
            : { message, ...(optsOrDuration ?? {}) }
        ),
    },

    notification: {
      send: (opts: NotificationSendOptions) => invoke("notification.send", opts),
    },

    theme: {
      get: () => invoke("theme.get"),
    },

    window: {
      open: (opts?: OpenPluginWindowOptions) => invoke("window.open", opts),
      prewarm: (opts?: OpenPluginWindowOptions) => invoke("window.prewarm", opts),
      close: (label?: string) => invoke("window.close", label ? { label } : {}),
      setFullscreen: (fullscreen: boolean, label?: string) =>
        invoke("window.setFullscreen", label ? { fullscreen, label } : { fullscreen }),
      isFullscreen: (label?: string) =>
        invoke("window.isFullscreen", label ? { label } : {}),
      maximize: (label?: string) =>
        invoke("window.maximize", label ? { label } : {}),
      unmaximize: (label?: string) =>
        invoke("window.unmaximize", label ? { label } : {}),
      isMaximized: (label?: string) =>
        invoke("window.isMaximized", label ? { label } : {}),
      minimize: (label?: string) =>
        invoke("window.minimize", label ? { label } : {}),
      setTitle: (title: string, label?: string) =>
        invoke("window.setTitle", label ? { title, label } : { title }),
      setBounds: (bounds: {
        label?: string;
        x?: number;
        y?: number;
        width?: number;
        height?: number;
        unit?: "logical" | "physical";
      }) => invoke("window.setBounds", bounds),
      getBounds: (label?: string) => invoke("window.getBounds", label ? { label } : {}),
      setIgnoreCursorEvents: (ignore: boolean, label?: string) =>
        invoke("window.setIgnoreCursorEvents", label ? { ignore, label } : { ignore }),
      startDragging: (label?: string) =>
        invoke("window.startDragging", label ? { label } : {}),
      setAlwaysOnTop: (
        alwaysOnTop: boolean,
        labelOrOpts?: string | { label?: string; aboveTaskbar?: boolean }
      ) => {
        if (typeof labelOrOpts === "string") {
          return invoke("window.setAlwaysOnTop", { alwaysOnTop, label: labelOrOpts });
        }
        return invoke("window.setAlwaysOnTop", {
          alwaysOnTop,
          ...(labelOrOpts ?? {}),
        });
      },
      showContextMenu: (
        items: PluginContextMenuItem[],
        opts?: { label?: string; x?: number; y?: number }
      ) => invoke("window.showContextMenu", { items, ...(opts ?? {}) }),
      setExcludeFromCapture: (exclude: boolean, label?: string) =>
        invoke("window.setExcludeFromCapture", label ? { exclude, label } : { exclude }),
      setOpacity: (opacity: number, label?: string) =>
        invoke("window.setOpacity", label ? { opacity, label } : { opacity }),
      postMessage: (targetLabel: string, payload?: unknown, from?: string) =>
        invoke("window.postMessage", {
          targetLabel,
          payload,
          from: from ?? getStandaloneBridge()?.__LUKIT_STANDALONE__?.label,
        }),
      list: () => invoke("window.list"),
      hide: (opts?: string | { label?: string; target?: "main" | "plugin" }) =>
        invoke(
          "window.hide",
          typeof opts === "string"
            ? { label: opts, target: "plugin" }
            : opts ?? {}
        ),
      hideAndPaste: (payload: {
        text?: string;
        frameId?: string;
        region?: CaptureRegion;
        base64?: string;
        dataUrl?: string;
        delayMs?: number;
        keepOpen?: boolean;
      }) => invoke("window.hideAndPaste", payload),
      /** 动态调整当前停靠插件的宿主窗口高度（独立窗口模式下自动安全静默跳过） */
      setHeight(height: number, options?: SetHostHeightOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        if (!Number.isFinite(height)) return;
        postToHost({
          type: "lukit:resize",
          height: Math.ceil(height),
          mode: options?.mode === "window" ? "window" : "content",
        });
      },
      /** 恢复当前停靠插件为宿主默认高度 */
      resetHeight(): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({ type: "lukit:resize", reset: true });
      },
      /** 自动监听指定容器（默认 document.body）的高度变化并实时同步给宿主窗口 */
      observeAutoHeight(
        target?: HTMLElement | null,
        options?: ObserveAutoHeightOptions
      ): () => void {
        if (
          typeof window === "undefined" ||
          typeof document === "undefined" ||
          getStandaloneBridge()
        ) {
          return () => {};
        }
        const el = target ?? document.body ?? document.documentElement;
        if (!el) return () => {};
        const padding =
          typeof options?.padding === "number" && Number.isFinite(options.padding)
            ? options.padding
            : 0;
        let lastSent: number | null = null;
        const measureAndSend = () => {
          const rectH = el.getBoundingClientRect().height;
          const scrollH = el.scrollHeight;
          let h = Math.max(0, Math.ceil(Math.max(rectH, scrollH) + padding));
          if (
            typeof options?.minHeight === "number" &&
            Number.isFinite(options.minHeight)
          ) {
            h = Math.max(Math.ceil(options.minHeight), h);
          }
          if (
            typeof options?.maxHeight === "number" &&
            Number.isFinite(options.maxHeight)
          ) {
            h = Math.min(Math.ceil(options.maxHeight), h);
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
          postToHost({ type: "lukit:resize", height: h, mode: "content" });
        };
        measureAndSend();
        if (typeof ResizeObserver === "undefined") {
          return () => {};
        }
        const ro = new ResizeObserver(() => measureAndSend());
        ro.observe(el);
        return () => ro.disconnect();
      },
    },

    storage: {
      writeBlob: (payload: {
        key: string;
        base64?: string;
        dataUrl?: string;
        text?: string;
      }) => invoke("storage.writeBlob", payload),
      readBlob: (key: string) => invoke("storage.readBlob", { key }),
      deleteBlob: (key: string) => invoke("storage.deleteBlob", { key }),
      listBlobs: () => invoke("storage.listBlobs"),
    },

    screen: {
      listDisplays: () => invoke("screen.listDisplays"),
      getCursor: () => invoke("screen.getCursor"),
      getTaskbarRect: () => invoke("screen.getTaskbarRect"),
      capture: (opts?: ScreenCaptureOptions) => invoke("screen.capture", opts),
      /** 原生零拷贝裁剪内存帧并生成新 frameId/frameUrl */
      cropFrame: (opts: { frameId: string; x: number; y: number; width: number; height: number }) =>
        invoke("screen.cropFrame", opts),
      releaseFrame: (opts?: { frameId?: string; all?: boolean }) =>
        invoke("screen.releaseFrame", opts ?? { all: true }),
      listWindows: (opts?: { includeMinimized?: boolean }) =>
        invoke("screen.listWindows", opts ?? {}),
      inspectElementAt: (x: number, y: number, opts?: InspectElementOptions) =>
        invoke("screen.inspectElementAt", { x, y, ...(opts ?? {}) }),
      /** 一次性批量抓取全屏或指定视口内的可见窗口与 UI 控件树快照（Windows UIA Batch CacheRequest + Win32 回退） */
      getUiTreeSnapshot: (opts?: UiTreeSnapshotOptions) =>
        invoke("screen.getUiTreeSnapshot", opts ?? {}),
    },

    /** 通用宿主 UI 探测服务（常驻 UIA 线程 latest-wins + 内存空间索引 hit-test，需 screen.capture 权限） */
    uiProbe: {
      inspectAt: (x: number, y: number, opts?: InspectElementOptions) =>
        invoke("ui.inspectAt", { x, y, ...(opts ?? {}) }),
      probeSnapshot: (opts?: UiTreeSnapshotOptions & { includeNodes?: boolean }) =>
        invoke("ui.probeSnapshot", opts ?? {}),
      hitTest: (x: number, y: number, opts?: UiProbeHitTestOptions) =>
        invoke("ui.hitTest", { x, y, ...(opts ?? {}) }),
      clearSnapshot: () => invoke("ui.clearSnapshot", {}),
    },

    system: {
      setWallpaper: (filePath: string, fitMode?: "fill" | "fit" | "stretch" | "tile" | "center") =>
        invoke("system.setWallpaper", fitMode ? { filePath, fitMode } : { filePath }),
      getFullscreenState: () => invoke("system.getFullscreenState"),
      getTaskbarAppearance: () => invoke("system.getTaskbarAppearance"),
      getPrivilegeStatus: () => invoke("system.getPrivilegeStatus"),
    },

    tray: {
      setMenu: (items: PluginTrayMenuItem[]) => invoke("tray.setMenu", { items }),
      updateMenuItem: (patch: PluginTrayMenuPatch | PluginTrayMenuPatch[]) =>
        invoke("tray.updateMenuItem", Array.isArray(patch) ? { items: patch } : patch),
      clearMenu: () => invoke("tray.clearMenu"),
    },

    autostart: {
      getStatus: () => invoke("autostart.getStatus"),
      openSettings: () => invoke("autostart.openSettings"),
    },

    attachment: {
      listFiles: () => invoke("attachment.listFiles"),
      stat: (opts?: { path?: string; index?: number }) =>
        invoke("attachment.stat", opts),
      readFile: (opts?: AttachmentReadFileOptions) =>
        invoke("attachment.readFile", opts),
    },

    secrets: {
      requestInput: (opts: SecretRequestInputOptions) =>
        invoke("secrets.requestInput", opts),
      list: () => invoke("secrets.list"),
      delete: (key: string) => invoke("secrets.delete", { key }),
      get: (key: string) => invoke("secrets.get", { key }),
    },

    ocr: {
      getCapabilities: () => invoke("ocr.getCapabilities"),
      recognize: (opts: OcrRecognizeOptions) => invoke("ocr.recognize", opts),
    },

    mouse: {
      sendWheel: (opts: {
        x?: number;
        y?: number;
        deltaY: number;
        deltaX?: number;
      }) => invoke("input.sendWheel", opts),
    },

    sidecar: {
      invoke: <T = unknown>(method: string, params?: Record<string, unknown>) =>
        invoke("sidecar.invoke", { method, params }) as Promise<T>,
      spawn: (opts?: SidecarSpawnOptions) => invoke("sidecar.spawn", opts ?? {}),
      ensure: (opts?: SidecarSpawnOptions) => invoke("sidecar.ensure", opts ?? {}),
      send: (sessionId: string, payload: string | Record<string, unknown>) =>
        invoke(
          "sidecar.send",
          typeof payload === "string"
            ? { sessionId, data: payload }
            : { sessionId, json: payload }
        ),
      kill: (sessionId?: string) =>
        invoke("sidecar.kill", sessionId ? { sessionId } : {}),
      list: () => invoke("sidecar.list"),
    },

    fs: {
      read: () => invoke("fs.read"),
      write: (data: Record<string, unknown>) => invoke("fs.write", { data }),
      pickDirectory: (title?: string) =>
        invoke("fs.pickDirectory", title ? { title } : {}),
      listAuthorizedDirs: () => invoke("fs.listAuthorizedDirs"),
      revokeDirectory: (dirId: string) =>
        invoke("fs.revokeDirectory", { dirId }),
      writeAuthorizedFile: (opts: WriteAuthorizedFileOptions) =>
        invoke("fs.writeAuthorizedFile", opts),
      grantSiblingScope: (filePath: string, thumbWidth?: number) =>
        invoke("fs.grantSiblingScope", thumbWidth ? { filePath, thumbWidth } : { filePath }),
      listDir: (opts: LukitPluginPermissionMap["fs.listDir"]["args"]) =>
        invoke("fs.listDir", opts),
      watchDir: (dirPath: string, extensions?: string[]) =>
        invoke("fs.watchDir", extensions ? { dirPath, extensions } : { dirPath }),
      unwatchDir: (dirPath?: string) =>
        invoke("fs.unwatchDir", dirPath ? { dirPath } : {}),
      trashFile: (filePath: string) =>
        invoke("fs.trashFile", { filePath }),
      renameFile: (filePath: string, newName: string) =>
        invoke("fs.renameFile", { filePath, newName }),
      copyFile: (srcPath: string, destPath: string, overwrite?: boolean) =>
        invoke("fs.copyFile", { srcPath, destPath, overwrite }),
      moveFile: (srcPath: string, destPath: string, overwrite?: boolean) =>
        invoke("fs.moveFile", { srcPath, destPath, overwrite }),
    },

    media: {
      getUrls: (filePath: string, thumbWidth?: number) =>
        invoke("media.getUrls", thumbWidth ? { filePath, thumbWidth } : { filePath }),
    },

    image: {
      getMetadata: (filePath: string) =>
        invoke("image.getMetadata", { filePath }),
      save: (opts: LukitPluginPermissionMap["image.save"]["args"]) =>
        invoke("image.save", opts),
    },


    fileAssociations: {
      getStatus: () => invoke("fileAssociations.getStatus", {}),
      register: (extensions?: string[]) =>
        invoke("fileAssociations.register", extensions ? { extensions } : {}),
      unregister: () => invoke("fileAssociations.unregister", {}),
      openDefaultApps: () => invoke("fileAssociations.openDefaultApps", {}),
    },

    sync: {
      read: () => invoke("sync.read"),
      write: (data: Record<string, unknown>, secretFields?: string[]) =>
        invoke("sync.write", { data, secretFields }),
      delete: () => invoke("sync.delete"),
      quota: () => invoke("sync.quota"),
    },

    shortcuts: {
      list: () => invoke("shortcuts.list"),
      bind: (opts: {
        shortcut: string;
        featureCode?: string;
        openMode?: ShortcutOpenMode;
      }) => invoke("shortcuts.bind", opts),
      unbind: (opts?: {
        featureCode?: string;
        openMode?: ShortcutOpenMode;
        target?: string;
      }) => invoke("shortcuts.unbind", opts ?? {}),
    },

    crypto: {
      encrypt: (plaintext: string) => invoke("crypto.encrypt", { plaintext }),
      decrypt: (ciphertext: string) => invoke("crypto.decrypt", { ciphertext }),
      /** 跨平台无状态哈希/校验和（md5 / sha1 / sha256 / sha384 / sha512 / crc32），不依赖浏览器 Secure Context */
      hash: (opts: CryptoHashOptions) => invoke("crypto.hash", opts),
      /** 跨平台无状态 HMAC（md5 / sha1 / sha256 / sha384 / sha512），支持 hex / base64 / base64url 输出 */
      hmac: (opts: CryptoHmacOptions) => invoke("crypto.hmac", opts),
    },

    codec: {
      /** 跨平台通用压缩（gzip / deflate / deflate-raw），不依赖 WebView CompressionStream */
      compress: (opts: CodecCompressOptions) => invoke("codec.compress", opts),
      /** 跨平台通用解压（gzip / deflate / deflate-raw，带 Zip Bomb 体积保护） */
      decompress: (opts: CodecDecompressOptions) => invoke("codec.decompress", opts),
    },
  };
}

export type LukitClient = ReturnType<typeof createLukitClient>;
