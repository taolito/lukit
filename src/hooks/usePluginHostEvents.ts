import { useEffect, type MutableRefObject } from "react";
import { listen } from "@tauri-apps/api/event";

interface ClipboardChangedEvent {
  id?: string;
  kind?: string;
  updatedAt?: number;
}

interface UsePluginHostEventsParams {
  pluginId: string;
  canReadClipboardHistory: boolean;
  loadedRef: MutableRefObject<boolean>;
  effectiveVisibleRef: MutableRefObject<boolean>;
  postToSandboxRef: MutableRefObject<(payload: Record<string, unknown>) => void>;
}

/** 订阅并向内嵌插件沙箱转发宿主系统级事件（可见性门控，防止后台隐藏插件被无效唤醒） */
export function usePluginHostEvents({
  pluginId,
  canReadClipboardHistory,
  loadedRef,
  effectiveVisibleRef,
  postToSandboxRef,
}: UsePluginHostEventsParams) {
  useEffect(() => {
    if (!canReadClipboardHistory) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;

    listen<ClipboardChangedEvent>("lukit://clipboard-changed", (event) => {
      if (!loadedRef.current || !effectiveVisibleRef.current) return;
      const payload = event.payload ?? {};
      postToSandboxRef.current({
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
  }, [canReadClipboardHistory, loadedRef, effectiveVisibleRef, postToSandboxRef]);

  useEffect(() => {
    let disposed = false;
    let unlistenSidecar: (() => void) | undefined;
    let unlistenTray: (() => void) | undefined;
    let unlistenFullscreen: (() => void) | undefined;
    let unlistenDisplay: (() => void) | undefined;
    let unlistenPower: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;
    let unlistenStream: (() => void) | undefined;
    let unlistenFsDir: (() => void) | undefined;
    let unlistenOpenFiles: (() => void) | undefined;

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
      if (payload.pluginId && payload.pluginId !== pluginId) return;
      postToSandboxRef.current({
        type: "lukit:sidecar-event",
        pluginId: payload.pluginId ?? pluginId,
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
      if (disposed) fn();
      else unlistenSidecar = fn;
    });

    listen<{ pluginId?: string; itemId?: string }>(
      "lukit://tray-menu-click",
      (event) => {
        if (!loadedRef.current) return;
        const payload = event.payload ?? {};
        if (payload.pluginId && payload.pluginId !== pluginId) return;
        postToSandboxRef.current({
          type: "lukit:tray-menu-click",
          pluginId: payload.pluginId ?? pluginId,
          itemId: payload.itemId ?? "",
        });
      }
    ).then((fn) => {
      if (disposed) fn();
      else unlistenTray = fn;
    });

    listen<{ fullscreen?: boolean; state?: string; supported?: boolean }>(
      "lukit://fullscreen-changed",
      (event) => {
        if (!loadedRef.current || !effectiveVisibleRef.current) return;
        const payload = event.payload ?? {};
        postToSandboxRef.current({
          type: "lukit:fullscreen-changed",
          fullscreen: Boolean(payload.fullscreen),
          state: payload.state ?? "unknown",
          supported: Boolean(payload.supported),
        });
      }
    ).then((fn) => {
      if (disposed) fn();
      else unlistenFullscreen = fn;
    });

    listen<{ reason?: string }>("lukit://display-changed", (event) => {
      if (!loadedRef.current || !effectiveVisibleRef.current) return;
      const payload = event.payload ?? {};
      postToSandboxRef.current({
        type: "lukit:display-changed",
        reason: payload.reason ?? "display-change",
      });
    }).then((fn) => {
      if (disposed) fn();
      else unlistenDisplay = fn;
    });

    listen<{ event?: string }>("lukit://power-event", (event) => {
      if (!loadedRef.current || !effectiveVisibleRef.current) return;
      const payload = event.payload ?? {};
      postToSandboxRef.current({
        type: "lukit:power-event",
        event: payload.event ?? "resume",
      });
    }).then((fn) => {
      if (disposed) fn();
      else unlistenPower = fn;
    });

    listen<{ pluginId?: string; values?: Record<string, unknown> }>(
      "lukit://plugin-settings-changed",
      (event) => {
        if (!loadedRef.current) return;
        const payload = event.payload ?? {};
        if (payload.pluginId && payload.pluginId !== pluginId) return;
        postToSandboxRef.current({
          type: "lukit:settings-changed",
          pluginId: payload.pluginId ?? pluginId,
          values: payload.values ?? {},
        });
      }
    ).then((fn) => {
      if (disposed) fn();
      else unlistenSettings = fn;
    });

    listen<Record<string, unknown>>("lukit://stream-event", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      if (payload.pluginId && payload.pluginId !== pluginId) return;
      postToSandboxRef.current({
        ...payload,
        type: "lukit:stream-event",
        pluginId: payload.pluginId ?? pluginId,
      });
    }).then((fn) => {
      if (disposed) fn();
      else unlistenStream = fn;
    });

    listen<Record<string, unknown>>("lukit://fs-dir-changed", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      if (!payload.pluginId || payload.pluginId !== pluginId) return;
      postToSandboxRef.current({
        ...payload,
        type: "lukit://fs-dir-changed",
      });
    }).then((fn) => {
      if (disposed) fn();
      else unlistenFsDir = fn;
    });

    listen<Record<string, unknown>>("lukit://open-files", (event) => {
      if (!loadedRef.current) return;
      const payload = event.payload ?? {};
      if (!payload.pluginId || payload.pluginId !== pluginId) return;
      postToSandboxRef.current({
        ...payload,
        type: "lukit://open-files",
      });
    }).then((fn) => {
      if (disposed) fn();
      else unlistenOpenFiles = fn;
    });

    return () => {
      disposed = true;
      unlistenSidecar?.();
      unlistenTray?.();
      unlistenFullscreen?.();
      unlistenDisplay?.();
      unlistenPower?.();
      unlistenSettings?.();
      unlistenStream?.();
      unlistenFsDir?.();
      unlistenOpenFiles?.();
    };
  }, [pluginId, loadedRef, effectiveVisibleRef, postToSandboxRef]);
}
