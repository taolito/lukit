import type {
  CaptureRegion,
  ConfigureHostInputOptions,
  HostHandoffOptions,
  HostInputKeyEvent,
  HostInputMeta,
  HostInputSubmitEvent,
  HttpFetchOptions,
  HttpFetchStreamOptions,
  ImageTransferOptions,
  LukitStreamEvent,
  NotificationSendOptions,
  ObserveAutoHeightOptions,
  OpenFileDialogOptions,
  OpenPluginWindowOptions,
  PickSavePathOptions,
  PluginContextMenuItem,
  PluginInlineIndexItem,
  PngCompression,
  RuntimeInvokeOptions,
  RuntimeInvokeStreamOptions,
  SaveFileDialogOptions,
  SelectionReadOptions,
  SetHitTestRectsOptions,
  SetHostHeightOptions,
  SetHostInputOptions,
  SidecarSpawnOptions,
  WindowHitTestRect,
  WriteSaveTargetOptions,
} from "../types/index";
import {
  getStandaloneBridge,
  type LukitInvokeFn,
  type PostToHostFn,
} from "./standalone.js";
import { createStreamHandle } from "./streams.js";

export interface CoreNamespacesDeps {
  invoke: LukitInvokeFn;
  postToHost: PostToHostFn;
  getLastAppliedInputRev: () => number;
  onInput: (listener: (value: string, meta: HostInputMeta) => void) => () => void;
  onInputSubmit: (
    listener: (event: HostInputSubmitEvent) => void
  ) => () => void;
  onInputKeyDown: (listener: (event: HostInputKeyEvent) => void) => () => void;
  onStreamEvent: (listener: (event: LukitStreamEvent) => void) => () => void;
}

