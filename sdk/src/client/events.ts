import type {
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
  HostSettingsChangedEvent,
  LukitStreamEvent,
  PluginRouteEvent,
  PluginWindowMessageEvent,
  PowerEventInfo,
  SidecarStreamEvent,
  ThemeInfo,
  TrayMenuClickEvent,
  WindowBoundsChangeEvent,
} from "../types/index";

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

type TauriEventWindow = Window & {
  __TAURI__?: {
    event?: {
      listen?: <T>(
        name: string,
        cb: (e: { payload: T }) => void
      ) => Promise<() => void>;
    };
  };
};

function addListener<T>(set: Set<T>, listener: T): () => void {
  set.add(listener);
  return () => {
    set.delete(listener);
  };
}

function subscribeHostOrTauriEvent<T>(
  channel: string,
  listener: (event: T) => void
): () => void {
  if (typeof window === "undefined") return () => {};
  const onMsg = (ev: MessageEvent) => {
    if (window.parent !== window && ev.source !== window.parent) {
      return;
    }
    if (ev.data && typeof ev.data === "object" && ev.data.type === channel) {
      listener((ev.data.payload ?? ev.data) as T);
    }
  };
  window.addEventListener("message", onMsg);
  let unlistenTauri: (() => void) | null = null;
  let disposed = false;
  const tauriListen = (window as unknown as TauriEventWindow).__TAURI__?.event
    ?.listen;
  if (typeof tauriListen === "function") {
    tauriListen<T>(channel, (e) => listener(e.payload))
      .then((fn) => {
        if (disposed) fn();
        else unlistenTauri = fn;
      })
      .catch(() => {});
  }
  return () => {
    disposed = true;
    window.removeEventListener("message", onMsg);
    if (unlistenTauri) unlistenTauri();
  };
}

function parseModifiers(raw: unknown) {
  const mods = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  return {
    ctrl: Boolean(mods.ctrl),
    meta: Boolean(mods.meta),
    shift: Boolean(mods.shift),
    alt: Boolean(mods.alt),
  };
}

