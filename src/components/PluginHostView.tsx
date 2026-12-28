import React, { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { KeyRound, ShieldCheck, X } from "lucide-react";
import type { ClipboardAttachment, PluginSession } from "../types/search";
import { LUKIT_PROTOCOL_VERSION, type HostInputSource } from "../types/plugin-protocol";

function isForegroundOnlyInvoke(
  action: string,
  payload?: Record<string, unknown>
): boolean {
  if (action === "secrets.requestInput") return true;
  if (action === "window.open") {
    return payload?.silentPrewarm !== true;
  }
  if (action === "window.hide" || action === "window.setPinned") {
    const label = typeof payload?.label === "string" ? payload.label.trim() : "";
    const target = typeof payload?.target === "string" ? payload.target.trim() : "";
    const effectiveTarget = target || (label ? "plugin" : "main");
    return effectiveTarget === "main";
  }
  return false;
}

function extractAttachmentFilePaths(
  attachment?: ClipboardAttachment | null
): string[] {
  if (!attachment) return [];
  if (attachment.kind === "files") {
    return attachment.files
      .map((f) => f.path?.trim())
      .filter((p): p is string => Boolean(p));
  }
  if (attachment.kind === "image" && attachment.filePath?.trim()) {
    return [attachment.filePath.trim()];
  }
  return [];
}

export interface HostInputControlOptions {
  focus?: boolean;
  select?: boolean;
  silent?: boolean;
}

export type HostForwardKey =
  | "ArrowUp"
  | "ArrowDown"
  | "Tab"
  | "PageUp"
  | "PageDown";

export const ALLOWED_HOST_FORWARD_KEYS: readonly HostForwardKey[] = [
  "ArrowUp",
  "ArrowDown",
  "Tab",
  "PageUp",
  "PageDown",
] as const;

export interface HostInputModifiers {
  ctrl: boolean;
  meta: boolean;
  shift: boolean;
  alt: boolean;
}

export interface HostInputSubmitPayload {
  value: string;
  modifiers: HostInputModifiers;
  seq: number;
  flushInput?: boolean;
}

export interface HostInputKeyDownPayload {
  key: HostForwardKey;
  code: string;
  value: string;
  modifiers: HostInputModifiers;
  repeat: boolean;
}

export interface PluginHostViewHandle {
  dispatchInputSubmit: (payload: HostInputSubmitPayload) => void;
  dispatchInputKeyDown: (payload: HostInputKeyDownPayload) => void;
}

export interface HostInputConfigPatch {
  /** 宿主推送输入前的防抖时长（毫秒，0 表示实时无防抖，null 恢复默认） */
  debounceMs?: number | null;
  /** 是否在输入法拼音组合过程中提前推送中间态（null 恢复默认 false） */
  emitDuringComposition?: boolean | null;
  /** 额外向插件转发的顶部搜索框按键白名单（null 恢复默认 []） */
  forwardKeys?: HostForwardKey[] | null;
}

interface PluginHostViewProps {
  session: PluginSession;
  pluginInput: string;
  resolvedTheme: "dark" | "light";
  material: "mica" | "acrylic";
  active?: boolean;
  mainWindowVisible?: boolean;
  onBack: () => void;
  onNotify: (message: string, ms?: number) => boolean | void;
  onSetInput?: (value: string, options?: HostInputControlOptions) => void;
  onFocusInput?: (select?: boolean) => void;
  onBlurInput?: () => void;
  onSetInputPlaceholder?: (placeholder: string | null) => void;
  onConfigureInput?: (patch: HostInputConfigPatch) => void;
  onResizeHeight?: (
    height: number | null,
    mode?: "content" | "window"
  ) => void;
}

interface PluginInvokeMessage {
  type: "lukit:invoke";
  reqId: number;
  action: string;
  payload?: Record<string, unknown>;
}

interface PluginEscapeMessage {
  type: "lukit:escape";
}

interface PluginInputControlMessage {
  protocolVersion?: number;
  type: "lukit:input-control";
  action?:
    | "set"
    | "clear"
    | "focus"
    | "blur"
    | "set-placeholder"
    | "configure"
    | string;
  value?: unknown;
  placeholder?: unknown;
  baseRev?: number;
  clientOpId?: number;
  focus?: boolean;
  select?: boolean;
  silent?: boolean;
  debounceMs?: unknown;
  emitDuringComposition?: unknown;
  forwardKeys?: unknown;
}

interface PluginResizeMessage {
  type: "lukit:resize";
  height?: unknown;
  reset?: boolean;
  mode?: "content" | "window" | string;
}

interface ClipboardChangedEvent {
  id?: string;
  kind?: string;
  updatedAt?: number;
}

interface PendingSecretPrompt {
  reqId: number;
  key: string;
  label: string;
  description: string;
  placeholder: string;
}

/** 按插件 manifest 声明权限动态映射 iframe Permissions-Policy（最小权限原则） */
function buildPluginIframeAllowPolicy(permissions: string[] | undefined): string | undefined {
  if (!permissions || permissions.length === 0) return undefined;
  const policies: string[] = [];
  if (permissions.includes("clipboard.read")) policies.push("clipboard-read");
  if (permissions.includes("clipboard.write")) policies.push("clipboard-write");
  return policies.length > 0 ? policies.join("; ") : undefined;
}

export const PluginHostView = forwardRef<
  PluginHostViewHandle,
  PluginHostViewProps
>(function PluginHostView(
  {
    session,
    pluginInput,
    resolvedTheme,
    material,
    active = true,
    mainWindowVisible = true,
    onBack,
    onNotify,
    onSetInput,
    onFocusInput,
    onBlurInput,
    onSetInputPlaceholder,
    onConfigureInput,
    onResizeHeight,
  },
  ref
) {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const loadedRef = useRef(false);
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const lastEmittedFeatureKeyRef = useRef<string | null>(null);
  const lastEmittedRouteSeqRef = useRef<number>(0);
  const inputRevRef = useRef<number>(0);
  const lastHostInputRevRef = useRef<number>(0);
  const lastEmittedInputRef = useRef<{ value: string; rev: number } | null>(null);
  const activeRef = useRef(active);
  activeRef.current = active;
  const pluginInputRef = useRef(pluginInput);
  pluginInputRef.current = pluginInput;
  const effectiveVisible = active && mainWindowVisible;
  const effectiveVisibleRef = useRef(effectiveVisible);
  effectiveVisibleRef.current = effectiveVisible;
  const lastEmittedVisibleRef = useRef<boolean | null>(null);
  const prevActiveRef = useRef(active);
  const pinnedRef = useRef(false);
  const attachmentScopeSyncRef = useRef<Promise<void>>(Promise.resolve());
  const [secretPrompt, setSecretPrompt] = useState<PendingSecretPrompt | null>(
    null
  );
  const [secretDraft, setSecretDraft] = useState("");
  const [savingSecret, setSavingSecret] = useState(false);

  const getThemeInfo = () => {
    const accent =
      getComputedStyle(document.documentElement)
        .getPropertyValue("--accent")
        .trim() || (resolvedTheme === "dark" ? "#68c6f8" : "#0b66c3");
    return {
      theme: resolvedTheme,
      resolvedTheme,
      material,
      accent,
    };
  };

  const getHostContext = () => {
    const cur = sessionRef.current;
    return {
      standalone: false as const,
      pluginId: cur.pluginId,
      featureCode: cur.featureCode || null,
      name: cur.name,
      version: cur.version,
      route: cur.route ?? null,
      params: cur.routeParams ?? null,
      mode: "embedded" as const,
    };
  };

  const postToSandbox = (payload: Record<string, unknown>) => {
    iframeRef.current?.contentWindow?.postMessage(
      { protocolVersion: LUKIT_PROTOCOL_VERSION, ...payload },
      "*"
    );
  };

  const emitInput = (value: string, source: HostInputSource) => {
    const cur = sessionRef.current;
    const rev = ++inputRevRef.current;
    lastHostInputRevRef.current = rev;
    lastEmittedInputRef.current = { value, rev };
    postToSandbox({
      type: "lukit:input",
      value,
      rev,
      source,
      enterSeq: cur.enterSeq ?? 0,
      featureCode: cur.featureCode,
      pluginId: cur.pluginId,
    });
  };

  const emitEnterSnapshot = (initialInput: string) => {
    const cur = sessionRef.current;
    const enterSeq = cur.enterSeq ?? 0;
    const featureKey = `${cur.featureCode}::${enterSeq}`;
    lastEmittedFeatureKeyRef.current = featureKey;
    lastEmittedRouteSeqRef.current = cur.routeSeq ?? 0;
    const rev = ++inputRevRef.current;
    lastHostInputRevRef.current = rev;
    const source: HostInputSource = cur.attachment && initialInput ? "attachment-seed" : "enter";
    lastEmittedInputRef.current = { value: initialInput, rev };
    const vis = effectiveVisibleRef.current;
    lastEmittedVisibleRef.current = vis;
    postToSandbox({
      type: "lukit:enter",
      enterSeq,
      pluginId: cur.pluginId,
      featureCode: cur.featureCode,
      name: cur.name,
      version: cur.version,
      route: cur.route ?? null,
      params: cur.routeParams ?? null,
      attachment: cur.attachment ?? null,
      attachmentSeq: cur.attachmentSeq ?? null,
      input: {
        value: initialInput,
        rev,
        source,
      },
      theme: getThemeInfo(),
      visible: vis,
      pinned: pinnedRef.current,
      standalone: false as const,
    });
  };

  useImperativeHandle(
    ref,
    () => ({
      dispatchInputSubmit: ({ value, modifiers, seq, flushInput }) => {
        if (!loadedRef.current || !activeRef.current) return;
        const cur = sessionRef.current;
        if (flushInput) {
          emitInput(value, "submit-flush");
        }
        postToSandbox({
          type: "lukit:input-submit",
          value,
          seq,
          inputRev: inputRevRef.current,
          enterSeq: cur.enterSeq ?? 0,
          modifiers,
          featureCode: cur.featureCode,
          pluginId: cur.pluginId,
          timestamp: Date.now(),
        });
      },
      dispatchInputKeyDown: ({ key, code, value, modifiers, repeat }) => {
        if (!loadedRef.current || !activeRef.current) return;
        const cur = sessionRef.current;
        postToSandbox({
          type: "lukit:input-keydown",
          key,
          code,
          value,
          inputRev: inputRevRef.current,
          enterSeq: cur.enterSeq ?? 0,
          modifiers,
          repeat,
          featureCode: cur.featureCode,
          pluginId: cur.pluginId,
          timestamp: Date.now(),
        });
      },
    }),
    []
  );

  const handleCancelSecret = () => {
    if (!secretPrompt) return;
    postToSandbox({
      type: "lukit:response",
      reqId: secretPrompt.reqId,
      ok: true,
      data: { saved: false, canceled: true },
    });
    setSecretPrompt(null);
    setSecretDraft("");
  };

  const handleSaveSecret = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!secretPrompt || !secretDraft.trim() || savingSecret) return;
    setSavingSecret(true);
    try {
      const meta = await invoke<Record<string, unknown>>(
        "set_plugin_secret_from_host",
        {
          pluginId: session.pluginId,
          key: secretPrompt.key,
          label: secretPrompt.label,
          plaintext: secretDraft.trim(),
        }
      );
      postToSandbox({
        type: "lukit:response",
        reqId: secretPrompt.reqId,
        ok: true,
        data: { saved: true, canceled: false, ...meta },
      });
      onNotify(`已通过宿主安全加密托管「${secretPrompt.label}」`);
      setSecretPrompt(null);
      setSecretDraft("");
    } catch (err) {
      onNotify(`保存凭证失败：${String(err)}`);
    } finally {
      setSavingSecret(false);
    }
  };

  useEffect(() => {
    const handleMessage = async (event: MessageEvent) => {
      if (event.source !== iframeRef.current?.contentWindow) return;
      const data = event.data as
        | PluginInvokeMessage
        | PluginEscapeMessage
        | PluginInputControlMessage
        | PluginResizeMessage
        | null;
      if (!data || typeof data !== "object") return;

      if (data.type === "lukit:escape") {
        if (activeRef.current) onBack();
        return;
      }

      if (data.type === "lukit:input-control") {
        if (!activeRef.current) return;
        if (data.action === "set" || data.action === "clear") {
          if (!onSetInput) return;
          const nextVal =
            data.action === "clear"
              ? ""
              : typeof data.value === "string"
              ? data.value.slice(0, 100_000)
              : data.value == null
              ? ""
              : String(data.value).slice(0, 100_000);
          if (data.silent) {
            if (
              typeof data.baseRev === "number" &&
              data.baseRev > 0 &&
              data.baseRev < lastHostInputRevRef.current
            ) {
              return;
            }
            const nextRev = ++inputRevRef.current;
            lastEmittedInputRef.current = { value: nextVal, rev: nextRev };
          }
          onSetInput(nextVal, {
            focus: Boolean(data.focus),
            select: Boolean(data.select),
            silent: Boolean(data.silent),
          });
          return;
        }
        if (data.action === "focus") {
          onFocusInput?.(Boolean(data.select));
          return;
        }
        if (data.action === "blur") {
          onBlurInput?.();
          return;
        }
        if (data.action === "set-placeholder") {
          const ph =
            typeof data.placeholder === "string"
              ? data.placeholder.trim().slice(0, 120) || null
              : null;
          onSetInputPlaceholder?.(ph);
          return;
        }
        if (data.action === "configure") {
          const patch: HostInputConfigPatch = {};
          if (data.debounceMs === null) {
            patch.debounceMs = null;
          } else if (
            typeof data.debounceMs === "number" &&
            Number.isFinite(data.debounceMs)
          ) {
            patch.debounceMs = Math.max(
              0,
              Math.min(2000, Math.round(data.debounceMs))
            );
          }
          if (data.emitDuringComposition === null) {
            patch.emitDuringComposition = null;
          } else if (typeof data.emitDuringComposition === "boolean") {
            patch.emitDuringComposition = data.emitDuringComposition;
          }
          if (data.forwardKeys === null) {
            patch.forwardKeys = null;
          } else if (Array.isArray(data.forwardKeys)) {
            const allowed = new Set<string>(ALLOWED_HOST_FORWARD_KEYS);
            const deduped: HostForwardKey[] = [];
            for (const item of data.forwardKeys) {
              if (
                typeof item === "string" &&
                allowed.has(item) &&
                !deduped.includes(item as HostForwardKey)
              ) {
                deduped.push(item as HostForwardKey);
              }
            }
            patch.forwardKeys = deduped;
          }
          if (
            patch.debounceMs !== undefined ||
            patch.emitDuringComposition !== undefined ||
            patch.forwardKeys !== undefined
          ) {
            onConfigureInput?.(patch);
          }
          return;
        }
        return;
      }

      if (data.type === "lukit:resize") {
        if (!activeRef.current || !onResizeHeight) return;
        if (
          data.reset === true ||
          data.height === null ||
          data.height === "default"
        ) {
          onResizeHeight(null);
          return;
        }
        if (typeof data.height === "number" && Number.isFinite(data.height)) {
          const resizeMode = data.mode === "window" ? "window" : "content";
          onResizeHeight(data.height, resizeMode);
        }
        return;
      }

      if (data.type === "lukit:invoke") {
        // 后台保活中的非激活插件禁止抢占前台窗口（打开独立窗、隐藏/钉住主窗、弹窗采集凭证）
        if (!activeRef.current && isForegroundOnlyInvoke(data.action, data.payload)) {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: false,
            error: `Action '${data.action}' is blocked while plugin '${session.pluginId}' is inactive`,
          });
          return;
        }

        // 宿主前端直接处理的轻量 UI 能力（ui.notify / notification.send 统一交由 Rust 网关对接操作系统原生通知）
        if (data.action === "theme.get") {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: getThemeInfo(),
          });
          return;
        }

        if (data.action === "context.get") {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: getHostContext(),
          });
          return;
        }

        // 参考 DBX 凭证边界：由宿主原生界面直接采集并加密存储凭证，插件无法接触明文
        if (data.action === "secrets.requestInput") {
          const canManage =
            session.permissions.includes("secrets.manage") ||
            session.permissions.includes("secrets.use");
          if (!canManage) {
            postToSandbox({
              type: "lukit:response",
              reqId: data.reqId,
              ok: false,
              error: `Permission denied: plugin '${session.pluginId}' lacks 'secrets.manage'`,
            });
            return;
          }
          const key =
            typeof data.payload?.key === "string"
              ? data.payload.key.trim()
              : "";
          if (!key) {
            postToSandbox({
              type: "lukit:response",
              reqId: data.reqId,
              ok: false,
              error: "secrets.requestInput 缺少参数 key",
            });
            return;
          }
          setSecretDraft("");
          setSecretPrompt({
            reqId: data.reqId,
            key,
            label:
              typeof data.payload?.label === "string" &&
              data.payload.label.trim()
                ? data.payload.label.trim()
                : key,
            description:
              typeof data.payload?.description === "string"
                ? data.payload.description.trim()
                : "该凭证将由 Lukit 宿主使用 AES-256-GCM 隔离加密托管，仅存本地且不向插件暴露明文。",
            placeholder:
              typeof data.payload?.placeholder === "string"
                ? data.payload.placeholder
                : "输入 API Key、Token 或密码...",
          });
          return;
        }

        try {
          if (data.action.startsWith("attachment.")) {
            await attachmentScopeSyncRef.current;
          }
          const result = await invoke<unknown>("plugin_invoke", {
            pluginId: session.pluginId,
            action: data.action,
            payload: data.payload ?? {},
          });
          if (data.action === "window.setPinned") {
            pinnedRef.current = Boolean(data.payload?.pinned);
          }
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: true,
            data: result,
          });
        } catch (err) {
          postToSandbox({
            type: "lukit:response",
            reqId: data.reqId,
            ok: false,
            error: String(err),
          });
        }
      }
    };

    window.addEventListener("message", handleMessage);
    return () => window.removeEventListener("message", handleMessage);
  }, [
    session.pluginId,
    session.permissions,
    active,
    onBack,
    onNotify,
    onSetInput,
    onFocusInput,
    onBlurInput,
    onSetInputPlaceholder,
    onConfigureInput,
    onResizeHeight,
    resolvedTheme,
    material,
  ]);

  // 同步当前会话附件路径白名单到 Rust 网关（仅主窗口可授权，退出插件时自动清空）
  useEffect(() => {
    const pluginId = session.pluginId;
    const paths = active ? extractAttachmentFilePaths(session.attachment) : [];
    const task = invoke<void>("sync_plugin_attachment_scope", {
      pluginId,
      paths,
    }).catch((err) => {
      console.warn("[lukit] sync_plugin_attachment_scope failed:", err);
    });
    attachmentScopeSyncRef.current = task;

    return () => {
      if (active && paths.length > 0) {
        invoke<void>("sync_plugin_attachment_scope", {
          pluginId,
          paths: [],
        }).catch(() => {});
      }
    };
  }, [session.pluginId, session.attachment, session.attachmentSeq, active]);

  // 缓存复用重入：走与 onLoad 完全相同的原子 lukit:enter 快照路径
  useEffect(() => {
    if (!loadedRef.current || !active) return;
    const featureKey = `${session.featureCode}::${session.enterSeq ?? 0}`;
    if (lastEmittedFeatureKeyRef.current === featureKey) return;
    emitEnterSnapshot(pluginInputRef.current);
  }, [session.featureCode, session.enterSeq, active]);

  useEffect(() => {
    if (
      !loadedRef.current ||
      !active ||
      !session.routeSeq ||
      lastEmittedRouteSeqRef.current === session.routeSeq
    ) {
      return;
    }
    lastEmittedRouteSeqRef.current = session.routeSeq;
    postToSandbox({
      type: "lukit:route",
      route: session.route ?? null,
      params: session.routeParams ?? null,
      enterSeq: sessionRef.current.enterSeq ?? 0,
      featureCode: sessionRef.current.featureCode,
      pluginId: sessionRef.current.pluginId,
    });
  }, [session.routeSeq, session.route, session.routeParams, active]);

  useEffect(() => {
    if (!loadedRef.current || !active) return;
    const last = lastEmittedInputRef.current;
    if (last && last.value === pluginInput) {
      return;
    }
    emitInput(pluginInput, "user");
  }, [pluginInput, active]);

  // 统一生命周期推送（shown/hidden）及退出插件时同步重置钉住状态
  useEffect(() => {
    const wasActive = prevActiveRef.current;
    prevActiveRef.current = active;

    if (!loadedRef.current) return;

    if (wasActive && !active) {
      pinnedRef.current = false;
      postToSandbox({
        type: "lukit:pinned-changed",
        pinned: false,
        enterSeq: sessionRef.current.enterSeq ?? 0,
        pluginId: sessionRef.current.pluginId,
      });
    }

    const vis = active && mainWindowVisible;
    if (lastEmittedVisibleRef.current === vis) return;
    lastEmittedVisibleRef.current = vis;

    const reason = vis
      ? !wasActive
        ? "activate"
        : "window-shown"
      : !active
      ? "deactivate"
      : "window-hidden";

    postToSandbox({
      type: "lukit:lifecycle",
      state: vis ? "shown" : "hidden",
      reason,
      pinned: pinnedRef.current,
      enterSeq: sessionRef.current.enterSeq ?? 0,
      featureCode: sessionRef.current.featureCode,
      pluginId: sessionRef.current.pluginId,
    });
  }, [active, mainWindowVisible]);

  // 按权限订阅系统剪贴板变更推送，仅在插件已授权且当前可见时实时下发
  const canReadClipboardHistory = session.permissions.includes(
    "clipboardHistory.read"
  );
  useEffect(() => {
    if (!canReadClipboardHistory) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;

    listen<ClipboardChangedEvent>("lukit://clipboard-changed", (event) => {
      if (!loadedRef.current || !effectiveVisibleRef.current) return;
      const payload = event.payload ?? {};
      postToSandbox({
        type: "lukit:clipboard-changed",
        id: payload.id ?? null,
        kind: payload.kind ?? null,
        updatedAt: payload.updatedAt ?? Date.now(),
      });
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [canReadClipboardHistory]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    listen<{
      pluginId?: string;
      sessionId?: string;
      event?: string;
      data?: string;
      json?: unknown;
      code?: number | null;
      attempt?: number;
      delayMs?: number;
      pid?: number;
      restartCount?: number;
      circuitBroken?: boolean;
    }>("lukit://sidecar-event", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      if (payload.pluginId && payload.pluginId !== session.pluginId) return;
      postToSandbox({
        type: "lukit:sidecar-event",
        pluginId: payload.pluginId ?? session.pluginId,
        sessionId: payload.sessionId ?? "",
        event: payload.event ?? "stdout",
        data: payload.data,
        json: payload.json,
        code: payload.code ?? null,
        attempt: payload.attempt,
        delayMs: payload.delayMs,
        pid: payload.pid,
        restartCount: payload.restartCount,
        circuitBroken: payload.circuitBroken,
      });
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlisten = fn;
      }
    });

    let unlistenTray: (() => void) | null = null;
    let unlistenFullscreen: (() => void) | null = null;

    listen<{ pluginId?: string; itemId?: string }>("lukit://tray-menu-click", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      if (payload.pluginId && payload.pluginId !== session.pluginId) return;
      postToSandbox({
        type: "lukit:tray-menu-click",
        pluginId: payload.pluginId ?? session.pluginId,
        itemId: payload.itemId ?? "",
      });
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenTray = fn;
      }
    });

    listen<{ fullscreen?: boolean; state?: string; supported?: boolean }>(
      "lukit://fullscreen-changed",
      (event) => {
        if (!loadedRef.current) return;
        const payload = event.payload ?? {};
        postToSandbox({
          type: "lukit:fullscreen-changed",
          fullscreen: Boolean(payload.fullscreen),
          state: payload.state ?? "unknown",
          supported: Boolean(payload.supported),
        });
      }
    ).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenFullscreen = fn;
      }
    });

    let unlistenDisplay: (() => void) | null = null;
    let unlistenPower: (() => void) | null = null;

    listen<{ reason?: string }>("lukit://display-changed", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      postToSandbox({
        type: "lukit:display-changed",
        reason: payload.reason ?? "display-change",
      });
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenDisplay = fn;
      }
    });

    listen<{ event?: string }>("lukit://power-event", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      postToSandbox({
        type: "lukit:power-event",
        event: payload.event ?? "resume",
      });
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenPower = fn;
      }
    });

    return () => {
      disposed = true;
      unlisten?.();
      unlistenTray?.();
      unlistenFullscreen?.();
      unlistenDisplay?.();
      unlistenPower?.();
    };
  }, [session.pluginId]);

  useEffect(() => {
    if (!loadedRef.current) return;
    postToSandbox({ type: "lukit:theme", ...getThemeInfo() });
  }, [resolvedTheme, material]);

  return (
    <div className="plugin-host">
      {secretPrompt && (
        <div className="host-secret-overlay" role="dialog" aria-modal="true">
          <form className="fluent-card host-secret-card" onSubmit={handleSaveSecret}>
            <div className="host-secret-head">
              <div className="host-secret-title">
                <KeyRound size={15} />
                <span>安全凭证 · {secretPrompt.label}</span>
              </div>
              <button
                type="button"
                className="host-secret-close"
                onClick={handleCancelSecret}
                aria-label="取消"
              >
                <X size={14} />
              </button>
            </div>
            <div className="host-secret-desc">{secretPrompt.description}</div>
            <input
              type="password"
              autoFocus
              className="fluent-input"
              placeholder={secretPrompt.placeholder}
              value={secretDraft}
              onChange={(e) => setSecretDraft(e.target.value)}
            />
            <div className="host-secret-footer">
              <span className="host-secret-badge">
                <ShieldCheck size={12} />
                <span>仅以 {"{{secret:" + secretPrompt.key + "}}"} 占位符提供给插件</span>
              </span>
              <div className="host-secret-actions">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleCancelSecret}
                >
                  取消
                </button>
                <button
                  type="submit"
                  className="fluent-btn primary"
                  disabled={!secretDraft.trim() || savingSecret}
                >
                  {savingSecret ? "保存中..." : "加密保存"}
                </button>
              </div>
            </div>
          </form>
        </div>
      )}

      <iframe
        ref={iframeRef}
        className="plugin-sandbox-frame"
        title={session.name}
        src={session.entryUrl}
        sandbox="allow-scripts allow-forms allow-same-origin allow-downloads"
        allow={buildPluginIframeAllowPolicy(session.permissions)}
        onLoad={() => {
          loadedRef.current = true;
          if (activeRef.current) {
            emitEnterSnapshot(pluginInputRef.current);
          } else {
            lastEmittedVisibleRef.current = false;
          }
        }}
      />
    </div>
  );
});
