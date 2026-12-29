import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { SearchBar, type DockedPluginInfo } from "./components/SearchBar";
import { CompactTileGrid } from "./components/CompactTileGrid";
import {
  type HostInputControlOptions,
  type PluginHostViewHandle,
} from "./components/PluginHostView";
import {
  HostSecretPromptModal,
  type PendingSecretPrompt,
} from "./components/HostSecretPromptModal";
import { PluginPoolLayer } from "./components/PluginPoolLayer";
import { resolveFluentIconKind } from "./components/FluentIcons";
import type { PluginSession } from "./types/search";
import {
  BAR_HEIGHT,
  DEFAULT_PLUGIN_INPUT_CONFIG,
  getPluginSessionKey,
  MAX_VISIBLE_ROWS,
  type ActiveMode,
  type PluginInputConfig,
} from "./utils/launcherLayout";
import {
  markPluginDeactivated,
  upsertMountedPlugin,
  type MountedPluginEntry,
} from "./utils/pluginPool";
import { useLauncherTauriEvents } from "./hooks/useLauncherTauriEvents";
import { usePluginIdleEviction } from "./hooks/usePluginIdleEviction";
import { useLauncherKeyboard } from "./hooks/useLauncherKeyboard";
import { useLauncherSearch } from "./hooks/useLauncherSearch";
import { useLauncherWindow } from "./hooks/useLauncherWindow";

const SettingsView = lazy(() =>
  import("./components/SettingsView").then((m) => ({ default: m.SettingsView }))
);
const PluginStoreView = lazy(() =>
  import("./components/PluginStoreView").then((m) => ({
    default: m.PluginStoreView,
  }))
);
const TaskManagerView = lazy(() => import("./components/TaskManagerView"));

