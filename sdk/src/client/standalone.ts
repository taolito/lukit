import type {
  HostEnterEvent,
  LukitAction,
  LukitPluginPermissionMap,
  PluginWindowMode,
  StandaloneWindowContext,
} from "../types/index";

export interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (reason?: unknown) => void;
  timer?: ReturnType<typeof setTimeout>;
}

export type PostToHostFn = (payload: Record<string, unknown>) => void;

export type LukitInvokeFn = <K extends LukitAction>(
  action: K,
  payload?: LukitPluginPermissionMap[K]["args"],
  timeoutMs?: number
) => Promise<LukitPluginPermissionMap[K]["result"]>;

export type StandaloneHostWindow = Window & {
  __LUKIT_STANDALONE__?: {
    pluginId?: string;
    featureCode?: string;
    label?: string;
    mode?: PluginWindowMode;
    reusable?: boolean;
    params?: unknown;
  };
  __lukitNativeInvoke?: (action: string, payload: unknown) => Promise<unknown>;
};

export function getStandaloneBridge(): StandaloneHostWindow | null {
  if (typeof window === "undefined") return null;
  const w = window as StandaloneHostWindow;
  return typeof w.__lukitNativeInvoke === "function" ? w : null;
}

export function createPostToHost(protocolVersion: number): PostToHostFn {
  return (payload: Record<string, unknown>) => {
    window.parent.postMessage(
      { protocolVersion, ...payload },
      "*"
    );
  };
}

export function getStandaloneWindowContext(
  lastEnterEvent: HostEnterEvent | null
): StandaloneWindowContext {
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
}

export function sendEscapeToHost(postToHost: PostToHostFn): void {
  const bridge = getStandaloneBridge();
  if (bridge?.__lukitNativeInvoke) {
    const label = bridge.__LUKIT_STANDALONE__?.label;
    if (bridge.__LUKIT_STANDALONE__?.reusable) {
      bridge
        .__lukitNativeInvoke("window.hide", { label, target: "plugin" })
        .catch(() => {});
    } else {
      bridge.__lukitNativeInvoke("window.close", { label }).catch(() => {});
    }
    return;
  }
  postToHost({ type: "lukit:escape" });
}

export function createInvokeTransport(options: {
  defaultTimeoutMs: number;
  postToHost: PostToHostFn;
}) {
  const { defaultTimeoutMs, postToHost } = options;
  let seq = 1;
  const pending = new Map<number, PendingCall>();

  const invoke: LukitInvokeFn = <K extends LukitAction>(
    action: K,
    payload?: LukitPluginPermissionMap[K]["args"],
    timeoutMs?: number
  ): Promise<LukitPluginPermissionMap[K]["result"]> => {
    const bridge = getStandaloneBridge();
    if (bridge?.__lukitNativeInvoke) {
      return bridge.__lukitNativeInvoke(
        action,
        payload ?? {}
      ) as Promise<LukitPluginPermissionMap[K]["result"]>;
    }
    return new Promise((resolve, reject) => {
      const reqId = seq++;
      // 交互式弹窗/菜单（文件/目录选择、凭证录入、右键菜单、交互截图）默认不强制超时
      const isInteractive =
        action === "dialog.openFile" ||
        action === "dialog.saveFile" ||
        action === "dialog.pickSavePath" ||
        action === "fs.pickDirectory" ||
        action === "window.showContextMenu" ||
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
          reject(
            new Error(`Lukit invoke timeout (${effectiveTimeout}ms): ${action}`)
          );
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

  const handleResponse = (msg: Record<string, unknown>): void => {
    if (typeof msg.reqId !== "number") return;
    const entry = pending.get(msg.reqId);
    if (!entry) return;
    pending.delete(msg.reqId);
    if (entry.timer) clearTimeout(entry.timer);
    if (msg.ok) {
      entry.resolve(msg.data);
    } else {
      entry.reject(new Error(String(msg.error ?? "Lukit host call failed")));
    }
  };

  const rejectAllPending = (reason: string): void => {
    pending.forEach((entry) => {
      if (entry.timer) clearTimeout(entry.timer);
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