export function createCoreNamespaces(deps: CoreNamespacesDeps) {
  const {
    invoke,
    postToHost,
    getLastAppliedInputRev,
    onInput,
    onInputSubmit,
    onInputKeyDown,
    onStreamEvent,
  } = deps;
  let clientOpSeq = 1;

  return {
    /** 双向控制 Lukit 宿主顶部输入框（独立窗口模式下自动安全静默跳过） */
    input: {
      /** 设置宿主顶部输入框内容（传 "" 等价于清空） */
      set(value: string, options?: SetHostInputOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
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
      clear(options?: Omit<SetHostInputOptions, "select">): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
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
      onChange(
        listener: (value: string, meta: HostInputMeta) => void
      ): () => void {
        return onInput(listener);
      },
      /** 订阅宿主顶部输入框按下 Enter（含修饰键）的提交事件 */
      onSubmit(listener: (event: HostInputSubmitEvent) => void): () => void {
        return onInputSubmit(listener);
      },
      /** 订阅宿主顶部输入框按需转发的按键事件（需通过 configure({ forwardKeys }) 声明） */
      onKeyDown(listener: (event: HostInputKeyEvent) => void): () => void {
        return onInputKeyDown(listener);
      },
    },

    selection: {
      /** 读取当前前台应用所选中的文本（需声明 `selection.read` 权限） */
      read: (opts?: SelectionReadOptions) => invoke("selection.read", opts),
    },

    clipboard: {
      read: () => invoke("clipboard.read"),
      write: (text: string) => invoke("clipboard.write", { text }),
      readImage: (opts?: ImageTransferOptions) =>
        invoke("clipboard.readImage", opts),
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
      openFile: (opts?: OpenFileDialogOptions) =>
        invoke("dialog.openFile", opts),
      saveFile: (opts: SaveFileDialogOptions) =>
        invoke("dialog.saveFile", opts),
      /** 立即弹出系统保存路径选择框并返回插件隔离的 saveToken（不阻塞前端异步编码） */
      pickSavePath: (opts?: PickSavePathOptions) =>
        invoke("dialog.pickSavePath", opts),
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
      openWith: (filePath: string) => invoke("shell.openWith", { filePath }),
      exec: (
        command: string,
        args?: string[],
        options?: { cwd?: string; timeoutMs?: number }
      ) => invoke("shell.exec", { command, args, ...options }),
    },

    http: {
      fetch: (opts: HttpFetchOptions) => invoke("http.fetch", opts),
      /** 流式 HTTP 请求（支持 SSE / NDJSON / UTF-8 文本 / Base64 与 AbortSignal，返回 AsyncIterable 句柄） */
      fetchStream: (opts: HttpFetchStreamOptions) => {
        const { signal, ...rest } = opts;
        return createStreamHandle(
          invoke("http.fetchStream", rest),
          invoke,
          onStreamEvent,
          signal
        );
      },
    },

    stream: {
      cancel: (streamId: string) => invoke("stream.cancel", { streamId }),
    },

    /** 0-WebView 搜索行内预览本地索引（需声明 `search.inline` 权限） */
    search: {
      setInlineItems: (items: PluginInlineIndexItem[]) =>
        invoke("search.setInlineItems", { items }),
      clearInlineItems: () => invoke("search.clearInlineItems", {}),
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
      prewarm: (opts?: OpenPluginWindowOptions) =>
        invoke("window.prewarm", opts),
      close: (label?: string) =>
        invoke("window.close", label ? { label } : {}),
      setFullscreen: (fullscreen: boolean, label?: string) =>
        invoke(
          "window.setFullscreen",
          label ? { fullscreen, label } : { fullscreen }
        ),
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
      getBounds: (label?: string) =>
        invoke("window.getBounds", label ? { label } : {}),
      setIgnoreCursorEvents: (ignore: boolean, label?: string) =>
        invoke(
          "window.setIgnoreCursorEvents",
          label ? { ignore, label } : { ignore }
        ),
      setHitTestRects: (
        rects: WindowHitTestRect[] | null,
        options?: SetHitTestRectsOptions | string
      ) => {
        if (typeof options === "string") {
          return invoke("window.setHitTestRects", { rects, label: options });
        }
        return invoke("window.setHitTestRects", {
          rects,
          ...(options?.label ? { label: options.label } : {}),
          ...(options?.coordinateSpace
            ? { coordinateSpace: options.coordinateSpace }
            : {}),
        });
      },
      startDragging: (label?: string) =>
        invoke("window.startDragging", label ? { label } : {}),
      setAlwaysOnTop: (
        alwaysOnTop: boolean,
        labelOrOpts?: string | { label?: string; aboveTaskbar?: boolean }
      ) => {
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
      showContextMenu: (
        items: PluginContextMenuItem[],
        opts?: { label?: string; x?: number; y?: number }
      ) => invoke("window.showContextMenu", { items, ...(opts ?? {}) }),
      setExcludeFromCapture: (exclude: boolean, label?: string) =>
        invoke(
          "window.setExcludeFromCapture",
          label ? { exclude, label } : { exclude }
        ),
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
      setPinned: (
        pinned: boolean,
        opts?: string | { label?: string; target?: "main" | "plugin" }
      ) =>
        invoke(
          "window.setPinned",
          typeof opts === "string"
            ? { pinned, label: opts, target: "plugin" }
            : { pinned, ...(opts ?? {}) }
        ),
      getPinned: (
        opts?: string | { label?: string; target?: "main" | "plugin" }
      ) =>
        invoke(
          "window.getPinned",
          typeof opts === "string"
            ? { label: opts, target: "plugin" }
            : opts ?? {}
        ),
      setLayout: (layout: OpenPluginWindowOptions & { featureCode?: string }) =>
        invoke("window.setLayout", layout),
      getLayout: (featureCode?: string) =>
        invoke("window.getLayout", featureCode ? { featureCode } : {}),
      openMain: (opts?: {
        featureCode?: string;
        route?: string;
        params?: unknown;
        closeSelf?: boolean;
        label?: string;
      }) => invoke("window.openMain", opts ?? {}),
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
          typeof options?.padding === "number" &&
          Number.isFinite(options.padding)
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

    /** 宿主能力探测与跨插件动作接力（零额外权限） */
    host: {
      getCapabilities: () => invoke("host.getCapabilities"),
      handoff: (opts: HostHandoffOptions) => invoke("host.handoff", opts),
    },

    /** 通用本地 AI / 二进制运行时状态查询与按需调用（OCR / TTS / STT / LLM / Embedding / ASR） */
    runtime: {
      listCapabilities: () => invoke("runtime.listCapabilities"),
      getStatus: (capability: string) =>
        invoke("runtime.getStatus", { capability }),
      invoke: <T = unknown>(opts: RuntimeInvokeOptions) =>
        invoke("runtime.invoke", opts) as Promise<T>,
      /** 流式调用本地共享运行时（支持进度/增量分块与 AbortSignal） */
      invokeStream: (opts: RuntimeInvokeStreamOptions) => {
        const { signal, ...rest } = opts;
        return createStreamHandle(
          invoke("runtime.invokeStream", rest),
          invoke,
          onStreamEvent,
          signal
        );
      },
    },

    sidecar: {
      invoke: <T = unknown>(method: string, params?: Record<string, unknown>) =>
        invoke("sidecar.invoke", { method, params }) as Promise<T>,
      spawn: (opts?: SidecarSpawnOptions) => invoke("sidecar.spawn", opts ?? {}),
      ensure: (opts?: SidecarSpawnOptions) =>
        invoke("sidecar.ensure", opts ?? {}),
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
  };
}
