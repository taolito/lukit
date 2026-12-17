import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SearchBar } from "./components/SearchBar";
import { ResultList } from "./components/ResultList";
import { PluginStoreView } from "./components/PluginStoreView";
import { PluginHostView } from "./components/PluginHostView";
import { SettingsView } from "./components/SettingsView";
import type { LukitConfig } from "./types/config";
import type {
  ExecuteResponse,
  IndexStats,
  PluginSession,
  SearchResult,
} from "./types/search";

type ActiveView = "search" | "store" | "plugin" | "settings";

const GRID_COLUMNS = 5;
const COMPACT_HEIGHT = 76;
const SUBVIEW_HEIGHT = 500;
const MAX_SEARCH_HEIGHT = 508;

const DEFAULT_CONFIG: LukitConfig = {
  shortcut: "Alt+Space",
  theme: "system",
  colorScheme: "indigo",
  window: { width: 680, height: 480, hideOnBlur: true },
};

function applyThemeToRoot(cfg: LukitConfig) {
  const root = document.documentElement;
  root.setAttribute("data-scheme", cfg.colorScheme || "indigo");
  const prefersDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  const resolved =
    cfg.theme === "system" ? (prefersDark ? "dark" : "light") : cfg.theme;
  root.setAttribute("data-resolved-theme", resolved);
}

