import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SearchItem, SearchResult } from "../types/search";
import { FluentIcon, resolveFluentIconKind } from "./FluentIcons";

interface CompactTileGridProps {
  items: SearchResult[];
  selectedIndex: number;
  sectionLabel?: string;
  emptyText?: string;
  scrollable?: boolean;
  onSelect: (index: number) => void;
  onExecute: (id: string, matchedByRegex?: boolean, asAdmin?: boolean) => void;
}

const iconCache = new Map<string, string | null>();
const iconPending = new Map<string, Promise<string | null>>();

function fetchAppIconCached(target: string): Promise<string | null> {
  if (iconCache.has(target)) {
    return Promise.resolve(iconCache.get(target) ?? null);
  }
  const inflight = iconPending.get(target);
  if (inflight) return inflight;

  const promise = invoke<string | null>("get_app_icon", { exec: target })
    .then((uri) => {
      iconCache.set(target, uri ?? null);
      iconPending.delete(target);
      return uri ?? null;
    })
    .catch(() => {
      iconCache.set(target, null);
      iconPending.delete(target);
      return null;
    });

  iconPending.set(target, promise);
  return promise;
}

const TileIcon: React.FC<{ item: SearchItem }> = ({ item }) => {
  // 系统应用优先使用显式指定的 icon 资源（如 shell32.dll,21 / control.exe），普通应用使用 exec (.lnk/.exe)
  const iconTarget =
    item.category === "app"
      ? item.icon && item.icon !== "app"
        ? item.icon
        : item.exec ?? null
      : null;

  const [iconUri, setIconUri] = useState<string | null>(() => {
    if (!iconTarget) return null;
    return iconCache.get(iconTarget) ?? null;
  });

  useEffect(() => {
    if (!iconTarget) {
      setIconUri(null);
      return;
    }
    if (iconCache.has(iconTarget)) {
      setIconUri(iconCache.get(iconTarget) ?? null);
      return;
    }
    let cancelled = false;
    fetchAppIconCached(iconTarget).then((uri) => {
      if (!cancelled) setIconUri(uri);
    });
    return () => {
      cancelled = true;
    };
  }, [iconTarget]);

  if (iconUri) {
    return (
      <div className="tile-icon-box">
        <img
          src={iconUri}
          alt=""
          className="tile-app-img"
          draggable={false}
          onError={() => setIconUri(null)}
        />
      </div>
    );
  }

  return (
    <div className="tile-icon-box">
      <FluentIcon
        kind={resolveFluentIconKind(item.id, item.icon, item.category)}
        size={36}
      />
    </div>
  );
};

export const CompactTileGrid: React.FC<CompactTileGridProps> = ({
  items,
  selectedIndex,
  sectionLabel,
  emptyText = "未找到匹配的应用或插件",
  scrollable = false,
  onSelect,
  onExecute,
}) => {
  if (items.length === 0) {
    return (
      <div className="empty-state">
        <span>{emptyText}</span>
      </div>
    );
  }

  return (
    <div className={`tile-section ${scrollable ? "is-scrollable" : ""}`}>
      {sectionLabel && (
        <div className="tile-section-header">{sectionLabel}</div>
      )}
      <div className="compact-tile-grid" role="listbox">
        {items.map((entry, idx) => {
          const isSelected = idx === selectedIndex;
          return (
            <button
              key={entry.item.id}
              type="button"
              role="option"
              aria-selected={isSelected}
              title={
                entry.item.category === "app"
                  ? `${entry.item.title}（Ctrl+单击 / Ctrl+Enter 以管理员权限打开）`
                  : entry.item.title
              }
              className={`compact-tile ${isSelected ? "is-selected" : ""}`}
              onMouseEnter={() => onSelect(idx)}
              onClick={(e) =>
                onExecute(
                  entry.item.id,
                  entry.matchedByRegex,
                  e.ctrlKey || e.metaKey
                )
              }
            >
              <TileIcon item={entry.item} />
              <span className="tile-label">{entry.item.title}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
};
