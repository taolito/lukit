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
import { listen } from "@tauri-apps/api/event";
import { SearchBar, type DockedPluginInfo } from "./components/SearchBar";
import { toDisplayText } from "./utils/whitespaceText";
import { CompactTileGrid, seedIconCache, trimIconCache } from "./components/CompactTileGrid";
import {
  PluginHostView,
  type HostForwardKey,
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

function toSearchAttachmentContext(att: ClipboardAttachment | null) {
  if (!att || att.kind === "text") return null;
  if (att.kind === "image") return { kind: "image" as const };
  return { kind: "files" as const, files: att.files };
}

type ActiveMode = "search" | "settings" | "store" | "task-manager" | "plugin";

const GRID_COLUMNS = 7;
const BAR_HEIGHT = 64;
const EXPANDED_PLUGIN_HEIGHT = 492;
const MIN_PLUGIN_CONTENT_HEIGHT = 0;
const MAX_WINDOW_HEIGHT = 640;
const MAX_PLUGIN_CONTENT_HEIGHT = MAX_WINDOW_HEIGHT - BAR_HEIGHT;
const DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS = 180;
const MAX_VISIBLE_ROWS = 3;

interface PluginInputConfig {
  debounceMs: number;
  emitDuringComposition: boolean;
  forwardKeys: HostForwardKey[];
}

const DEFAULT_PLUGIN_INPUT_CONFIG: PluginInputConfig = {
  debounceMs: DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS,
  emitDuringComposition: false,
  forwardKeys: [],
};

function sameForwardKeys(a: readonly HostForwardKey[], b: readonly HostForwardKey[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function getPluginSessionKey(session: PluginSession | null): string | null {
  return session ? `${session.pluginId}::${session.entryUrl}` : null;
}

function computeExpandedHeight(mode: ActiveMode, activePlugin: PluginSession | null, pluginHeights: Record<string, number>): number {
  if (mode === "plugin" && activePlugin) {
    const key = getPluginSessionKey(activePlugin);
    const customContent = key ? pluginHeights[key] : undefined;
    if (typeof customContent === "number" && Number.isFinite(customContent)) {
      return Math.max(
        BAR_HEIGHT + MIN_PLUGIN_CONTENT_HEIGHT,
        Math.min(MAX_WINDOW_HEIGHT, Math.ceil(BAR_HEIGHT + customContent))
      );
    }
  }
  return EXPANDED_PLUGIN_HEIGHT;
}

function resolveThemeMode(theme: LukitConfig["theme"]): "dark" | "light" {
  if (theme === "light") return "light";
  if (theme === "dark") return "dark";
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

function applyAppearanceToRoot(cfg: LukitConfig): "dark" | "light" {
  const root = document.documentElement;
  const resolved = resolveThemeMode(cfg.theme);
  root.setAttribute("data-resolved-theme", resolved);
  root.setAttribute("data-material", cfg.material || "mica");
  return resolved;
}

/**
 * 按当前内容状态直接算出精确目标高度，单次同步窗口大小，彻底消除缓慢拉长感
 */
function computeWindowHeight(
  mode: ActiveMode,
  hasQuery: boolean,
  itemCount: number,
  menuOpen: boolean,
  expandedHeight: number = EXPANDED_PLUGIN_HEIGHT
): number {
  if (mode !== "search") {
    return Math.max(expandedHeight, menuOpen ? 216 : 0);
  }
  if (!hasQuery && itemCount === 0) {
    return Math.max(BAR_HEIGHT, menuOpen ? 216 : 0);
  }
  if (hasQuery && itemCount === 0) {
    return BAR_HEIGHT + 92;
  }
  const rows = Math.min(MAX_VISIBLE_ROWS, Math.ceil(itemCount / GRID_COLUMNS));
  const sectionPadding = 26;
  // 760px 宽下 7 列 8px 间距，每格严格 1:1 正方形约为 97px × 97px
  const gridHeight = rows * 97 + Math.max(0, rows - 1) * 8;
  return BAR_HEIGHT + sectionPadding + gridHeight;
}

export function App() {
  const [mode, setMode] = useState<ActiveMode>("search");
  const [activePlugin, setActivePlugin] = useState<PluginSession | null>(null);
  const [mainWindowVisible, setMainWindowVisible] = useState<boolean>(true);
  const pluginReturnModeRef = useRef<"search" | "store">("search");
  const pluginEnterSeqRef = useRef(0);
  const [mountedPlugins, setMountedPlugins] = useState<PluginSession[]>([]);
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
  const [adaptiveRecentCount, setAdaptiveRecentCount] = useState<number>(() => {
    const w = typeof window !== "undefined" ? window.innerWidth : 760;
    return Math.max(4, Math.min(14, Math.floor((w - 28 + 8) / (92 + 8))));
  });

  useEffect(() => {
    const updateCols = () => {
      const w = window.innerWidth || 760;
      setAdaptiveRecentCount(
        Math.max(4, Math.min(14, Math.floor((w - 28 + 8) / (92 + 8))))
      );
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
        name: "偏好设置",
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
        name: "任务管理器",
        iconKind: "settings",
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
    () => computeExpandedHeight(mode, activePlugin, pluginHeights),
    [mode, activePlugin, pluginHeights]
  );

  // 确定性一步到位调整窗口高度：自适应搜索态优先贴合 .lukit-shell 实际渲染高度，插件态按 lukit:resize 动态伸缩
  useLayoutEffect(() => {
    if (!bootstrapped) return;
    const estimated = computeWindowHeight(
      mode,
      hasQuery,
      displayedItems.length,
      menuOpen,
      expandedHeight
    );
    if (mode === "search" && !menuOpen && shellRef.current) {
      const measured = Math.ceil(shellRef.current.getBoundingClientRect().height);
      if (measured >= 62 && measured <= MAX_WINDOW_HEIGHT) {
        syncWindowHeight(measured);
        return;
      }
    }
    syncWindowHeight(estimated);
  }, [
    bootstrapped,
    mode,
    hasQuery,
    displayedItems.length,
    menuOpen,
    expandedHeight,
    syncWindowHeight,
  ]);

  useEffect(() => {
    let unlistenShown: (() => void) | undefined;
    let unlistenHidden: (() => void) | undefined;
    let unlistenIndex: (() => void) | undefined;
    let unlistenOpenView: (() => void) | undefined;
    let unlistenOpenPlugin: (() => void) | undefined;
    let unlistenExitPlugin: (() => void) | undefined;
    let unlistenAutoSync: (() => void) | undefined;

    listen<number>("lukit://window-shown", (event) => {
      setMainWindowVisible(true);
      const elapsedMs = typeof event.payload === "number" ? event.payload : Number.MAX_SAFE_INTEGER;
      const retentionSec = configRef.current.window?.viewRetentionSeconds ?? 30;
      const retentionMs = retentionSec * 1000;

      // 在保留时长内重新唤起，维持当前打开的插件 / 设置 / 商店页面及插件动态高度；超时后恢复默认搜索框
      if (modeRef.current !== "search" && retentionMs > 0 && elapsedMs < retentionMs) {
        setMenuOpen(false);
        const retainedHeight = computeExpandedHeight(modeRef.current, activePluginRef.current, pluginHeightsRef.current);
        syncWindowHeight(retainedHeight, true);
        if (modeRef.current !== "plugin") {
          scheduleInputFocus();
        }
        return;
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
    }).then((fn) => {
      unlistenShown = fn;
    });

    listen("lukit://window-hidden", () => {
      setMainWindowVisible(false);
      setMenuOpen(false);
      if (modeRef.current === "search") {
        setSearchActive(false);
        setSearchResults([]);
      }
      trimIconCache();
    }).then((fn) => {
      unlistenHidden = fn;
    });

    listen<string>("lukit://open-view", (event) => {
      setMainWindowVisible(true);
      if (event.payload === "settings") {
        setMode("settings");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(EXPANDED_PLUGIN_HEIGHT, true);
        scheduleInputFocus();
      } else if (event.payload === "store") {
        setMode("store");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(EXPANDED_PLUGIN_HEIGHT, true);
        scheduleInputFocus();
      } else if (event.payload === "task-manager") {
        setMode("task-manager");
        setActivePlugin(null);
        setPluginInputImmediate("");
        syncWindowHeight(EXPANDED_PLUGIN_HEIGHT, true);
        scheduleInputFocus();
      }
    }).then((fn) => {
      unlistenOpenView = fn;
    });

    listen<{
      pluginId: string;
      featureCode?: string;
      route?: string | null;
      params?: unknown;
    }>(
      "lukit://open-plugin",
      (event) => {
        setMainWindowVisible(true);
        if (!event.payload?.pluginId) return;
        const { pluginId, featureCode, route, params } = event.payload;
        if (featureCode === "__settings__") {
          invoke<PluginSession>("open_plugin_settings_page", { pluginId })
            .then((session) => {
              const nextSession: PluginSession = {
                ...session,
                enterSeq: ++pluginEnterSeqRef.current,
              };
              pluginReturnModeRef.current = "search";
              setActivePlugin(nextSession);
              setMountedPlugins((prev) => {
                const key = `${nextSession.pluginId}::${nextSession.entryUrl}`;
                const filtered = prev.filter(
                  (p) => `${p.pluginId}::${p.entryUrl}` !== key
                );
                return [nextSession, ...filtered].slice(0, 3);
              });
              setPluginInputImmediate("");
              setMode("plugin");
              syncWindowHeight(EXPANDED_PLUGIN_HEIGHT, true);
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
              prev.map((p) =>
                p.pluginId === pluginId
                  ? { ...p, route: route ?? null, routeParams: params, routeSeq: seq }
                  : p
              )
            );
          }
        });
      }
    ).then((fn) => {
      unlistenOpenPlugin = fn;
    });

    listen<number>("lukit://index-updated", (event) => {
      setAppCount(event.payload);
      loadRecent();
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
    }).then((fn) => {
      unlistenIndex = fn;
    });

    listen("lukit://exit-plugin", () => {
      if (modeRef.current !== "search") {
        exitPluginModeRef.current();
      }
    }).then((fn) => {
      unlistenExitPlugin = fn;
    });

    let unlistenPluginInvalidated: (() => void) | undefined;
    listen<string>("lukit://plugin-invalidated", (event) => {
      const targetId = event.payload;
      if (!targetId) return;
      const prefix = `${targetId}::`;
      setMountedPlugins((prev) =>
        prev.filter((p) => p.pluginId !== targetId)
      );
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
    }).then((fn) => {
      unlistenPluginInvalidated = fn;
    });

    let unlistenLaunchErr: (() => void) | undefined;
    listen<string>("lukit://launch-error", (event) => {
      if (event.payload) {
        flashStatus(event.payload, 4000);
      }
    }).then((fn) => {
      unlistenLaunchErr = fn;
    });

    let unlistenSyncNotice: (() => void) | undefined;
    listen<LukitConfig>("lukit:auto-sync-completed", (event) => {
      if (event.payload) {
        setConfig(event.payload);
        loadRecent();
      }
    }).then((fn) => {
      unlistenAutoSync = fn;
    });
    let unlistenConfigUpdated: (() => void) | undefined;
    let unlistenMainPinned: (() => void) | undefined;
    listen<string>("lukit:sync-notice", (event) => {
      if (event.payload) {
        flashStatus(event.payload, 5000);
      }
    }).then((fn) => {
      unlistenSyncNotice = fn;
    });
    listen<LukitConfig>("lukit:config-updated", (event) => {
      if (event.payload) {
        setConfig(event.payload);
      }
    }).then((fn) => {
      unlistenConfigUpdated = fn;
    });
    listen<boolean>("lukit://main-pinned-changed", (event) => {
      const next = Boolean(event.payload);
      setMainPinned(next);
      if (!next) {
        userPinnedRef.current = false;
      }
    }).then((fn) => {
      unlistenMainPinned = fn;
    });

    return () => {
      unlistenShown?.();
      unlistenHidden?.();
      unlistenIndex?.();
      unlistenOpenView?.();
      unlistenOpenPlugin?.();
      unlistenExitPlugin?.();
      unlistenPluginInvalidated?.();
      unlistenLaunchErr?.();
      unlistenAutoSync?.();
      unlistenSyncNotice?.();
      unlistenConfigUpdated?.();
      unlistenMainPinned?.();
    };
  }, [loadRecent, runSearch, syncWindowHeight, checkNewClipboard, flashStatus, setPluginInputImmediate]);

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
          return prev.filter(
            (p) => `${p.pluginId}::${p.entryUrl}` !== exitingKey
          );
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
          setMountedPlugins((prev) => {
            const key = `${nextSession.pluginId}::${nextSession.entryUrl}`;
            const filtered = prev.filter(
              (p) => `${p.pluginId}::${p.entryUrl}` !== key
            );
            return [nextSession, ...filtered].slice(0, 3);
          });
          setMode("plugin");
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate(carryInput);
          scheduleInputFocus();
        } else if (resp.shouldHide) {
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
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

  // 全局 window 键盘监听：确保点击设置/商店下方任意非输入区域后，按 Esc 依然能立即退出
  useEffect(() => {
    const onGlobalKeyDown = async (e: KeyboardEvent) => {
      if (document.body.dataset.recordingHotkey === "true") {
        return;
      }
      // 中文等输入法正在拼写选词时，不拦截方向键、回车或 Esc，交由输入法候选框处理
      if (isComposingRef.current || e.isComposing || e.keyCode === 229) {
        return;
      }

      if (e.key === "Escape") {
        e.preventDefault();
        if (menuOpen) {
          setMenuOpen(false);
        } else if (mode !== "search") {
          exitPluginMode();
        } else if (query.length > 0 || clipboardAttachment !== null) {
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setSelectedIndex(0);
        } else {
          await invoke("hide_window");
        }
        return;
      }

      if (mode !== "search" || displayedItems.length === 0) return;

      if (e.key === "ArrowRight") {
        e.preventDefault();
        setSelectedIndex((prev) => (prev + 1) % displayedItems.length);
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        setSelectedIndex(
          (prev) => (prev - 1 + displayedItems.length) % displayedItems.length
        );
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev + GRID_COLUMNS < displayedItems.length
            ? prev + GRID_COLUMNS
            : (prev + 1) % displayedItems.length
        );
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev >= GRID_COLUMNS
            ? prev - GRID_COLUMNS
            : (prev - 1 + displayedItems.length) % displayedItems.length
        );
      } else if (e.key === "Enter") {
        e.preventDefault();
        const target = displayedItems[selectedIndex];
        if (target) {
          await executeItem(
            target.item.id,
            Boolean(target.matchedByRegex || target.matchedByOver || target.matchedByAttachment),
            e.ctrlKey || e.metaKey
          );
        }
      }
    };

    window.addEventListener("keydown", onGlobalKeyDown);
    return () => window.removeEventListener("keydown", onGlobalKeyDown);
  }, [mode, menuOpen, displayedItems, selectedIndex, query, clipboardAttachment, executeItem, exitPluginMode, clearPluginInputTimer]);

  const handleSearchInputKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLInputElement>) => {
      if (modeRef.current !== "plugin" || !activePluginRef.current) return;
      if (document.body.dataset.recordingHotkey === "true") return;
      if (menuOpen) return;
      if (isComposingRef.current || e.nativeEvent.isComposing || e.keyCode === 229) {
        return;
      }

      const activeKey = getPluginSessionKey(activePluginRef.current);
      if (!activeKey) return;
      const hostHandle = pluginHostHandlesRef.current.get(activeKey);
      const modifiers = {
        ctrl: e.ctrlKey,
        meta: e.metaKey,
        shift: e.shiftKey,
        alt: e.altKey,
      };

      if (e.key === "Enter") {
        e.preventDefault();
        if (e.repeat) return;
        const currentVal = pluginInputRef.current;
        const hadPendingDebounce = pluginInputTimerRef.current !== null;
        if (hadPendingDebounce) {
          clearPluginInputTimer();
          setCommittedPluginInput(currentVal);
        }
        const seq = ++pluginSubmitSeqRef.current;
        hostHandle?.dispatchInputSubmit({
          value: currentVal,
          modifiers,
          seq,
          flushInput: hadPendingDebounce,
        });
        return;
      }

      const cfg =
        pluginInputConfigsRef.current[activeKey] ?? DEFAULT_PLUGIN_INPUT_CONFIG;
      if (cfg.forwardKeys.includes(e.key as HostForwardKey)) {
        e.preventDefault();
        hostHandle?.dispatchInputKeyDown({
          key: e.key as HostForwardKey,
          code: e.code,
          value: pluginInputRef.current,
          modifiers,
          repeat: e.repeat,
        });
      }
    },
    [menuOpen, clearPluginInputTimer]
  );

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
      className={`lukit-shell ${isGlobalSearch ? "is-adaptive" : "is-expanded"}`}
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
        <Suspense fallback={<div className="empty-state"><span>正在加载任务管理器...</span></div>}>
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
                const nextSession: PluginSession = {
                  ...session,
                  enterSeq: ++pluginEnterSeqRef.current,
                };
                pluginReturnModeRef.current = "store";
                setActivePlugin(nextSession);
                setMountedPlugins((prev) => {
                  const key = `${nextSession.pluginId}::${nextSession.entryUrl}`;
                  const filtered = prev.filter(
                    (p) => `${p.pluginId}::${p.entryUrl}` !== key
                  );
                  return [nextSession, ...filtered].slice(0, 3);
                });
                setPluginInputImmediate("");
                setMode("plugin");
                syncWindowHeight(EXPANDED_PLUGIN_HEIGHT, true);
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
              scrollable={Math.ceil(displayedItems.length / GRID_COLUMNS) > MAX_VISIBLE_ROWS}
              onSelect={setSelectedIndex}
              onExecute={executeItem}
            />
          )}
        </>
      )}
      {/* LRU 内嵌插件保活池（最多保留 3 个高频插件实例，切回 0ms 瞬开并保留草稿状态） */}
      {mountedPlugins.map((session) => {
        const sessionKey = `${session.pluginId}::${session.entryUrl}`;
        const isCurrent =
          mode === "plugin" &&
          activePlugin?.pluginId === session.pluginId &&
          activePlugin?.entryUrl === session.entryUrl;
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
                    Math.min(MAX_PLUGIN_CONTENT_HEIGHT, Math.ceil(rawContent))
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
