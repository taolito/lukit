import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SearchBar } from "./components/SearchBar";
import { ResultList } from "./components/ResultList";
import type { ExecuteResponse, SearchResult } from "./types/search";

export function App() {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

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

  useEffect(() => {
    runSearch(query);
  }, [query, runSearch]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listen("lukit://window-shown", () => {
      inputRef.current?.focus();
      inputRef.current?.select();
      runSearch("");
      setQuery("");
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [runSearch]);

  const executeItem = useCallback(async (id: string) => {
    try {
      const resp = await invoke<ExecuteResponse>("execute_item", { id });
      if (resp.shouldHide) {
        setQuery("");
      }
    } catch (err) {
      console.error("[lukit] execute_item failed:", err);
    }
  }, []);

  const handleKeyDown = useCallback(
    async (e: React.KeyboardEvent) => {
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
      } else if (e.key === "Escape") {
        e.preventDefault();
        if (query.length > 0) {
          setQuery("");
        } else {
          await invoke("hide_window");
        }
      }
    },
    [results, selectedIndex, query, executeItem]
  );

  return (
    <div className="lukit-shell" onKeyDown={handleKeyDown}>
      <SearchBar query={query} inputRef={inputRef} onChange={setQuery} />
      <ResultList
        results={results}
        selectedIndex={selectedIndex}
        onSelect={setSelectedIndex}
        onExecute={executeItem}
      />
      <footer className="footer-bar">
        <span>Lukit · {results.length} 项匹配</span>
        <div className="footer-keys">
          <span>↑↓ 选择</span>
          <span>↵ 执行</span>
          <span>Esc 清空 / 隐藏</span>
        </div>
      </footer>
    </div>
  );
}

export default App;