export function createClientEvents(options: {
  protocolVersion: number;
  onResponse: (msg: Record<string, unknown>) => void;
}) {
  const { protocolVersion, onResponse } = options;

  let lastAppliedInputRev = 0;
  let lastEnterEvent: HostEnterEvent | null = null;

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
  const settingsChangedListeners = new Set<(event: HostSettingsChangedEvent) => void>();
  const streamEventListeners = new Set<(event: LukitStreamEvent) => void>();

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
      onResponse(msg as Record<string, unknown>);
      return;
    }

    if (msg.type === "lukit:stream-event" && typeof msg.streamId === "string") {
      streamEventListeners.forEach((fn) => fn(msg as unknown as LukitStreamEvent));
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
            : protocolVersion,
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
      if (rev > 0 && rev <= lastAppliedInputRev) return;
      if (rev > lastAppliedInputRev) lastAppliedInputRev = rev;
      const meta: HostInputMeta = {
        rev,
        source:
          typeof msg.source === "string"
            ? (msg.source as HostInputSource)
            : "user",
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      inputListeners.forEach((fn) => fn(msg.value, meta));
      return;
    }

    if (msg.type === "lukit:input-submit") {
      const submitEvent: HostInputSubmitEvent = {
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
      const keyEvent: HostInputKeyEvent = {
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
        featureCode: typeof msg.featureCode === "string" ? msg.featureCode : null,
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
      return;
    }

    if (msg.type === "lukit:settings-changed") {
      const evt: HostSettingsChangedEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : "",
        values:
          msg.values && typeof msg.values === "object"
            ? (msg.values as Record<string, unknown>)
            : {},
      };
      settingsChangedListeners.forEach((fn) => fn(evt));
    }
  };

  const subscriptions = {
    /** 订阅宿主原子进入/重入事件（lukit:enter），默认回放最近一次已缓存的进入快照 */
    onEnter(
      listener: (event: HostEnterEvent) => void,
      opts?: { replayLatest?: boolean }
    ): () => void {
      const unsub = addListener(enterListeners, listener);
      if (opts?.replayLatest !== false && lastEnterEvent !== null) {
        listener(lastEnterEvent);
      }
      return unsub;
    },

    /** 订阅主搜索框透传给插件的实时输入 */
    onInput: (listener: (value: string, meta: HostInputMeta) => void): (() => void) =>
      addListener(inputListeners, listener),

    /** 订阅宿主生命周期可见性变化（lukit:lifecycle） */
    onLifecycle: (listener: (event: HostLifecycleEvent) => void): (() => void) =>
      addListener(lifecycleListeners, listener),

    /** 订阅宿主钉住状态变化（lukit:pinned-changed） */
    onPinnedChange: (listener: (event: HostPinnedChangedEvent) => void): (() => void) =>
      addListener(pinnedListeners, listener),

    /** 订阅系统剪贴板变更推送（需 clipboardHistory.read 权限） */
    onClipboardChange: (listener: (event: HostClipboardChangedEvent) => void): (() => void) =>
      addListener(clipboardChangedListeners, listener),

    /** 订阅宿主主题（dark/light、mica/acrylic、accent）变化 */
    onThemeChange: (listener: (theme: ThemeInfo) => void): (() => void) =>
      addListener(themeListeners, listener),

    /** 订阅宿主通过快捷键或深链下发的页面路由切换事件（lukit:route） */
    onRouteChange: (listener: (event: PluginRouteEvent) => void): (() => void) =>
      addListener(routeListeners, listener),

    /** 订阅外部双击/“打开方式”传入的已授权文件列表（热复用窗口触发；冷启动通过 onEnter params 传入） */
    onOpenFiles: (listener: (event: LukitOpenFilesEvent) => void): (() => void) =>
      subscribeHostOrTauriEvent("lukit://open-files", listener),

    /** 订阅窗口原生文件拖放事件（宿主自动授予拖入文件同级目录作用域并生成 lukitmedia:// URL） */
    onFileDrop: (listener: (event: LukitFileDropEvent) => void): (() => void) =>
      subscribeHostOrTauriEvent("lukit://file-drop", listener),

    /** 订阅 fs.watchDir 目录变更事件 */
    onFsDirChanged: (listener: (event: LukitFsDirChangedEvent) => void): (() => void) =>
      subscribeHostOrTauriEvent("lukit://fs-dir-changed", listener),

    /** 订阅同插件其他独立窗口通过 window.postMessage 发来的点对点消息 */
    onWindowMessage: (listener: (event: PluginWindowMessageEvent) => void): (() => void) =>
      addListener(windowMessageListeners, listener),

    /** 订阅流式长驻 Sidecar 进程推送的 stdout / stderr / exit 事件 */
    onSidecarEvent: (listener: (event: SidecarStreamEvent) => void): (() => void) =>
      addListener(sidecarEventListeners, listener),

    /** 订阅独立窗口位置或尺寸变化事件（用于悬浮窗拖拽后持久化位置） */
    onBoundsChange: (listener: (event: WindowBoundsChangeEvent) => void): (() => void) =>
      addListener(windowBoundsListeners, listener),

    /** 订阅系统全屏应用状态变化事件（全屏游戏/视频/PPT 时自动隐藏悬浮窗） */
    onFullscreenChange: (listener: (event: FullscreenStateInfo) => void): (() => void) =>
      addListener(fullscreenListeners, listener),

    /** 订阅插件在 Lukit 系统托盘中挂载的快捷子菜单点击事件 */
    onTrayMenuClick: (listener: (event: TrayMenuClickEvent) => void): (() => void) =>
      addListener(trayMenuClickListeners, listener),

    /** 订阅显示器拓扑、DPI 或系统主题设置变化事件（用于重算任务栏坐标与深浅色） */
    onDisplayChange: (listener: (event: DisplayChangeEvent) => void): (() => void) =>
      addListener(displayChangeListeners, listener),

    /** 订阅系统休眠/唤醒与电源状态变更事件（唤醒时可重置网速基线避免假峰值） */
    onPowerEvent: (listener: (event: PowerEventInfo) => void): (() => void) =>
      addListener(powerEventListeners, listener),

    /** 订阅宿主设置面板修改插件声明式配置项后推送的实时变更事件（lukit:settings-changed） */
    onSettingsChanged: (listener: (event: HostSettingsChangedEvent) => void): (() => void) =>
      addListener(settingsChangedListeners, listener),

    /** 订阅统一流式输出事件（`http.fetchStream` / `runtime.invokeStream`） */
    onStreamEvent: (listener: (event: LukitStreamEvent) => void): (() => void) =>
      addListener(streamEventListeners, listener),
  };

  return {
    onMessage,
    subscriptions,
    getLastEnterEvent: () => lastEnterEvent,
    getLastAppliedInputRev: () => lastAppliedInputRev,
    onInputSubmit: (listener: (event: HostInputSubmitEvent) => void): (() => void) =>
      addListener(inputSubmitListeners, listener),
    onInputKeyDown: (listener: (event: HostInputKeyEvent) => void): (() => void) =>
      addListener(inputKeyDownListeners, listener),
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
