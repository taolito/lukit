import React, { useEffect, useRef } from "react";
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

function renderIcon(iconName: string) {
  const props = { size: 19, strokeWidth: 1.9 };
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
  const itemRefs = useRef<(HTMLDivElement | null)[]>([]);

  useEffect(() => {
    itemRefs.current[selectedIndex]?.scrollIntoView({ block: "nearest" });
  }, [selectedIndex]);

  if (results.length === 0) {
    return (
      <div className="empty-state">
        <span>未找到匹配项</span>
        <span style={{ fontSize: 12, opacity: 0.7 }}>
          试试输入应用名称、拼音首字母或英文缩写
        </span>
      </div>
    );
  }

  return (
    <main className="result-list" role="listbox">
      {results.map((res, idx) => {
        const isSelected = idx === selectedIndex;
        return (
          <div
            key={res.item.id}
            ref={(el) => {
              itemRefs.current[idx] = el;
            }}
            role="option"
            aria-selected={isSelected}
            className={`result-item ${isSelected ? "is-selected" : ""}`}
            onMouseEnter={() => onSelect(idx)}
            onClick={() => onExecute(res.item.id)}
          >
            <div className="item-icon">{renderIcon(res.item.icon)}</div>
            <div className="item-content">
              <div className="item-title">
                {renderHighlightedTitle(res.item.title, res.matchedIndices)}
              </div>
              <div className="item-subtitle">{res.item.subtitle}</div>
            </div>
            <span className="pill-badge">
              {CATEGORY_LABEL[res.item.category]}
            </span>
          </div>
        );
      })}
    </main>
  );
};