export function App() {
  const [mode, setMode] = useState<ActiveMode>("search");
  const [activePlugin, setActivePlugin] = useState<PluginSession | null>(null);
  const [mainWindowVisible, setMainWindowVisible] = useState<boolean>(true);
  const [mountedPlugins, setMountedPlugins] = useState<MountedPluginEntry[]>([]);
  const [pluginInput, setPluginInput] = useState("");
  const [committedPluginInput, setCommittedPluginInput] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const [pluginPlaceholders, setPluginPlaceholders] = useState<
    Record<string, string>
  >({});
  const [pluginHeights, setPluginHeights] = useState<Record<string, number>>({});
  const [pluginInputConfigs, setPluginInputConfigs] = useState<
    Record<string, PluginInputConfig>
  >({});
  const [focusSeq, setFocusSeq] = useState(0);
  const [hostSecretPrompt, setHostSecretPrompt] = useState<
    (PendingSecretPrompt & { requestId: string; pluginId: string }) | null
  >(null);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const pluginReturnModeRef = useRef<"search" | "store">("search");
  const pluginEnterSeqRef = useRef(0);
  const userPinnedRef = useRef(false);
  const modeRef = useRef<ActiveMode>(mode);
  const activePluginRef = useRef<PluginSession | null>(activePlugin);
  const exitPluginModeRef = useRef<() => void>(() => {});
  const routeSeqRef = useRef<number>(0);
  const focusIntentRef = useRef<{ select?: boolean; caretPos?: number } | null>(
    null
  );
  const isComposingRef = useRef<boolean>(false);
  const pluginInputTimerRef = useRef<number | null>(null);
  const pluginInputRef = useRef(pluginInput);
  const pluginHeightsRef = useRef(pluginHeights);
  const pluginInputConfigsRef = useRef(pluginInputConfigs);
  const pluginSubmitSeqRef = useRef<number>(0);
  const pluginHostHandlesRef = useRef<Map<string, PluginHostViewHandle>>(
    new Map()
  );

  pluginInputRef.current = pluginInput;
  modeRef.current = mode;
  activePluginRef.current = activePlugin;
  pluginHeightsRef.current = pluginHeights;
  pluginInputConfigsRef.current = pluginInputConfigs;

  const scheduleInputFocus = useCallback(
    (opts?: { select?: boolean; caretPos?: number }) => {
      focusIntentRef.current = opts ?? {};
      setFocusSeq((n) => n + 1);
    },
    []
  );

  useLayoutEffect(() => {
    const intent = focusIntentRef.current;
    if (!intent) return;
    focusIntentRef.current = null;
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    if (intent.select) {
      el.select();
    } else if (typeof intent.caretPos === "number") {
      el.setSelectionRange(intent.caretPos, intent.caretPos);
    }
  }, [focusSeq]);

  const clearPluginInputTimer = useCallback(() => {
    if (pluginInputTimerRef.current !== null) {
      window.clearTimeout(pluginInputTimerRef.current);
      pluginInputTimerRef.current = null;
    }
  }, []);

  const setPluginInputImmediate = useCallback(
    (nextValue: string) => {
      clearPluginInputTimer();
      setPluginInput(nextValue);
      setCommittedPluginInput(nextValue);
    },
    [clearPluginInputTimer]
  );

  const schedulePluginInputCommit = useCallback(
    (nextValue: string, sessionKey?: string | null) => {
      clearPluginInputTimer();
      const key = sessionKey ?? getPluginSessionKey(activePluginRef.current);
      const cfg =
        (key ? pluginInputConfigsRef.current[key] : undefined) ??
        DEFAULT_PLUGIN_INPUT_CONFIG;
      // 清空输入或插件配置为 0ms 实时模式时立即派发，确保零延迟响应
      if (nextValue === "" || cfg.debounceMs <= 0) {
        setCommittedPluginInput(nextValue);
        return;
      }
      pluginInputTimerRef.current = window.setTimeout(() => {
        pluginInputTimerRef.current = null;
        setCommittedPluginInput(nextValue);
      }, cfg.debounceMs);
    },
    [clearPluginInputTimer]
  );

  useEffect(() => {
    return () => {
      clearPluginInputTimer();
    };
  }, [clearPluginInputTimer]);

  const flashStatus = useCallback((_msg: string, _ms = 2800) => {
    // 宿主已移除底部通知条，诚实返回 false 供协议层告知插件 ui.notify 不可用
    return false;
  }, []);

  const handlePluginSetInput = useCallback(
    (nextValue: string, options?: HostInputControlOptions) => {
      setPluginInputImmediate(nextValue);
      if (options?.focus || options?.select) {
        scheduleInputFocus(
          options.select ? { select: true } : { caretPos: nextValue.length }
        );
      }
    },
    [setPluginInputImmediate, scheduleInputFocus]
  );

  const handlePluginFocusInput = useCallback(
    (select?: boolean) => {
      scheduleInputFocus(select ? { select: true } : undefined);
    },
    [scheduleInputFocus]
  );

  const handlePluginBlurInput = useCallback(() => {
    inputRef.current?.blur();
  }, []);

  const unpinAndResetPinnedPlugin = useCallback(() => {
    if (userPinnedRef.current) return;
    const exitingPlugin = activePluginRef.current;
    invoke<boolean>("unpin_main_window")
      .then((wasPinned) => {
        if (!wasPinned || !exitingPlugin) return;
        const exitingKey = `${exitingPlugin.pluginId}::${exitingPlugin.entryUrl}`;
        setMountedPlugins((prev) => {
          const current = activePluginRef.current;
          if (
            current &&
            `${current.pluginId}::${current.entryUrl}` === exitingKey
          ) {
            return prev;
          }
          return prev.filter((entry) => entry.key !== exitingKey);
        });
      })
      .catch(() => {});
  }, []);

  const {
    query,
    setQuery,
    queryRef,
    setCommittedQuery,
    clipboardAttachment,
    setClipboardAttachment,
    clipboardAttachmentRef,
    recentItems,
    setRecentItems,
    searchResults,
    setSearchResults,
    setSearchActive,
    selectedIndex,
    setSelectedIndex,
    isGlobalSearch,
    hasQuery,
    executeItemRef,
    loadRecent,
    runSearch,
    checkNewClipboard,
    handlePasteClipboardAttachment,
    handleSplitClipboardAttachment,
    handleClearClipboardAttachment,
    executeItem,
    openBuiltinView,
    handleSearchValueChange,
    handleSearchCompositionChange,
  } = useLauncherSearch({
    mode,
    modeRef,
    mainWindowVisible,
    activePluginRef,
    isComposingRef,
    pluginEnterSeqRef,
    pluginInputConfigsRef,
    setMode,
    setActivePlugin,
    setMountedPlugins,
    setPluginInput,
    setPluginInputImmediate,
    schedulePluginInputCommit,
    clearPluginInputTimer,
    scheduleInputFocus,
    flashStatus,
    unpinAndResetPinnedPlugin,
  });

  const {
    config,
    setConfig,
    configRef,
    resolvedTheme,
    setWindowMetrics,
    windowMetricsRef,
    gridColumns,
    maxPluginContentHeight,
    adaptiveRecentCount,
    mainPinned,
    setMainPinned,
    appCount,
    setAppCount,
    dataRoot,
    expandedHeight,
    syncWindowHeight,
    handleUpdateConfig,
    handleApplyRemoteConfig,
    handleToggleMainPin,
  } = useLauncherWindow({
    mode,
    modeRef,
    activePlugin,
    pluginHeights,
    menuOpen,
    hasQuery,
    searchResultsCount: searchResults.length,
    recentItemsCount: recentItems.length,
    shellRef,
    inputRef,
    userPinnedRef,
    setRecentItems,
    loadRecent,
    checkNewClipboard,
    flashStatus,
  });

  const displayedItems = hasQuery
    ? searchResults
    : recentItems.slice(0, adaptiveRecentCount);

  const dockedPlugin = useMemo<DockedPluginInfo | null>(() => {
    if (mode === "settings") {
      return {
        id: "cmd:settings",
        name: "软件设置",
        iconKind: "settings",
        placeholder: "搜索设置",
      };
    }
    if (mode === "store") {
      return {
        id: "cmd:plugin-store",
        name: "插件商店",
        iconKind: "store",
        placeholder: "搜索插件",
      };
    }
    if (mode === "task-manager") {
      return {
        id: "cmd:task-manager",
        name: "任务管理",
        iconKind: "activity",
        placeholder: "筛选运行中的插件或进程...",
      };
    }
    if (mode === "plugin" && activePlugin) {
      const sessionKey = `${activePlugin.pluginId}::${activePlugin.entryUrl}`;
      const customPlaceholder = pluginPlaceholders[sessionKey];
      return {
        id: activePlugin.pluginId,
        name: activePlugin.name,
        iconKind: resolveFluentIconKind(
          `plugin:${activePlugin.pluginId}`,
          "plugin",
          "plugin"
        ),
        iconUrl: activePlugin.iconUrl ?? null,
        placeholder:
          customPlaceholder ||
          activePlugin.placeholder ||
          `输入内容给 ${activePlugin.name}`,
      };
    }
    return null;
  }, [mode, activePlugin, pluginPlaceholders]);

  const exitPluginMode = useCallback(() => {
    const exitingKey = activePluginRef.current
      ? getPluginSessionKey(activePluginRef.current)
      : null;
    unpinAndResetPinnedPlugin();
    if (exitingKey) {
      setMountedPlugins((prev) => markPluginDeactivated(prev, exitingKey));
    }
    const returnTo = pluginReturnModeRef.current;
    pluginReturnModeRef.current = "search";
    setMode(returnTo);
    setActivePlugin(null);
    isComposingRef.current = false;
    setPluginInputImmediate("");
    setSelectedIndex(0);
    if (returnTo === "search") {
      loadRecent();
    }
    const attached = clipboardAttachmentRef.current;
    if (queryRef.current.trim()) {
      runSearch(queryRef.current, attached !== null, attached);
    } else if (attached) {
      runSearch(attached.kind === "text" ? attached.text : "", true, attached);
    }
    scheduleInputFocus();
  }, [
    clipboardAttachmentRef,
    loadRecent,
    queryRef,
    runSearch,
    scheduleInputFocus,
    setPluginInputImmediate,
    setSelectedIndex,
    unpinAndResetPinnedPlugin,
  ]);
  exitPluginModeRef.current = exitPluginMode;

  useLauncherTauriEvents({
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
  });

  usePluginIdleEviction({
    mountedPlugins,
    mode,
    activePlugin,
    mainWindowVisible,
    modeRef,
    activePluginRef,
    configRef,
    setMountedPlugins,
    setMode,
    setActivePlugin,
  });

  const { handleSearchInputKeyDown } = useLauncherKeyboard({
    mode,
    menuOpen,
    displayedItems,
    gridColumns,
    selectedIndex,
    query,
    clipboardAttachment,
    modeRef,
    activePluginRef,
    isComposingRef,
    pluginHostHandlesRef,
    pluginInputRef,
    pluginInputTimerRef,
    pluginSubmitSeqRef,
    pluginInputConfigsRef,
    setMenuOpen,
    setQuery,
    setCommittedQuery,
    setSearchActive,
    setClipboardAttachment,
    setSelectedIndex,
    setCommittedPluginInput,
    executeItem,
    exitPluginMode,
    clearPluginInputTimer,
  });

  const isPluginZeroHeight =
    mode === "plugin" &&
    activePlugin !== null &&
    expandedHeight <= BAR_HEIGHT;
  const isSoloBar =
    (isGlobalSearch && !hasQuery && recentItems.length === 0) ||
    isPluginZeroHeight;

  return (
    <div
      ref={shellRef}
      className={`lukit-shell ${isGlobalSearch ? "is-adaptive" : "is-expanded"}${menuOpen ? " is-menu-open" : ""}`}
      style={!isGlobalSearch ? { height: `${expandedHeight}px` } : undefined}
    >
      <SearchBar
        value={isGlobalSearch ? query : pluginInput}
        dockedPlugin={dockedPlugin}
        clipboardAttachment={isGlobalSearch ? clipboardAttachment : null}
        solo={isSoloBar}
        menuOpen={menuOpen}
        pinned={mainPinned}
        inputRef={inputRef}
        onInputKeyDown={handleSearchInputKeyDown}
        onChange={handleSearchValueChange}
        onCompositionChange={handleSearchCompositionChange}
        onPasteAttachment={handlePasteClipboardAttachment}
        onSplitClipboardAttachment={handleSplitClipboardAttachment}
        onClearClipboardAttachment={handleClearClipboardAttachment}
        onExitPlugin={exitPluginMode}
        onToggleMenu={() => setMenuOpen((prev) => !prev)}
        onCloseMenu={() => setMenuOpen(false)}
        onTogglePin={handleToggleMainPin}
        onOpenSettings={() => openBuiltinView("settings", "cmd:settings")}
        onOpenStore={() => openBuiltinView("store", "cmd:plugin-store")}
        onOpenTaskManager={() =>
          openBuiltinView("task-manager", "cmd:task-manager")
        }
      />

      {mode === "settings" ? (
        <Suspense fallback={<div className="empty-state"><span>正在加载设置...</span></div>}>
          <SettingsView
            config={config}
            appCount={appCount}
            dataRoot={dataRoot}
            filterQuery={pluginInput}
            onUpdateConfig={handleUpdateConfig}
            onApplyRemoteConfig={handleApplyRemoteConfig}
            onRescanned={(count) => {
              setAppCount(count);
              loadRecent();
            }}
          />
        </Suspense>
      ) : mode === "task-manager" ? (
        <Suspense fallback={<div className="empty-state"><span>正在加载任务管理...</span></div>}>
          <TaskManagerView filterQuery={pluginInput} active={mainWindowVisible} />
        </Suspense>
      ) : mode === "store" ? (
        <Suspense fallback={<div className="empty-state"><span>正在加载插件商店...</span></div>}>
          <PluginStoreView
            active={mainWindowVisible}
            filterQuery={pluginInput}
            onOpenPlugin={(pluginId, featureCode) => {
              pluginReturnModeRef.current = "search";
              executeItem(`plugin:${pluginId}:${featureCode || "default"}`);
            }}
            onOpenPluginSettings={async (pluginId) => {
              try {
                const session = await invoke<PluginSession>(
                  "open_plugin_settings_page",
                  { pluginId }
                );
                const enterSeq = ++pluginEnterSeqRef.current;
                const nextSession: PluginSession = {
                  ...session,
                  enterSeq,
                };
                pluginReturnModeRef.current = "store";
                setActivePlugin(nextSession);
                setMountedPlugins((prev) =>
                  upsertMountedPlugin(prev, nextSession, enterSeq)
                );
                setPluginInputImmediate("");
                setMode("plugin");
                syncWindowHeight(
                  windowMetricsRef.current.defaultExpandedHeight,
                  true
                );
              } catch (err) {
                flashStatus(String(err), 4000);
              }
            }}
            onConfigUpdated={(nextCfg) => setConfig(nextCfg)}
          />
        </Suspense>
      ) : mode === "plugin" && activePlugin ? null : (
        <>
          {(hasQuery || recentItems.length > 0) && (
            <CompactTileGrid
              items={displayedItems}
              selectedIndex={selectedIndex}
              scrollable={
                Math.ceil(displayedItems.length / gridColumns) >
                MAX_VISIBLE_ROWS
              }
              onSelect={setSelectedIndex}
              onExecute={executeItem}
            />
          )}
        </>
      )}
      <PluginPoolLayer
        mountedPlugins={mountedPlugins}
        mode={mode}
        activePlugin={activePlugin}
        committedPluginInput={committedPluginInput}
        resolvedTheme={resolvedTheme}
        material={config.material || "mica"}
        mainWindowVisible={mainWindowVisible}
        maxPluginContentHeight={maxPluginContentHeight}
        pluginHostHandlesRef={pluginHostHandlesRef}
        onBack={exitPluginMode}
        onNotify={flashStatus}
        onSetInput={handlePluginSetInput}
        onFocusInput={handlePluginFocusInput}
        onBlurInput={handlePluginBlurInput}
        setPluginPlaceholders={setPluginPlaceholders}
        setPluginInputConfigs={setPluginInputConfigs}
        setPluginHeights={setPluginHeights}
      />
      {hostSecretPrompt && (
        <HostSecretPromptModal
          pluginId={hostSecretPrompt.pluginId}
          prompt={hostSecretPrompt}
          onCancel={() => {
            const reqId = hostSecretPrompt.requestId;
            setHostSecretPrompt(null);
            invoke("resolve_host_secret_prompt", {
              requestId: reqId,
              result: { saved: false, canceled: true },
            }).catch(() => {});
          }}
          onSaved={(meta) => {
            const reqId = hostSecretPrompt.requestId;
            setHostSecretPrompt(null);
            invoke("resolve_host_secret_prompt", {
              requestId: reqId,
              result: { saved: true, canceled: false, ...meta },
            }).catch(() => {});
          }}
          onNotify={flashStatus}
        />
      )}
    </div>
  );
}

export default App;
