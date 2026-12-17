import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AppWindow,
  Braces,
  Briefcase,
  Code2,
  MessageCircle,
  Music,
  RefreshCw,
  Settings,
  Store,
  Terminal,
} from "lucide-react";
import type { ItemCategory, SearchResult } from "../types/search";

interface ResultListProps {
  results: SearchResult[];
  selectedIndex: number;
  onSelect: (index: number) => void;
  onExecute: (id: string) => void;
}

const CATEGORY_LABEL: Record<ItemCategory, string> = {
  app: "应用",
  plugin: "插件",
  command: "命令",
};

// 内存缓存：避免重复向后端请求同一应用的图标
const iconMemoryCache = new Map<string, string | null>();
const iconInFlight = new Set<string>();

function renderFallbackIcon(iconName: string) {
  const props = { size: 22, strokeWidth: 1.9 };
  switch (iconName) {
    case "code":
      return <Code2 {...props} />;
    case "message":
      return <MessageCircle {...props} />;
    case "terminal":
      return <Terminal {...props} />;
    case "music":
      return <Music {...props} />;
    case "briefcase":
      return <Briefcase {...props} />;
    case "braces":
      return <Braces {...props} />;
    case "store":
      return <Store {...props} />;
    case "settings":
      return <Settings {...props} />;
    case "refresh":
      return <RefreshCw {...props} />;
    default:
      return <AppWindow {...props} />;
  }
}

function renderHighlightedTitle(title: string, matchedIndices: number[]) {
  if (matchedIndices.length === 0) return title;
  const hitSet = new Set(matchedIndices);
  return Array.from(title).map((ch, idx) =>
    hitSet.has(idx) ? <mark key={idx}>{ch}</mark> : <span key={idx}>{ch}</span>
  );
}

export const ResultList: React.FC<ResultListProps> = ({
  results,
  selectedIndex,
  onSelect,
  onExecute,
}) => {
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const [, setIconTick] = useState(0);

  useEffect(() => {
    itemRefs.current[selectedIndex]?.scrollIntoView({ block: "nearest" });
  }, [selectedIndex]);

  useEffect(() => {
    let cancelled = false;
    const missing = results
      .filter((r) => r.item.category === "app" && r.item.exec)
      .map((r) => r.item.exec as string)
      .filter((exec) => !iconMemoryCache.has(exec) && !iconInFlight.has(exec));

    if (missing.length === 0) return;

    missing.forEach((exec) => {
      iconInFlight.add(exec);
      invoke<string | null>("get_app_icon", { exec })
        .then((dataUri) => {
          iconMemoryCache.set(exec, dataUri ?? null);
        })
        .catch(() => {
          iconMemoryCache.set(exec, null);
        })
        .finally(() => {
          iconInFlight.delete(exec);
          if (!cancelled) {
            setIconTick((n) => n + 1);
          }
        });
    });

    return () => {
      cancelled = true;
    };
  }, [results]);

  if (results.length === 0) {
    return (
      <div className="empty-state compact-empty">
        <span>未找到匹配项</span>
        <span style={{ fontSize: 12, opacity: 0.7 }}>
          试试输入应用名称、拼音首字母或英文缩写
        </span>
      </div>
    );
  }

  return (
    <main className="result-list" role="listbox">
      <div className="result-grid">
        {results.map((res, idx) => {
          const isSelected = idx === selectedIndex;
          const appIconUri =
            res.item.category === "app" && res.item.exec
              ? iconMemoryCache.get(res.item.exec) ?? null
              : null;

          return (
            <button
              key={res.item.id}
              ref={(el) => {
                itemRefs.current[idx] = el;
              }}
              type="button"
              role="option"
              aria-selected={isSelected}
              title={
                res.item.subtitle
                  ? `${res.item.title} · ${res.item.subtitle}`
                  : res.item.title
              }
              className={`result-tile ${isSelected ? "is-selected" : ""}`}
              onMouseEnter={() => onSelect(idx)}
              onClick={() => onExecute(res.item.id)}
            >
              <span className="tile-badge">
                {CATEGORY_LABEL[res.item.category]}
              </span>
              <div className="tile-icon">
                {appIconUri ? (
                  <img
                    src={appIconUri}
                    alt=""
                    className="tile-app-img"
                    draggable={false}
                  />
                ) : (
                  renderFallbackIcon(res.item.icon)
                )}
              </div>
              <div className="tile-title">
                {renderHighlightedTitle(res.item.title, res.matchedIndices)}
              </div>
            </button>
          );
        })}
      </div>
    </main>
  );
};
