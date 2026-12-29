import { useEffect, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { PendingSecretPrompt } from "../components/HostSecretPromptModal";
import { trimIconCache } from "../components/CompactTileGrid";
import type { LukitConfig } from "../types/config";
import type { ClipboardAttachment, IndexStats, PluginSession, SearchResult } from "../types/search";
import { setHasAsyncInlineProviders } from "./useLauncherSearch";
import {
  markPluginDeactivated,
  upsertMountedPlugin,
  type MountedPluginEntry,
} from "../utils/pluginPool";
import {
  computeExpandedHeight,
  type ActiveMode,
  type MainWindowMetrics,
  type PluginInputConfig,
} from "../utils/launcherLayout";

export interface UseLauncherTauriEventsParams {
  configRef: MutableRefObject<LukitConfig>;
  modeRef: MutableRefObject<ActiveMode>;
  activePluginRef: MutableRefObject<PluginSession | null>;
  pluginHeightsRef: MutableRefObject<Record<string, number>>;
  isComposingRef: MutableRefObject<boolean>;
  inputRef: MutableRefObject<HTMLInputElement | null>;
  pluginEnterSeqRef: MutableRefObject<number>;
  pluginReturnModeRef: MutableRefObject<"search" | "store">;
  routeSeqRef: MutableRefObject<number>;
  executeItemRef: MutableRefObject<
    (id: string, matchedByRule?: boolean, openInWindow?: boolean) => Promise<void>
  >;
  clipboardAttachmentRef: MutableRefObject<ClipboardAttachment | null>;
  queryRef: MutableRefObject<string>;
  exitPluginModeRef: MutableRefObject<() => void>;
  userPinnedRef: MutableRefObject<boolean>;
  windowMetricsRef: MutableRefObject<MainWindowMetrics>;

  setWindowMetrics: Dispatch<SetStateAction<MainWindowMetrics>>;
  setMainWindowVisible: Dispatch<SetStateAction<boolean>>;
  setMenuOpen: Dispatch<SetStateAction<boolean>>;
  setMode: Dispatch<SetStateAction<ActiveMode>>;
  setActivePlugin: Dispatch<SetStateAction<PluginSession | null>>;
  setMountedPlugins: Dispatch<SetStateAction<MountedPluginEntry[]>>;
  setPluginHeights: Dispatch<SetStateAction<Record<string, number>>>;
  setPluginInputConfigs: Dispatch<SetStateAction<Record<string, PluginInputConfig>>>;
  setQuery: Dispatch<SetStateAction<string>>;
  setCommittedQuery: Dispatch<SetStateAction<string>>;
  setClipboardAttachment: Dispatch<SetStateAction<ClipboardAttachment | null>>;
  setSearchActive: Dispatch<SetStateAction<boolean>>;
  setSearchResults: Dispatch<SetStateAction<SearchResult[]>>;
  setSelectedIndex: Dispatch<SetStateAction<number>>;
  setAppCount: Dispatch<SetStateAction<number>>;
  setConfig: Dispatch<SetStateAction<LukitConfig>>;
  setMainPinned: Dispatch<SetStateAction<boolean>>;
  setHostSecretPrompt: Dispatch<
    SetStateAction<
      (PendingSecretPrompt & { requestId: string; pluginId: string }) | null
    >
  >;

  loadRecent: () => Promise<void>;
  runSearch: (
    q: string,
    hasAttachment?: boolean,
    attachmentOverride?: ClipboardAttachment | null
  ) => Promise<void>;
  syncWindowHeight: (height: number, force?: boolean) => void;
  checkNewClipboard: () => Promise<void>;
  flashStatus: (msg: string, ms?: number) => void;
  setPluginInputImmediate: (value: string) => void;
  scheduleInputFocus: () => void;
}

export function useLauncherTauriEvents(p: UseLauncherTauriEventsParams) {
  const {
    configRef,
    modeRef,
    activePluginRef,
    pluginHeightsRef,
    isComposingRef,
    inputRef,
    pluginEnterSeqRef,
    pluginReturnModeRef,
    routeSeqRef,
    executeItemRef,
    clipboardAttachmentRef,
    queryRef,
    exitPluginModeRef,
    userPinnedRef,
    windowMetricsRef,
    setWindowMetrics,
    setMainWindowVisible,
    setMenuOpen,
    setMode,
    setActivePlugin,
    setMountedPlugins,
    setPluginHeights,
    setPluginInputConfigs,
    setQuery,
    setCommittedQuery,
    setClipboardAttachment,
    setSearchActive,
    setSearchResults,
    setSelectedIndex,
    setAppCount,
    setConfig,
    setMainPinned,
    setHostSecretPrompt,
    loadRecent,
    runSearch,
    syncWindowHeight,
    checkNewClipboard,
    flashStatus,
    setPluginInputImmediate,
    scheduleInputFocus,
  } = p;

  useEffect(() => {
    let disposed = false;
    let activeSecretReqId: string | null = null;
    const unlisteners: Array<() => void> = [];
    const subscribe = <T,>(
      eventName: string,
      handler: (event: { payload: T }) => void
    ) => {
      listen<T>(eventName, handler)
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlisteners.push(fn);
          }
        })
        .catch(() => {});
    };

    subscribe<number>("lukit://window-shown", (event) => {
      setMainWindowVisible(true);
      const elapsedMs = typeof event.payload === "number" ? event.payload : Number.MAX_SAFE_INTEGER;
      const retentionSec = configRef.current.window?.viewRetentionSeconds ?? 30;
      const retentionMs = retentionSec * 1000;

      // 在保留时长内重新唤起，维持当前打开的插件 / 设置 / 商店页面及插件动态高度；超时后恢复默认搜索框
      if (modeRef.current !== "search" && retentionMs > 0 && elapsedMs < retentionMs) {
        setMenuOpen(false);
        const retainedHeight = computeExpandedHeight(
          modeRef.current,
          activePluginRef.current,
          pluginHeightsRef.current,
          windowMetricsRef.current
        );
        syncWindowHeight(retainedHeight, true);
        if (modeRef.current !== "plugin") {
          scheduleInputFocus();
        }
        return;
      }

      if (activePluginRef.current) {
        const key = `${activePluginRef.current.pluginId}::${activePluginRef.current.entryUrl}`;
        setMountedPlugins((prev) => markPluginDeactivated(prev, key));
      }
      setMode("search");
      setActivePlugin(null);
      setMenuOpen(false);
      isComposingRef.current = false;
      setQuery("");
      setCommittedQuery("");
      setClipboardAttachment(null);
      setPluginInputImmediate("");
      setSearchActive(false);
      setSearchResults([]);
      setSelectedIndex(0);
      loadRecent();
      checkNewClipboard();
      window.requestAnimationFrame(() => {
        if (modeRef.current === "search") {
          inputRef.current?.focus();
          inputRef.current?.select();
        }
      });
    });

    subscribe("lukit://window-hidden", () => {
      setMainWindowVisible(false);
      setMenuOpen(false);
      if (activeSecretReqId) {
        const reqId = activeSecretReqId;
        activeSecretReqId = null;
        invoke("resolve_host_secret_prompt", {
          requestId: reqId,
          result: { saved: false, canceled: true },
        }).catch(() => {});
        setHostSecretPrompt(null);
      }
      if (modeRef.current === "search") {
        setSearchActive(false);
        setSearchResults([]);
      }
      trimIconCache();
    });

    subscribe<string>("lukit://open-view", (event) => {
      setMainWindowVisible(true);
      const defaultExp = windowMetricsRef.current.defaultExpandedHeight;
      if (event.payload === "settings") {
        setMode("settings");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(defaultExp, true);
        scheduleInputFocus();
      } else if (event.payload === "store") {
        setMode("store");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(defaultExp, true);
        scheduleInputFocus();
      } else if (event.payload === "task-manager") {
        setMode("task-manager");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(defaultExp, true);
        scheduleInputFocus();
      }
    });

    subscribe<{
      pluginId: string;
      featureCode?: string;
      route?: string | null;
      params?: unknown;
    }>("lukit://open-plugin", (event) => {
      if (!event.payload?.pluginId) {
        setMainWindowVisible(true);
        return;
      }
      const { pluginId, featureCode, route, params } = event.payload;
      const targetFeature = featureCode || "default";
      const currentActive = activePluginRef.current;
      // 同步清理非目标插件的激活态，防止 setMainWindowVisible(true) 与异步切换之间误向旧插件派发 shown 生命周期事件
      if (
        currentActive &&
        (currentActive.pluginId !== pluginId ||
          featureCode === "__settings__" ||
          currentActive.featureCode !== targetFeature)
      ) {
        setActivePlugin(null);
        setMode("search");
        setMenuOpen(false);
        setPluginInputImmediate("");
      } else if (modeRef.current !== "plugin" && modeRef.current !== "search") {
        setMode("search");
        setMenuOpen(false);
      }
      setMainWindowVisible(true);
      if (featureCode === "__settings__") {
        invoke<PluginSession>("open_plugin_settings_page", { pluginId })
          .then((session) => {
            const enterSeq = ++pluginEnterSeqRef.current;
            const nextSession: PluginSession = {
              ...session,
              enterSeq,
            };
            pluginReturnModeRef.current = "search";
            setActivePlugin(nextSession);
            setMountedPlugins((prev) =>
              upsertMountedPlugin(prev, nextSession, enterSeq)
            );
            setPluginInputImmediate("");
            setMode("plugin");
            syncWindowHeight(windowMetricsRef.current.defaultExpandedHeight, true);
          })
          .catch(() => {
            executeItemRef.current(`plugin:${pluginId}:default`);
          });
        return;
      }
      const feature = featureCode || "default";
      executeItemRef.current(`plugin:${pluginId}:${feature}`).then(() => {
        if (route || params !== undefined) {
          const seq = ++routeSeqRef.current;
          setActivePlugin((prev) =>
            prev && prev.pluginId === pluginId
              ? { ...prev, route: route ?? null, routeParams: params, routeSeq: seq }
              : prev
          );
          setMountedPlugins((prev) =>
            prev.map((entry) =>
              entry.session.pluginId === pluginId
                ? {
                    ...entry,
                    session: {
                      ...entry.session,
                      route: route ?? null,
                      routeParams: params,
                      routeSeq: seq,
                    },
                  }
                : entry
            )
          );
        }
      });
    });

    subscribe<{
      sourcePluginId?: string;
      attachment: ClipboardAttachment;
      targetPluginId?: string | null;
      featureCode?: string | null;
      route?: string | null;
      params?: unknown;
    }>("lukit://handoff-attachment", (event) => {
      const payload = event.payload;
      if (!payload?.attachment) return;
      if (activePluginRef.current) {
        const key = `${activePluginRef.current.pluginId}::${activePluginRef.current.entryUrl}`;
        setMountedPlugins((prev) => markPluginDeactivated(prev, key));
      }
      setMainWindowVisible(true);
      setMenuOpen(false);
      isComposingRef.current = false;
      setQuery("");
      setCommittedQuery("");
      setPluginInputImmediate("");
      clipboardAttachmentRef.current = payload.attachment;
      setClipboardAttachment(payload.attachment);

      const targetId = payload.targetPluginId?.trim();
      if (targetId) {
        const feature = payload.featureCode?.trim() || "default";
        executeItemRef.current(`plugin:${targetId}:${feature}`).then(() => {
          if (payload.route || payload.params !== undefined) {
            const seq = ++routeSeqRef.current;
            setActivePlugin((prev) =>
              prev && prev.pluginId === targetId
                ? {
                    ...prev,
                    route: payload.route ?? null,
                    routeParams: payload.params,
                    routeSeq: seq,
                  }
                : prev
            );
            setMountedPlugins((prev) =>
              prev.map((entry) =>
                entry.session.pluginId === targetId
                  ? {
                      ...entry,
                      session: {
                        ...entry.session,
                        route: payload.route ?? null,
                        routeParams: payload.params,
                        routeSeq: seq,
                      },
                    }
                  : entry
              )
            );
          }
        });
      } else {
        setMode("search");
        setActivePlugin(null);
        setSelectedIndex(0);
        const effQuery =
          payload.attachment.kind === "text" ? payload.attachment.text : "";
        runSearch(effQuery, true, payload.attachment);
        scheduleInputFocus();
      }
    });

    subscribe<number>("lukit://index-updated", (event) => {
      setAppCount(event.payload);
      loadRecent();
      invoke<IndexStats>("get_index_stats")
        .then((stats) =>
          setHasAsyncInlineProviders(Boolean(stats.hasAsyncInlineProviders))
        )
        .catch(() => {});
      const attached = clipboardAttachmentRef.current;
      if (queryRef.current.trim()) {
        runSearch(queryRef.current, attached !== null, attached);
      } else if (attached) {
        runSearch(attached.kind === "text" ? attached.text : "", true, attached);
      }
    });

    subscribe("lukit://exit-plugin", () => {
      if (modeRef.current !== "search") {
        exitPluginModeRef.current();
      }
    });

    subscribe<string>("lukit://plugin-invalidated", (event) => {
      const targetId = event.payload;
      if (!targetId) return;
      const prefix = `${targetId}::`;
      setMountedPlugins((prev) => prev.filter((entry) => entry.session.pluginId !== targetId));
      setPluginHeights((prev) => {
        const next = { ...prev };
        let changed = false;
        for (const k of Object.keys(next)) {
          if (k.startsWith(prefix)) {
            delete next[k];
            changed = true;
          }
        }
        return changed ? next : prev;
      });
      setPluginInputConfigs((prev) => {
        const next = { ...prev };
        let changed = false;
        for (const k of Object.keys(next)) {
          if (k.startsWith(prefix)) {
            delete next[k];
            changed = true;
          }
        }
        return changed ? next : prev;
      });
      if (activePluginRef.current?.pluginId === targetId) {
        exitPluginModeRef.current();
      }
    });

    subscribe<string>("lukit://launch-error", (event) => {
      if (event.payload) {
        flashStatus(event.payload, 4000);
      }
    });

    subscribe<LukitConfig>("lukit:auto-sync-completed", (event) => {
      if (event.payload) {
        setConfig(event.payload);
        loadRecent();
      }
    });

    subscribe<string>("lukit:sync-notice", (event) => {
      if (event.payload) {
        flashStatus(event.payload, 5000);
      }
    });

    subscribe<LukitConfig>("lukit:config-updated", (event) => {
      if (event.payload) {
        setConfig(event.payload);
      }
    });

    subscribe<boolean>("lukit://main-pinned-changed", (event) => {
      const next = Boolean(event.payload);
      setMainPinned(next);
      if (!next) {
        userPinnedRef.current = false;
      }
    });

    subscribe<{
      requestId?: string;
      pluginId?: string;
      key?: string;
      label?: string;
      description?: string;
      placeholder?: string;
    }>("lukit://request-secret-input", (event) => {
      const payload = event.payload;
      if (!payload?.requestId || !payload.pluginId || !payload.key) return;
      activeSecretReqId = payload.requestId;
      setHostSecretPrompt({
        reqId: 0,
        requestId: payload.requestId,
        pluginId: payload.pluginId,
        key: payload.key,
        label: payload.label || payload.key,
        description:
          payload.description ||
          "该凭证将由 Lukit 宿主使用 AES-256-GCM 隔离加密托管，仅存本地且不向插件暴露明文。",
        placeholder: payload.placeholder || "输入 API Key、Token 或密码...",
      });
    });

    subscribe<MainWindowMetrics>("lukit://window-metrics", (event) => {
      const m = event.payload;
      if (
        m &&
        typeof m.width === "number" &&
        typeof m.maxHeight === "number" &&
        typeof m.defaultExpandedHeight === "number"
      ) {
        windowMetricsRef.current = m;
        setWindowMetrics((prev) =>
          prev.width === m.width &&
          prev.maxHeight === m.maxHeight &&
          prev.defaultExpandedHeight === m.defaultExpandedHeight
            ? prev
            : m
        );
      }
    });

    return () => {
      disposed = true;
      for (const unlisten of unlisteners.splice(0)) {
        unlisten();
      }
    };
  }, [
    loadRecent,
    runSearch,
    syncWindowHeight,
    checkNewClipboard,
    flashStatus,
    setPluginInputImmediate,
    scheduleInputFocus,
  ]);
}
