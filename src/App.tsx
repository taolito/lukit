import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SearchBar } from "./components/SearchBar";
import { ResultList } from "./components/ResultList";
import { PluginStoreView } from "./components/PluginStoreView";
import { PluginHostView } from "./components/PluginHostView";
import type {
  ExecuteResponse,
  IndexStats,
  PluginSession,
  SearchResult,
} from "./types/search";

type ActiveView = "search" | "store" | "plugin";

export function App() {
  const [view, setView] = useState<ActiveView>("search");
  const [activePlugin, setActivePlugin] = useState<PluginSession | null>(null);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [appCount, setAppCount] = useState<number>(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const queryRef = useRef(query);
  queryRef.current = query;

  const runSearch = useCallback(async (q: string) => {
    try {
      const list = await invoke<SearchResult[]>("search_items", {
        query: q,
        limit: 12,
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
    } catch (err) {
      console.error("[lukit] get_index_stats failed:", err);
    }
  }, []);

  useEffect(() => {
    runSearch(query);
  }, [query, runSearch]);

  useEffect(() => {
    refreshStats();
  }, [refreshStats]);

  useEffect(() => {
    let unlistenShown: (() => void) | undefined;
    let unlistenIndex: (() => void) | undefined;

    listen("lukit://window-shown", () => {
      setView("search");
      setActivePlugin(null);
      setStatusMessage(null);
      setQuery("");
      runSearch("");
      window.setTimeout(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      }, 0);
    }).then((fn) => {
      unlistenShown = fn;
    });

    listen<number>("lukit://index-updated", (event) => {
      setAppCount(event.payload);
      setStatusMessage(`已更新索引 · ${event.payload} 个本地应用`);
      runSearch(queryRef.current);
      window.setTimeout(() => setStatusMessage(null), 2600);
    }).then((fn) => {
      unlistenIndex = fn;
    });

    return () => {
      unlistenShown?.();
      unlistenIndex?.();
    };
  }, [runSearch]);

  const executeItem = useCallback(async (id: string) => {
    try {
      const resp = await invoke<ExecuteResponse>("execute_item", { id });
      if (resp.openView === "store") {
        setView("store");
        setActivePlugin(null);
        setStatusMessage(null);
      } else if (resp.openView === "plugin" && resp.pluginSession) {
        setActivePlugin(resp.pluginSession);
        setView("plugin");
        setStatusMessage(null);
      } else if (resp.shouldHide) {
        setQuery("");
        setStatusMessage(null);
      } else {
        setStatusMessage(resp.message);
      }
    } catch (err) {
      setStatusMessage(`执行失败：${String(err)}`);
    }
  }, []);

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

      if (view !== "search") return;

      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          results.length === 0 ? 0 : (prev + 1) % results.length
        );
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          results.length === 0
            ? 0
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
    [view, results, selectedIndex, query, executeItem, returnToSearch]
  );

  return (
    <div className="lukit-shell" onKeyDown={handleKeyDown}>
      {view === "store" ? (
        <PluginStoreView onBack={returnToSearch} />
      ) : view === "plugin" && activePlugin ? (
        <PluginHostView session={activePlugin} onBack={returnToSearch} />
      ) : (
        <>
          <SearchBar query={query} inputRef={inputRef} onChange={setQuery} />
          <ResultList
            results={results}
            selectedIndex={selectedIndex}
            onSelect={setSelectedIndex}
            onExecute={executeItem}
          />
        </>
      )}
      <footer className="footer-bar">
        <span>
          {statusMessage ??
            (view === "plugin" && activePlugin
              ? `沙箱协议 · ${activePlugin.entryUrl}`
              : `Lukit · ${results.length} 项匹配 · 已索引 ${appCount} 个应用`)}
        </span>
        <div className="footer-keys">
          {view !== "search" ? (
            <span>Esc 返回搜索</span>
          ) : (
            <>
              <span>↑↓ 选择</span>
              <span>↵ 执行</span>
              <span>Esc 清空 / 隐藏</span>
            </>
          )}
        </div>
      </footer>
    </div>
  );
}

export default App;
