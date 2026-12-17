import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SearchItem, SearchResult } from "../types/search";
import { FluentIcon, resolveFluentIconKind } from "./FluentIcons";

interface CompactTileGridProps {
  items: SearchResult[];
  selectedIndex: number;
  sectionLabel?: string;
  emptyText?: string;
  onSelect: (index: number) => void;
  onExecute: (id: string) => void;
}

const iconCache = new Map<string, string | null>();
const iconPending = new Map<string, Promise<string | null>>();

function fetchAppIconCached(exec: string): Promise<string | null> {
  if (iconCache.has(exec)) {
    return Promise.resolve(iconCache.get(exec) ?? null);
  }
  const inflight = iconPending.get(exec);
  if (inflight) return inflight;

  const promise = invoke<string | null>("get_app_icon", { exec })
    .then((uri) => {
      iconCache.set(exec, uri ?? null);
      iconPending.delete(exec);
      return uri ?? null;
    })
    .catch(() => {
      iconCache.set(exec, null);
      iconPending.delete(exec);
      return null;
    });

  iconPending.set(exec, promise);
  return promise;
}

const TileIcon: React.FC<{ item: SearchItem }> = ({ item }) => {
  const execPath = item.category === "app" ? item.exec ?? null : null;
  const [iconUri, setIconUri] = useState<string | null>(() => {
    if (!execPath) return null;
    return iconCache.get(execPath) ?? null;
  });

  useEffect(() => {
    if (!execPath) {
      setIconUri(null);
      return;
    }
    if (iconCache.has(execPath)) {
      setIconUri(iconCache.get(execPath) ?? null);
      return;
    }
    let cancelled = false;
    fetchAppIconCached(execPath).then((uri) => {
      if (!cancelled) setIconUri(uri);
    });
    return () => {
      cancelled = true;
    };
  }, [execPath]);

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
        size={32}
      />
    </div>
  );
};

export const CompactTileGrid: React.FC<CompactTileGridProps> = ({
  items,
  selectedIndex,
  sectionLabel,
  emptyText = "未找到匹配的应用或插件",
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
    <div className="tile-section">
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
              title={entry.item.title}
              className={`compact-tile ${isSelected ? "is-selected" : ""}`}
              onMouseEnter={() => onSelect(idx)}
              onClick={() => onExecute(entry.item.id)}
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
