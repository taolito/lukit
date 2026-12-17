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
const iconInflight = new Set<string>();

export function seedIconCache(entries: Record<string, string | null> | undefined): void {
  if (!entries) return;
  for (const [key, val] of Object.entries(entries)) {
    iconCache.set(key, val ?? null);
    iconInflight.delete(key);
  }
}

function resolveIconTarget(item: SearchItem): string | null {
  return item.category === "app"
    ? item.icon && item.icon !== "app"
      ? item.icon
      : item.exec ?? null
    : null;
}

const TileIcon: React.FC<{ item: SearchItem; iconVersion: number }> = ({
  item,
  iconVersion,
}) => {
  const iconTarget = resolveIconTarget(item);
  const [broken, setBroken] = useState(false);

  useEffect(() => {
    setBroken(false);
  }, [iconTarget, iconVersion]);

  const iconUri = !broken && iconTarget ? iconCache.get(iconTarget) ?? null : null;

  if (iconUri) {
    return (
      <div className="tile-icon-box">
        <img
          src={iconUri}
          alt=""
          className="tile-app-img"
          draggable={false}
          onError={() => setBroken(true)}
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
  const [iconVersion, setIconVersion] = useState(0);

  // 将当前页所有未命中缓存的图标合并为单次 get_app_icons_batch IPC 请求
  useEffect(() => {
    const missing: string[] = [];
    for (const entry of items) {
      const target = resolveIconTarget(entry.item);
      if (target && !iconCache.has(target) && !iconInflight.has(target)) {
        missing.push(target);
        iconInflight.add(target);
      }
    }
    if (missing.length === 0) return;

    let cancelled = false;
    invoke<Record<string, string | null>>("get_app_icons_batch", {
      execs: missing,
    })
      .then((res) => {
        for (const target of missing) {
          iconCache.set(target, res[target] ?? null);
          iconInflight.delete(target);
        }
        if (!cancelled) {
          setIconVersion((v) => v + 1);
        }
      })
      .catch(() => {
        for (const target of missing) {
          iconCache.set(target, null);
          iconInflight.delete(target);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [items]);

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
              <TileIcon item={entry.item} iconVersion={iconVersion} />
              <span className="tile-label">{entry.item.title}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
};