export function App() {
  const [view, setView] = useState<ActiveView>("search");
  const [activePlugin, setActivePlugin] = useState<PluginSession | null>(null);
  const [config, setConfig] = useState<LukitConfig>(DEFAULT_CONFIG);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [appCount, setAppCount] = useState<number>(0);
  const [dataRoot, setDataRoot] = useState<string>("~/.lukit");
  const shellRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const queryRef = useRef(query);
  const noticeTimerRef = useRef<number | null>(null);
  const lastHeightRef = useRef<number>(0);
  queryRef.current = query;

  const hasQuery = query.trim().length > 0;
  const showSearchPanel = view === "search" && hasQuery;
  const showFooter = view !== "search" || hasQuery || Boolean(statusMessage);

  const syncWindowHeight = useCallback((height: number, force = false) => {
    const rounded = Math.ceil(height);
    if (!force && Math.abs(rounded - lastHeightRef.current) < 2) return;
    lastHeightRef.current = rounded;
    invoke("resize_window", { height: rounded }).catch(() => {});
  }, []);

  const flashStatus = useCallback((msg: string, ms = 3000) => {
    setStatusMessage(msg);
    if (noticeTimerRef.current !== null) {
      window.clearTimeout(noticeTimerRef.current);
    }
    noticeTimerRef.current = window.setTimeout(() => {
      setStatusMessage(null);
      noticeTimerRef.current = null;
    }, ms);
  }, []);

  const runSearch = useCallback(async (q: string) => {
    if (!q.trim()) {
      setResults([]);
      setSelectedIndex(0);
      return;
    }
    try {
      const list = await invoke<SearchResult[]>("search_items", {
        query: q,
        limit: 25,
      });
      setResults(list);
      setSelectedIndex(0);
    } catch (err) {
      console.error("[lukit] search_items failed:", err);
    }
  }, []);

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
    invoke<LukitConfig>("get_config")
      .then((cfg) => {
        setConfig(cfg);
        applyThemeToRoot(cfg);
      })
      .catch(() => applyThemeToRoot(DEFAULT_CONFIG));
  }, []);

  useEffect(() => {
    applyThemeToRoot(config);
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyThemeToRoot(config);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [config]);

  const handleUpdateConfig = useCallback(
    async (next: LukitConfig) => {
      setConfig(next);
      applyThemeToRoot(next);
      try {
        const saved = await invoke<LukitConfig>("update_config", {
          config: next,
        });
        setConfig(saved);
      } catch (err) {
        flashStatus(`保存设置失败：${String(err)}`);
      }
    },
    [flashStatus]
  );

  useEffect(() => {
    runSearch(query);
  }, [query, runSearch]);

  useEffect(() => {
    refreshStats();
  }, [refreshStats]);

  // 监听壳体自然高度变化并同步到原生窗口，彻底解决初次搜索时下方内容被裁剪的问题
  useEffect(() => {
    if (view !== "search") {
      syncWindowHeight(SUBVIEW_HEIGHT);
      return;
    }
    if (!hasQuery && !statusMessage) {
      syncWindowHeight(COMPACT_HEIGHT);
      return;
    }

    const measureAndResize = () => {
      const el = shellRef.current;
      if (!el) return;
      const natural = Math.max(el.scrollHeight, el.getBoundingClientRect().height);
      const target = Math.min(
        MAX_SEARCH_HEIGHT,
        Math.max(COMPACT_HEIGHT, Math.ceil(natural) + 2)
      );
      syncWindowHeight(target);
    };

    const raf = window.requestAnimationFrame(measureAndResize);
    const el = shellRef.current;
    let observer: ResizeObserver | undefined;
    if (el && typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(measureAndResize);
      observer.observe(el);
    }

    return () => {
      window.cancelAnimationFrame(raf);
      observer?.disconnect();
    };
  }, [view, hasQuery, results.length, statusMessage, syncWindowHeight]);

  useEffect(() => {
    let unlistenShown: (() => void) | undefined;
    let unlistenIndex: (() => void) | undefined;
    let unlistenOpenView: (() => void) | undefined;

    listen("lukit://window-shown", () => {
      setView("search");
      setActivePlugin(null);
      setStatusMessage(null);
      setQuery("");
      setResults([]);
      syncWindowHeight(COMPACT_HEIGHT, true);
      window.setTimeout(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      }, 0);
    }).then((fn) => {
      unlistenShown = fn;
    });

    listen<string>("lukit://open-view", (event) => {
      if (event.payload === "settings") {
        setView("settings");
        setActivePlugin(null);
        syncWindowHeight(SUBVIEW_HEIGHT, true);
      } else if (event.payload === "store") {
        setView("store");
        setActivePlugin(null);
        syncWindowHeight(SUBVIEW_HEIGHT, true);
      }
    }).then((fn) => {
      unlistenOpenView = fn;
    });

    listen<number>("lukit://index-updated", (event) => {
      setAppCount(event.payload);
      if (queryRef.current.trim()) {
        runSearch(queryRef.current);
      }
    }).then((fn) => {
      unlistenIndex = fn;
    });

    return () => {
      unlistenShown?.();
      unlistenIndex?.();
      unlistenOpenView?.();
    };
  }, [runSearch, syncWindowHeight]);

  const executeItem = useCallback(
    async (id: string) => {
      if (id === "cmd:rescan-apps") {
        setStatusMessage("正在扫描本地应用...");
      }
      try {
        const resp = await invoke<ExecuteResponse>("execute_item", { id });
        if (resp.openView === "store") {
          setView("store");
          setActivePlugin(null);
          setStatusMessage(null);
        } else if (resp.openView === "settings") {
          setView("settings");
          setActivePlugin(null);
          setStatusMessage(null);
        } else if (resp.openView === "plugin" && resp.pluginSession) {
          setActivePlugin(resp.pluginSession);
          setView("plugin");
          setStatusMessage(null);
        } else if (resp.shouldHide) {
          setQuery("");
          setResults([]);
          setStatusMessage(null);
        } else {
          flashStatus(resp.message);
          runSearch(queryRef.current);
        }
      } catch (err) {
        flashStatus(`执行失败：${String(err)}`, 4500);
      }
    },
    [flashStatus, runSearch]
  );

  const returnToSearch = useCallback(() => {
    setView("search");
    setActivePlugin(null);
    runSearch(queryRef.current);
    window.setTimeout(() => inputRef.current?.focus(), 0);
  }, [runSearch]);

  const handleKeyDown = useCallback(
    async (e: React.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (view !== "search") {
          returnToSearch();
        } else if (query.length > 0) {
          setQuery("");
        } else {
          await invoke("hide_window");
        }
        return;
      }

      if (view !== "search" || !hasQuery || results.length === 0) return;

      if (e.key === "ArrowRight") {
        e.preventDefault();
        setSelectedIndex((prev) => (prev + 1) % results.length);
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        setSelectedIndex((prev) => (prev - 1 + results.length) % results.length);
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev + GRID_COLUMNS < results.length
            ? prev + GRID_COLUMNS
            : (prev + 1) % results.length
        );
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev >= GRID_COLUMNS
            ? prev - GRID_COLUMNS
            : (prev - 1 + results.length) % results.length
        );
      } else if (e.key === "Enter") {
        e.preventDefault();
        const target = results[selectedIndex];
        if (target) {
          await executeItem(target.item.id);
        }
      }
    },
    [view, hasQuery, results, selectedIndex, query, executeItem, returnToSearch]
  );

  const selectedItem = results[selectedIndex]?.item;
  const isCompactSearch = view === "search" && !hasQuery && !statusMessage;

  return (
    <div
      ref={shellRef}
      className={`lukit-shell ${
        view !== "search"
          ? "is-full"
          : isCompactSearch
          ? "is-compact"
          : "is-adaptive"
      }`}
      onKeyDown={handleKeyDown}
    >
      {view === "store" ? (
        <PluginStoreView onBack={returnToSearch} />
      ) : view === "settings" ? (
        <SettingsView
          config={config}
          appCount={appCount}
          dataRoot={dataRoot}
          onUpdateConfig={handleUpdateConfig}
          onRescanned={(count) => {
            setAppCount(count);
            runSearch(queryRef.current);
          }}
          onBack={returnToSearch}
        />
      ) : view === "plugin" && activePlugin ? (
        <PluginHostView session={activePlugin} onBack={returnToSearch} />
      ) : (
        <>
          <SearchBar
            query={query}
            compact={isCompactSearch}
            inputRef={inputRef}
            onChange={setQuery}
            onOpenStore={() => setView("store")}
            onOpenSettings={() => setView("settings")}
          />
          {showSearchPanel && (
            <ResultList
              results={results}
              selectedIndex={selectedIndex}
              onSelect={setSelectedIndex}
              onExecute={executeItem}
            />
          )}
        </>
      )}
      {showFooter && (
        <footer className="footer-bar">
          <span className="footer-status">
            {statusMessage ??
              (view === "plugin" && activePlugin
                ? `沙箱协议 · ${activePlugin.entryUrl}`
                : selectedItem
                ? `${selectedItem.title}${
                    selectedItem.subtitle ? ` · ${selectedItem.subtitle}` : ""
                  }`
                : `Lukit · ${results.length} 项匹配 · 已索引 ${appCount} 个应用`)}
          </span>
          <div className="footer-keys">
            {view !== "search" ? (
              <span>Esc 返回搜索</span>
            ) : (
              <>
                <span>←↑↓→ 选择</span>
                <span>↵ 打开</span>
                <span>Esc 清空</span>
              </>
            )}
          </div>
        </footer>
      )}
    </div>
  );
}

export default App;
