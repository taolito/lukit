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

const MAX_FRONTEND_ICON_CACHE = 48;
const iconCache = new Map<string, string | null>();
const iconInflight = new Set<string>();

function setLruIcon(key: string, val: string | null): void {
  if (iconCache.has(key)) {
    iconCache.delete(key);
  }
  iconCache.set(key, val);
  while (iconCache.size > MAX_FRONTEND_ICON_CACHE) {
    const oldest = iconCache.keys().next().value;
    if (oldest === undefined) break;
    iconCache.delete(oldest);
  }
}

export function seedIconCache(entries: Record<string, string | null> | undefined): void {
  if (!entries) return;
  for (const [key, val] of Object.entries(entries)) {
    setLruIcon(key, val ?? null);
    iconInflight.delete(key);
  }
}

/** 窗口隐藏时裁剪前端 Base64 图标缓存，仅保留常用项以释放 JS 堆与图像解码内存 */
export function trimIconCache(keepKeys?: Iterable<string>): void {
  if (!keepKeys) {
    while (iconCache.size > 14) {
      const oldest = iconCache.keys().next().value;
      if (oldest === undefined) break;
      iconCache.delete(oldest);
    }
    return;
  }
  const keep = new Set(keepKeys);
  for (const key of Array.from(iconCache.keys())) {
    if (!keep.has(key)) {
      iconCache.delete(key);
    }
  }
}

function isDirectPluginIconUrl(value?: string | null): boolean {
  if (!value) return false;
  const trimmed = value.trim().toLowerCase();
  return (
    trimmed.startsWith("https://") ||
    trimmed.startsWith("http://") ||
    trimmed.startsWith("data:image/") ||
    trimmed.startsWith("plugin://")
  );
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
  const directPluginIcon =
    item.category === "plugin" && isDirectPluginIconUrl(item.icon)
      ? item.icon.trim()
      : null;
  const [broken, setBroken] = useState(false);

  useEffect(() => {
    setBroken(false);
  }, [iconTarget, directPluginIcon, iconVersion]);

  const iconUri = !broken
    ? directPluginIcon ?? (iconTarget ? iconCache.get(iconTarget) ?? null : null)
    : null;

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
  emptyText = "无匹配结果",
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
          setLruIcon(target, res[target] ?? null);
          iconInflight.delete(target);
        }
        if (!cancelled) {
          setIconVersion((v) => v + 1);
        }
      })
      .catch(() => {
        for (const target of missing) {
          setLruIcon(target, null);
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
          const inlineHint =
            entry.inlinePreview?.action === "open-plugin"
              ? "（回车/点击打开插件）"
              : entry.inlinePreview?.action === "headless"
              ? "（回车/点击立即执行）"
              : "（回车/点击立即复制）";
          return (
            <button
              key={`${entry.item.id}::${idx}`}
              type="button"
              role="option"
              aria-selected={isSelected}
              title={
                entry.inlinePreview
                  ? `${entry.inlinePreview.text}${inlineHint}`
                  : entry.item.category === "app"
                  ? `${entry.item.title}（Ctrl+点击 / Enter 以管理员运行）`
                  : entry.item.title
              }
              className={`compact-tile ${isSelected ? "is-selected" : ""}`}
              onMouseEnter={() => onSelect(idx)}
              onClick={(e) =>
                onExecute(
                  entry.item.id,
                  Boolean(entry.matchedByRegex || entry.matchedByOver || entry.matchedByAttachment),
                  e.ctrlKey || e.metaKey
                )
              }
            >
              <TileIcon item={entry.item} iconVersion={iconVersion} />
              <span className="tile-label">
                {entry.inlinePreview ? entry.inlinePreview.text : entry.item.title}
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
};
