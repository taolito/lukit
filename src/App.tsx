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
import { toDisplayText } from "./utils/whitespaceText";
import { CompactTileGrid, seedIconCache } from "./components/CompactTileGrid";
import {
  PluginHostView,
  type HostInputConfigPatch,
  type HostInputControlOptions,
  type PluginHostViewHandle,
} from "./components/PluginHostView";

const SettingsView = lazy(() =>
  import("./components/SettingsView").then((m) => ({ default: m.SettingsView }))
);
const PluginStoreView = lazy(() =>
  import("./components/PluginStoreView").then((m) => ({ default: m.PluginStoreView }))
);
const TaskManagerView = lazy(() => import("./components/TaskManagerView"));
import { resolveFluentIconKind } from "./components/FluentIcons";
import { DEFAULT_CONFIG, type LukitConfig } from "./types/config";
import type {
  ClipboardAttachment,
  ExecuteResponse,
  IndexStats,
  PluginSession,
  SearchResult,
} from "./types/search";

import {
  applyAppearanceToRoot,
  BAR_HEIGHT,
  computeExpandedHeight,
  computeGridColumns,
  computeWindowHeight,
  DEFAULT_PLUGIN_INPUT_CONFIG,
  DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS,
  DEFAULT_WINDOW_METRICS,
  getPluginSessionKey,
  MAX_VISIBLE_ROWS,
  MIN_PLUGIN_CONTENT_HEIGHT,
  sameForwardKeys,
  toSearchAttachmentContext,
  type ActiveMode,
  type MainWindowMetrics,
  type PluginInputConfig,
} from "./utils/launcherLayout";
import { useLauncherTauriEvents } from "./hooks/useLauncherTauriEvents";
import {
  upsertMountedPlugin,
  type MountedPluginEntry,
} from "./utils/pluginPool";
import { useLauncherKeyboard } from "./hooks/useLauncherKeyboard";


