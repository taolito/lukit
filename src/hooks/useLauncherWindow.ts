import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { seedIconCache } from "../components/CompactTileGrid";
import { DEFAULT_CONFIG, type LukitConfig } from "../types/config";
import type { IndexStats, PluginSession, SearchResult } from "../types/search";
import { setHasAsyncInlineProviders } from "./useLauncherSearch";
import {
  applyAppearanceToRoot,
  BAR_HEIGHT,
  computeExpandedHeight,
  computeGridColumns,
  computeWindowHeight,
  DEFAULT_WINDOW_METRICS,
  MIN_PLUGIN_CONTENT_HEIGHT,
  type ActiveMode,
  type MainWindowMetrics,
} from "../utils/launcherLayout";

export interface UseLauncherWindowParams {
  mode: ActiveMode;
  modeRef: MutableRefObject<ActiveMode>;
  activePlugin: PluginSession | null;
  pluginHeights: Record<string, number>;
  menuOpen: boolean;
  hasQuery: boolean;
  searchResultsCount: number;
  recentItemsCount: number;
  shellRef: MutableRefObject<HTMLDivElement | null>;
  inputRef: MutableRefObject<HTMLInputElement | null>;
  userPinnedRef: MutableRefObject<boolean>;
  setRecentItems: Dispatch<SetStateAction<SearchResult[]>>;
  loadRecent: () => Promise<void>;
  checkNewClipboard: () => Promise<void>;
  flashStatus: (msg: string, ms?: number) => boolean;
}

export function useLauncherWindow({
  mode,
  modeRef,
  activePlugin,
  pluginHeights,
  menuOpen,
  hasQuery,
  searchResultsCount,
  recentItemsCount,
  shellRef,
  inputRef,
  userPinnedRef,
  setRecentItems,
  loadRecent,
  checkNewClipboard,
  flashStatus,
}: UseLauncherWindowParams) {
  const [config, setConfig] = useState<LukitConfig>(DEFAULT_CONFIG);
  const [resolvedTheme, setResolvedTheme] = useState<"dark" | "light">("dark");
  const [windowMetrics, setWindowMetrics] = useState<MainWindowMetrics>(
    DEFAULT_WINDOW_METRICS
  );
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
  const [mainPinned, setMainPinned] = useState(false);
  const [appCount, setAppCount] = useState<number>(0);
  const [dataRoot, setDataRoot] = useState<string>("~/.lukit");
  const [bootstrapped, setBootstrapped] = useState(false);

  const configRef = useRef<LukitConfig>(config);
  configRef.current = config;
  const lastHeightRef = useRef<number>(187);
  const resizeRafRef = useRef<number | null>(null);
  const resizeSeqRef = useRef<number>(0);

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

  const refreshStats = useCallback(async () => {
    try {
      const stats = await invoke<IndexStats>("get_index_stats");
      setAppCount(stats.appCount);
      setDataRoot(stats.dataRoot);
      setHasAsyncInlineProviders(Boolean(stats.hasAsyncInlineProviders));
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
        setHasAsyncInlineProviders(
          Boolean(boot.indexStats.hasAsyncInlineProviders)
        );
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
    };
  }, [loadRecent, refreshStats, checkNewClipboard, setRecentItems]);

  useEffect(() => {
    setResolvedTheme(applyAppearanceToRoot(config));
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => setResolvedTheme(applyAppearanceToRoot(config));
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [config]);

  useEffect(() => {
    const onWindowFocus = () => {
      if (
        modeRef.current === "search" &&
        document.activeElement !== inputRef.current
      ) {
        inputRef.current?.focus();
      }
    };
    window.addEventListener("focus", onWindowFocus);
    return () => window.removeEventListener("focus", onWindowFocus);
  }, [inputRef, modeRef]);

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
  }, [mainPinned, flashStatus, userPinnedRef]);

  const expandedHeight = useMemo(
    () =>
      computeExpandedHeight(mode, activePlugin, pluginHeights, windowMetrics),
    [mode, activePlugin, pluginHeights, windowMetrics]
  );

  const displayedItemsCount = hasQuery
    ? searchResultsCount
    : Math.min(recentItemsCount, adaptiveRecentCount);

  // 确定性一步到位调整窗口高度：自适应搜索态优先贴合 .lukit-shell 实际渲染高度，插件态按 lukit:resize 动态伸缩；
  // 下拉菜单展开时同步测量浮层实际底边（含阴影余量），确保 Win32 SetWindowRgn 完整覆盖不裁切
  useLayoutEffect(() => {
    if (!bootstrapped) return;
    let targetHeight = computeWindowHeight(
      mode,
      hasQuery,
      displayedItemsCount,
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
      const flyout =
        shellRef.current.querySelector<HTMLElement>(".win11-flyout-menu");
      if (flyout) {
        const flyoutBottom = Math.ceil(
          flyout.getBoundingClientRect().bottom + 20
        );
        targetHeight = Math.min(
          windowMetrics.maxHeight,
          Math.max(targetHeight, flyoutBottom)
        );
      }
    }
    syncWindowHeight(targetHeight);
  }, [
    bootstrapped,
    mode,
    hasQuery,
    displayedItemsCount,
    menuOpen,
    expandedHeight,
    windowMetrics,
    shellRef,
    syncWindowHeight,
  ]);

  return {
    config,
    setConfig,
    configRef,
    resolvedTheme,
    windowMetrics,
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
  };
}