export function App() {
  const [mode, setMode] = useState<ActiveMode>("search");
  const [activePlugin, setActivePlugin] = useState<PluginSession | null>(null);
  const [mainWindowVisible, setMainWindowVisible] = useState<boolean>(true);
  const pluginReturnModeRef = useRef<"search" | "store">("search");
  const pluginEnterSeqRef = useRef(0);
  const [mountedPlugins, setMountedPlugins] = useState<MountedPluginEntry[]>([]);
  const [config, setConfig] = useState<LukitConfig>(DEFAULT_CONFIG);
  const [resolvedTheme, setResolvedTheme] = useState<"dark" | "light">("dark");

  const [query, setQuery] = useState("");
  const [committedQuery, setCommittedQuery] = useState("");
  const [clipboardAttachment, setClipboardAttachment] =
    useState<ClipboardAttachment | null>(null);
  const [pluginInput, setPluginInput] = useState("");
  const [committedPluginInput, setCommittedPluginInput] = useState("");

  const [recentItems, setRecentItems] = useState<SearchResult[]>([]);
  const [searchResults, setSearchResults] = useState<SearchResult[]>([]);
  const [searchActive, setSearchActive] = useState(false);
  const [windowMetrics, setWindowMetrics] = useState<MainWindowMetrics>(DEFAULT_WINDOW_METRICS);
  const windowMetricsRef = useRef<MainWindowMetrics>(DEFAULT_WINDOW_METRICS);
  windowMetricsRef.current = windowMetrics;

  const gridColumns = useMemo(
    () => computeGridColumns(windowMetrics.width),
    [windowMetrics.width]
  );
  const maxPluginContentHeight = Math.max(
    MIN_PLUGIN_CONTENT_HEIGHT,
    windowMetrics.maxHeight - BAR_HEIGHT
  );

  const [adaptiveRecentCount, setAdaptiveRecentCount] = useState<number>(() =>
    computeGridColumns(
      typeof window !== "undefined" && window.innerWidth > 0
        ? window.innerWidth
        : DEFAULT_WINDOW_METRICS.width
    )
  );

  useEffect(() => {
    setAdaptiveRecentCount(gridColumns);
  }, [gridColumns]);

  useEffect(() => {
    const updateCols = () => {
      const w = window.innerWidth || windowMetricsRef.current.width;
      setAdaptiveRecentCount(computeGridColumns(w));
    };
    window.addEventListener("resize", updateCols);
    return () => window.removeEventListener("resize", updateCols);
  }, []);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [menuOpen, setMenuOpen] = useState(false);
  const [mainPinned, setMainPinned] = useState(false);
  const userPinnedRef = useRef(false);
  const [appCount, setAppCount] = useState<number>(0);
  const [dataRoot, setDataRoot] = useState<string>("~/.lukit");

  const inputRef = useRef<HTMLInputElement | null>(null);
  const shellRef = useRef<HTMLDivElement | null>(null);
  const queryRef = useRef(query);
  const clipboardAttachmentRef = useRef<ClipboardAttachment | null>(
    clipboardAttachment
  );
  const modeRef = useRef<ActiveMode>(mode);
  const activePluginRef = useRef<PluginSession | null>(activePlugin);
  const configRef = useRef<LukitConfig>(config);
  const executeItemRef = useRef<(id: string, matchedByRegex?: boolean, asAdmin?: boolean) => Promise<void>>(async () => {});
  const exitPluginModeRef = useRef<() => void>(() => {});
  const [pluginPlaceholders, setPluginPlaceholders] = useState<
    Record<string, string>
  >({});
  const [pluginHeights, setPluginHeights] = useState<Record<string, number>>({});
  const [pluginInputConfigs, setPluginInputConfigs] = useState<
    Record<string, PluginInputConfig>
  >({});
  const [bootstrapped, setBootstrapped] = useState(false);
  const lastHeightRef = useRef<number>(187);
  const resizeRafRef = useRef<number | null>(null);
  const resizeSeqRef = useRef<number>(0);
  const attachmentSeqRef = useRef<number>(0);
  const routeSeqRef = useRef<number>(0);
  const focusIntentRef = useRef<{ select?: boolean; caretPos?: number } | null>(null);
  const [focusSeq, setFocusSeq] = useState(0);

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
  const isComposingRef = useRef<boolean>(false);
  const searchTimerRef = useRef<number | null>(null);
  const pluginInputTimerRef = useRef<number | null>(null);
  const pluginInputRef = useRef(pluginInput);
  const pluginHeightsRef = useRef(pluginHeights);
  const pluginInputConfigsRef = useRef(pluginInputConfigs);
  const searchSeqRef = useRef<number>(0);
  const pluginSubmitSeqRef = useRef<number>(0);
  const pluginHostHandlesRef = useRef<Map<string, PluginHostViewHandle>>(new Map());

  queryRef.current = query;
  pluginInputRef.current = pluginInput;
  clipboardAttachmentRef.current = clipboardAttachment;
  modeRef.current = mode;
  activePluginRef.current = activePlugin;
  configRef.current = config;
  pluginHeightsRef.current = pluginHeights;
  pluginInputConfigsRef.current = pluginInputConfigs;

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

  const isGlobalSearch = mode === "search";
  const hasCommittedQuery =
    committedQuery.trim().length > 0 || clipboardAttachment !== null;
  const hasQuery = hasCommittedQuery && searchActive;
  const displayedItems = hasQuery ? searchResults : recentItems.slice(0, adaptiveRecentCount);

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

  const syncWindowHeight = useCallback((height: number, force = false) => {
    const rounded = Math.ceil(height);
    const prev = lastHeightRef.current;
    if (!force && rounded === prev) return;
    lastHeightRef.current = rounded;
    if (resizeRafRef.current !== null) {
      window.cancelAnimationFrame(resizeRafRef.current);
      resizeRafRef.current = null;
    }
    // 展开时立即放开透明裁剪区域，确保与 DOM 绘制同帧呈现零截断；
    // 收缩时延迟至下一帧，等 DOM 完成重绘后再收缩命中区，避免先裁后绘
    const reqSeq = ++resizeSeqRef.current;
    if (force || rounded > prev) {
      invoke("resize_window", { height: rounded }).catch(() => {});
    } else {
      resizeRafRef.current = window.requestAnimationFrame(() => {
        resizeRafRef.current = null;
        if (resizeSeqRef.current !== reqSeq) return;
        invoke("resize_window", { height: rounded }).catch(() => {});
      });
    }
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

  const flashStatus = useCallback((_msg: string, _ms = 2800) => {
    // 宿主已移除底部通知条，诚实返回 false 供协议层告知插件 ui.notify 不可用
    return false;
  }, []);

  const loadRecent = useCallback(async () => {
    try {
      const list = await invoke<SearchResult[]>("get_recent_items");
      setRecentItems(list);
    } catch (err) {
      console.error("[lukit] get_recent_items failed:", err);
    }
  }, []);

  const runSearch = useCallback(
    async (
      q: string,
      pluginsFirst = false,
      attachment: ClipboardAttachment | null = null
    ) => {
      const seq = ++searchSeqRef.current;
      const attachmentCtx = toSearchAttachmentContext(attachment);
      if (!q.trim() && attachmentCtx === null) {
        setSearchActive(false);
        setSearchResults([]);
        setSelectedIndex(0);
        return;
      }
      try {
        const list = await invoke<SearchResult[]>("search_items", {
          query: q,
          limit: 30,
          pluginsFirst,
          attachment: attachmentCtx,
        });
        if (seq !== searchSeqRef.current) return;
        setSearchResults(list);
        setSearchActive(true);
        setSelectedIndex(0);
      } catch (err) {
        if (seq === searchSeqRef.current) {
          console.error("[lukit] search_items failed:", err);
        }
      }
    },
    []
  );

  const checkNewClipboard = useCallback(async () => {
    try {
      const nextAttachment = await invoke<ClipboardAttachment | null>(
        "consume_new_clipboard_attachment"
      );
      if (nextAttachment && modeRef.current === "search") {
        setClipboardAttachment(nextAttachment);
      }
    } catch (err) {
      console.error("[lukit] consume_new_clipboard_attachment failed:", err);
    }
  }, []);

  const handlePasteClipboardAttachment = useCallback(async () => {
    if (modeRef.current !== "search") return;
    try {
      const nextAttachment = await invoke<ClipboardAttachment | null>(
        "read_clipboard_attachment"
      );
      if (!nextAttachment) return;
      if (nextAttachment.kind === "text") {
        const rawText = nextAttachment.text;
        const next = queryRef.current ? `${queryRef.current}${rawText}` : rawText;
        setQuery(next);
        setCommittedQuery(next);
        scheduleInputFocus({ caretPos: toDisplayText(next).length });
      } else {
        setClipboardAttachment(nextAttachment);
      }
    } catch (err) {
      console.error("[lukit] read_clipboard_attachment failed:", err);
    }
  }, [scheduleInputFocus]);

  const refreshStats = useCallback(async () => {
    try {
      const stats = await invoke<IndexStats>("get_index_stats");
      setAppCount(stats.appCount);
      setDataRoot(stats.dataRoot);
    } catch (err) {
      console.error("[lukit] get_index_stats failed:", err);
    }
  }, []);

  useEffect(() => {
    interface BootstrapState {
      config: LukitConfig;
      recentItems: SearchResult[];
      indexStats: IndexStats;
      recentIcons: Record<string, string | null>;
    }
    invoke<BootstrapState>("get_bootstrap_state")
      .then((boot) => {
        seedIconCache(boot.recentIcons);
        setConfig(boot.config);
        setResolvedTheme(applyAppearanceToRoot(boot.config));
        setRecentItems(boot.recentItems);
        setAppCount(boot.indexStats.appCount);
        setDataRoot(boot.indexStats.dataRoot);
      })
      .catch(() => {
        setResolvedTheme(applyAppearanceToRoot(DEFAULT_CONFIG));
        loadRecent();
        refreshStats();
      })
      .finally(() => {
        setBootstrapped(true);
      });
    invoke<boolean>("get_main_window_pinned")
      .then((pinned) => setMainPinned(Boolean(pinned)))
      .catch(() => {});
    invoke<MainWindowMetrics>("get_main_window_metrics")
      .then((m) => {
        if (
          m &&
          typeof m.width === "number" &&
          typeof m.maxHeight === "number" &&
          typeof m.defaultExpandedHeight === "number"
        ) {
          windowMetricsRef.current = m;
          setWindowMetrics(m);
        }
      })
      .catch(() => {});
    checkNewClipboard();
    return () => {
      if (resizeRafRef.current !== null) {
        window.cancelAnimationFrame(resizeRafRef.current);
        resizeRafRef.current = null;
      }
      if (searchTimerRef.current !== null) {
        window.clearTimeout(searchTimerRef.current);
        searchTimerRef.current = null;
      }
    };
  }, [loadRecent, refreshStats, checkNewClipboard]);

  useEffect(() => {
    setResolvedTheme(applyAppearanceToRoot(config));
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => setResolvedTheme(applyAppearanceToRoot(config));
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [config]);

  useEffect(() => {
    const onWindowFocus = () => {
      if (modeRef.current === "search" && document.activeElement !== inputRef.current) {
        inputRef.current?.focus();
      }
    };
    window.addEventListener("focus", onWindowFocus);
    return () => window.removeEventListener("focus", onWindowFocus);
  }, []);



  const handleUpdateConfig = useCallback(
    async (next: LukitConfig) => {
      setConfig(next);
      setResolvedTheme(applyAppearanceToRoot(next));
      try {
        const saved = await invoke<LukitConfig>("update_config", {
          config: next,
        });
        setConfig(saved);
        await loadRecent();
      } catch (err) {
        flashStatus(`保存设置失败：${String(err)}`);
      }
    },
    [flashStatus, loadRecent]
  );

  const handleApplyRemoteConfig = useCallback(
    (synced: LukitConfig) => {
      setConfig(synced);
      setResolvedTheme(applyAppearanceToRoot(synced));
      loadRecent();
    },
    [loadRecent]
  );

  useEffect(() => {
    if (mode !== "search") return;
    if (searchTimerRef.current !== null) {
      window.clearTimeout(searchTimerRef.current);
      searchTimerRef.current = null;
    }
    const hasAttachment = clipboardAttachment !== null;
    const effectiveQuery =
      clipboardAttachment?.kind === "text" && committedQuery.trim().length === 0
        ? clipboardAttachment.text
        : committedQuery;
    const pluginsFirst = hasAttachment;
    runSearch(effectiveQuery, pluginsFirst, clipboardAttachment);
  }, [mode, committedQuery, clipboardAttachment, runSearch]);

  const expandedHeight = useMemo(
    () => computeExpandedHeight(mode, activePlugin, pluginHeights, windowMetrics),
    [mode, activePlugin, pluginHeights, windowMetrics]
  );

  // 确定性一步到位调整窗口高度：自适应搜索态优先贴合 .lukit-shell 实际渲染高度，插件态按 lukit:resize 动态伸缩；
  // 下拉菜单展开时同步测量浮层实际底边（含阴影余量），确保 Win32 SetWindowRgn 完整覆盖不裁切
  useLayoutEffect(() => {
    if (!bootstrapped) return;
    let targetHeight = computeWindowHeight(
      mode,
      hasQuery,
      displayedItems.length,
      menuOpen,
      expandedHeight,
      windowMetrics
    );
    if (mode === "search" && shellRef.current) {
      const measured = Math.ceil(shellRef.current.getBoundingClientRect().height);
      if (measured >= 62 && measured <= windowMetrics.maxHeight) {
        targetHeight = menuOpen ? Math.max(targetHeight, measured) : measured;
      }
    }
    if (menuOpen && shellRef.current) {
      const flyout = shellRef.current.querySelector<HTMLElement>(".win11-flyout-menu");
      if (flyout) {
        const flyoutBottom = Math.ceil(flyout.getBoundingClientRect().bottom + 20);
        targetHeight = Math.min(windowMetrics.maxHeight, Math.max(targetHeight, flyoutBottom));
      }
    }
    syncWindowHeight(targetHeight);
  }, [
    bootstrapped,
    mode,
    hasQuery,
    displayedItems.length,
    menuOpen,
    expandedHeight,
    windowMetrics,
    syncWindowHeight,
  ]);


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
    loadRecent,
    runSearch,
    syncWindowHeight,
    checkNewClipboard,
    flashStatus,
    setPluginInputImmediate,
    scheduleInputFocus,
  });


  const handleToggleMainPin = useCallback(async () => {
    const next = !mainPinned;
    try {
      const applied = await invoke<boolean>("set_main_window_pinned", {
        pinned: next,
      });
      userPinnedRef.current = applied;
      setMainPinned(applied);
      flashStatus(applied ? "已钉在前台" : "已取消钉住");
    } catch (err) {
      flashStatus(`切换钉住状态失败：${String(err)}`);
    }
  }, [mainPinned, flashStatus]);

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

  const exitPluginMode = useCallback(() => {
    unpinAndResetPinnedPlugin();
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
      runSearch(
        attached.kind === "text" ? attached.text : "",
        true,
        attached
      );
    }
    scheduleInputFocus();
  }, [loadRecent, runSearch, unpinAndResetPinnedPlugin, setPluginInputImmediate]);
  exitPluginModeRef.current = exitPluginMode;

  const handleSplitClipboardAttachment = useCallback(() => {
    const attached = clipboardAttachmentRef.current;
    if (attached === null || attached.kind !== "text") return;
    const rawText = attached.text;
    const current = queryRef.current;
    const combined = current ? `${rawText} ${current}` : rawText;
    setClipboardAttachment(null);
    setQuery(combined);
    setCommittedQuery(combined);
    scheduleInputFocus({ caretPos: toDisplayText(combined).length });
  }, [scheduleInputFocus]);

  const handleClearClipboardAttachment = useCallback(() => {
    setClipboardAttachment(null);
    scheduleInputFocus();
  }, []);

  const executeItem = useCallback(
    async (id: string, matchedByRegex = false, asAdmin = false) => {
      const attached = clipboardAttachmentRef.current;
      try {
        const resp = await invoke<ExecuteResponse>("execute_item", { id, asAdmin });
        if (resp.openView === "store") {
          setMode("store");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "task-manager") {
          setMode("task-manager");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "settings") {
          setMode("settings");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "plugin" && resp.pluginSession) {
          const enterSeq = ++pluginEnterSeqRef.current;
          const seedPolicy = resp.pluginSession.seedInputFromAttachment ?? "none";
          const carryInput =
            attached !== null
              ? seedPolicy === "all"
                ? attached.kind === "text"
                  ? attached.text
                  : attached.kind === "files"
                  ? attached.files.map((f) => f.path).join("\n")
                  : attached.filePath ?? ""
                : seedPolicy === "text" && attached.kind === "text"
                ? attached.text
                : ""
              : matchedByRegex
              ? queryRef.current
              : "";
          const nextSession: PluginSession = attached
            ? {
                ...resp.pluginSession,
                enterSeq,
                attachment: attached,
                attachmentSeq: ++attachmentSeqRef.current,
              }
            : {
                ...resp.pluginSession,
                enterSeq,
              };
          setActivePlugin(nextSession);
          setMountedPlugins((prev) =>
            upsertMountedPlugin(prev, nextSession, enterSeq)
          );
          setMode("plugin");
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate(carryInput);
          scheduleInputFocus();
        } else if (resp.shouldHide) {
          setMode("search");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          setSearchResults([]);
          setSelectedIndex(0);
          loadRecent();
        } else {
          flashStatus(resp.message);
          loadRecent();
          if (queryRef.current.trim() || clipboardAttachmentRef.current !== null) {
            const cur = clipboardAttachmentRef.current;
            const eff =
              cur?.kind === "text" && queryRef.current.trim().length === 0
                ? cur.text
                : queryRef.current;
            runSearch(eff, cur !== null, cur);
          }
        }
      } catch (err) {
        flashStatus(`执行失败：${String(err)}`, 4000);
      }
    },
    [flashStatus, loadRecent, runSearch]
  );
  executeItemRef.current = executeItem;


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
        onChange={(val) => {
          if (isGlobalSearch) {
            setQuery(val);
            if (!isComposingRef.current) {
              setCommittedQuery(val);
            }
          } else if (mode === "plugin") {
            setPluginInput(val);
            const activeKey = getPluginSessionKey(activePluginRef.current);
            const cfg =
              (activeKey ? pluginInputConfigsRef.current[activeKey] : undefined) ??
              DEFAULT_PLUGIN_INPUT_CONFIG;
            if (!isComposingRef.current || cfg.emitDuringComposition) {
              schedulePluginInputCommit(val, activeKey);
            } else {
              clearPluginInputTimer();
            }
          } else {
            setPluginInput(val);
          }
        }}
        onCompositionChange={(composing, val) => {
          isComposingRef.current = composing;
          if (composing) {
            if (searchTimerRef.current !== null) {
              window.clearTimeout(searchTimerRef.current);
              searchTimerRef.current = null;
            }
            if (modeRef.current === "plugin") {
              const activeKey = getPluginSessionKey(activePluginRef.current);
              const cfg =
                (activeKey ? pluginInputConfigsRef.current[activeKey] : undefined) ??
                DEFAULT_PLUGIN_INPUT_CONFIG;
              if (!cfg.emitDuringComposition) {
                clearPluginInputTimer();
              }
            }
          } else if (isGlobalSearch) {
            setQuery(val);
            setCommittedQuery(val);
          } else if (modeRef.current === "plugin") {
            setPluginInput(val);
            schedulePluginInputCommit(
              val,
              getPluginSessionKey(activePluginRef.current)
            );
          }
        }}
        onPasteAttachment={handlePasteClipboardAttachment}
        onSplitClipboardAttachment={handleSplitClipboardAttachment}
        onClearClipboardAttachment={handleClearClipboardAttachment}
        onExitPlugin={exitPluginMode}
        onToggleMenu={() => setMenuOpen((prev) => !prev)}
        onCloseMenu={() => setMenuOpen(false)}
        onTogglePin={handleToggleMainPin}
        onOpenSettings={() => {
          if (modeRef.current === "plugin") unpinAndResetPinnedPlugin();
          setMode("settings");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
          void invoke("execute_item", { id: "cmd:settings" })
            .then(() => loadRecent())
            .catch(() => {});
        }}
        onOpenStore={() => {
          if (modeRef.current === "plugin") unpinAndResetPinnedPlugin();
          setMode("store");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
          void invoke("execute_item", { id: "cmd:plugin-store" })
            .then(() => loadRecent())
            .catch(() => {});
        }}
        onOpenTaskManager={() => {
          if (modeRef.current === "plugin") unpinAndResetPinnedPlugin();
          setMode("task-manager");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
          void invoke("execute_item", { id: "cmd:task-manager" })
            .then(() => loadRecent())
            .catch(() => {});
        }}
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
          <TaskManagerView filterQuery={pluginInput} />
        </Suspense>
      ) : mode === "store" ? (
        <Suspense fallback={<div className="empty-state"><span>正在加载插件商店...</span></div>}>
          <PluginStoreView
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
                syncWindowHeight(windowMetricsRef.current.defaultExpandedHeight, true);
              } catch (err) {
                flashStatus(String(err), 4000);
              }
            }}
            onConfigUpdated={(nextCfg) => setConfig(nextCfg)}
          />
        </Suspense>
      ) : mode === "plugin" && activePlugin ? (
        null
      ) : (
        <>
          {(hasQuery || recentItems.length > 0) && (
            <CompactTileGrid
              items={displayedItems}
              selectedIndex={selectedIndex}
              scrollable={Math.ceil(displayedItems.length / gridColumns) > MAX_VISIBLE_ROWS}
              onSelect={setSelectedIndex}
              onExecute={executeItem}
            />
          )}
        </>
      )}
      {/* LRU 内嵌插件保活池（稳定 DOM 顺序，最多保留 3 个高频插件实例，切回 0ms 瞬开且绝不移动 iframe） */}
      {mountedPlugins.map(({ key: sessionKey, session }) => {
        const isCurrent =
          mode === "plugin" &&
          activePlugin !== null &&
          getPluginSessionKey(activePlugin) === sessionKey;
        return (
          <div
            key={sessionKey}
            style={{
              display: isCurrent ? "flex" : "none",
              flex: 1,
              minHeight: 0,
              flexDirection: "column",
            }}
          >
            <PluginHostView
              ref={(handle) => {
                if (handle) {
                  pluginHostHandlesRef.current.set(sessionKey, handle);
                } else {
                  pluginHostHandlesRef.current.delete(sessionKey);
                }
              }}
              session={session}
              pluginInput={isCurrent ? committedPluginInput : ""}
              resolvedTheme={resolvedTheme}
              material={config.material || "mica"}
              active={isCurrent}
              mainWindowVisible={mainWindowVisible}
              onBack={exitPluginMode}
              onNotify={flashStatus}
              onSetInput={handlePluginSetInput}
              onFocusInput={handlePluginFocusInput}
              onBlurInput={handlePluginBlurInput}
              onSetInputPlaceholder={(ph) => {
                setPluginPlaceholders((prev) => {
                  const next = { ...prev };
                  if (ph) {
                    next[sessionKey] = ph;
                  } else {
                    delete next[sessionKey];
                  }
                  return next;
                });
              }}
              onConfigureInput={(patch: HostInputConfigPatch) => {
                setPluginInputConfigs((prev) => {
                  const cur = prev[sessionKey] ?? DEFAULT_PLUGIN_INPUT_CONFIG;
                  const nextCfg: PluginInputConfig = {
                    debounceMs:
                      patch.debounceMs === undefined
                        ? cur.debounceMs
                        : patch.debounceMs === null
                        ? DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS
                        : patch.debounceMs,
                    emitDuringComposition:
                      patch.emitDuringComposition === undefined
                        ? cur.emitDuringComposition
                        : patch.emitDuringComposition === null
                        ? false
                        : patch.emitDuringComposition,
                    forwardKeys:
                      patch.forwardKeys === undefined
                        ? cur.forwardKeys
                        : patch.forwardKeys === null
                        ? []
                        : patch.forwardKeys,
                  };
                  if (
                    cur.debounceMs === nextCfg.debounceMs &&
                    cur.emitDuringComposition === nextCfg.emitDuringComposition &&
                    sameForwardKeys(cur.forwardKeys, nextCfg.forwardKeys) &&
                    prev[sessionKey]
                  ) {
                    return prev;
                  }
                  return { ...prev, [sessionKey]: nextCfg };
                });
              }}
              onResizeHeight={(rawHeight, resizeMode) => {
                setPluginHeights((prev) => {
                  if (rawHeight === null) {
                    if (!(sessionKey in prev)) return prev;
                    const next = { ...prev };
                    delete next[sessionKey];
                    return next;
                  }
                  const rawContent =
                    resizeMode === "window" ? rawHeight - BAR_HEIGHT : rawHeight;
                  const clamped = Math.max(
                    MIN_PLUGIN_CONTENT_HEIGHT,
                    Math.min(maxPluginContentHeight, Math.ceil(rawContent))
                  );
                  const prevVal = prev[sessionKey];
                  if (
                    prevVal !== undefined &&
                    !(clamped === 0 && prevVal !== 0) &&
                    !(prevVal === 0 && clamped !== 0) &&
                    Math.abs(prevVal - clamped) <= 1
                  ) {
                    return prev;
                  }
                  return { ...prev, [sessionKey]: clamped };
                });
              }}
            />
          </div>
        );
      })}
    </div>
  );
}

export default App;
