import React, { useCallback, useEffect, useRef, useState } from "react";
import type { FluentIconKind } from "../FluentIcons";
import {
  ArrowUpCircle,
  Check,
  ChevronLeft,
  ChevronRight,
  Clock,
  Download,
  FolderUp,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type {
  StoreCatalogResponse,
} from "../../types/store";
import {
  PluginIconView,
  STORE_SORT_OPTIONS,
  formatDownloads,
  formatStoreUpdateTime,
  formatStoreUpdateTimeFull,
  getCategoryLabel,
  type StoreNavKey,
  type StoreSortMode,
  type UnifiedPluginModel,
} from "./helpers";

const FEATURED_AUTOPLAY_MS = 5000;
const INITIAL_VISIBLE_COUNT = 20;
const LOAD_MORE_BATCH_SIZE = 20;

export interface PluginListViewProps {
  /** 主窗口是否可见；隐藏时暂停精选轮播 */
  active?: boolean;
  activeNav: StoreNavKey;
  sortMode: StoreSortMode;
  setSortMode: React.Dispatch<React.SetStateAction<StoreSortMode>>;
  keyword: string;
  catalog: StoreCatalogResponse;
  loading: boolean;
  importingLocal: boolean;
  installingIds: Record<string, boolean>;
  updatableCount: number;
  updatingAll: boolean;
  updateAllProgress: { done: number; total: number } | null;
  visibleList: UnifiedPluginModel[];
  featuredPlugins: UnifiedPluginModel[];
  setSelectedPluginId: React.Dispatch<React.SetStateAction<string | null>>;
  setConfirmUninstallId: React.Dispatch<React.SetStateAction<string | null>>;
  loadAll: (forceRefresh?: boolean) => Promise<void>;
  handleInstall: (plugin: UnifiedPluginModel, e?: React.MouseEvent) => Promise<void>;
  handleUpdateAll: () => Promise<void>;
  formatInstallLabel: (pluginId: string, compact?: boolean) => string;
  handleImportLocalPackage: () => Promise<void>;
  resolvePluginIcon: (p: UnifiedPluginModel) => FluentIconKind;
}

export const PluginListView: React.FC<PluginListViewProps> = ({
  active = true,
  activeNav,
  sortMode,
  setSortMode,
  keyword,
  catalog,
  loading,
  importingLocal,
  installingIds,
  updatableCount,
  updatingAll,
  updateAllProgress,
  visibleList,
  featuredPlugins,
  setSelectedPluginId,
  setConfirmUninstallId,
  loadAll,
  handleInstall,
  handleUpdateAll,
  formatInstallLabel,
  handleImportLocalPackage,
  resolvePluginIcon,
}) => {
  // === 精选推荐轮播状态 ===
  const [featuredIndex, setFeaturedIndex] = useState(0);
  const [carouselPaused, setCarouselPaused] = useState(false);

  const featuredCount = featuredPlugins.length;
  const featuredIdsKey = featuredPlugins.map((p) => p.id).join(",");

  useEffect(() => {
    setFeaturedIndex(0);
  }, [featuredIdsKey]);

  useEffect(() => {
    if (!active || featuredCount <= 1 || carouselPaused) return;
    const timer = window.setInterval(() => {
      setFeaturedIndex((prev) => (prev + 1) % featuredCount);
    }, FEATURED_AUTOPLAY_MS);
    return () => window.clearInterval(timer);
  }, [active, featuredCount, carouselPaused]);

  const activeFeaturedIndex =
    featuredCount > 0 ? featuredIndex % featuredCount : 0;
  const activeFeatured =
    featuredCount > 0 ? featuredPlugins[activeFeaturedIndex] : null;

  const stepFeatured = useCallback(
    (delta: number, e?: React.MouseEvent) => {
      e?.stopPropagation();
      if (featuredCount <= 1) return;
      setFeaturedIndex((prev) => (prev + delta + featuredCount) % featuredCount);
    },
    [featuredCount]
  );

  // === 列表分页懒加载状态 ===
  const [visibleCount, setVisibleCount] = useState(INITIAL_VISIBLE_COUNT);
  const sentinelRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setVisibleCount(INITIAL_VISIBLE_COUNT);
  }, [activeNav, keyword, sortMode]);

  const hasMore = visibleCount < visibleList.length;

  const loadMore = useCallback(() => {
    setVisibleCount((prev) =>
      Math.min(visibleList.length, prev + LOAD_MORE_BATCH_SIZE)
    );
  }, [visibleList.length]);

  useEffect(() => {
    if (!hasMore) return;
    const sentinel = sentinelRef.current;
    if (!sentinel) return;
    if (typeof IntersectionObserver === "undefined") {
      setVisibleCount(visibleList.length);
      return;
    }
    const scrollRoot = sentinel.closest(".store-main");
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          loadMore();
        }
      },
      {
        root: scrollRoot,
        rootMargin: "240px 0px",
        threshold: 0.01,
      }
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [hasMore, loadMore, visibleCount, visibleList.length]);

  const renderedList = visibleList.slice(0, visibleCount);

  return (
          <div className="store-list-view">
            <div className="store-pane-header">
              <div className="settings-pane-title" style={{ marginBottom: 0 }}>
                {activeNav === "all"
                  ? "全部发现"
                  : activeNav === "installed"
                  ? "已安装插件"
                  : getCategoryLabel(activeNav)}
              </div>
              <div className="store-header-actions">
                {(updatableCount > 0 || updatingAll) && (
                  <button
                    type="button"
                    className="fluent-btn primary"
                    onClick={handleUpdateAll}
                    disabled={updatingAll || loading}
                    title={`一键更新全部 ${updatableCount} 个可更新插件`}
                  >
                    <ArrowUpCircle size={12} />
                    <span>
                      {updatingAll && updateAllProgress
                        ? `更新中 (${updateAllProgress.done}/${updateAllProgress.total})`
                        : `全部更新 (${updatableCount})`}
                    </span>
                  </button>
                )}
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleImportLocalPackage}
                  disabled={importingLocal}
                  title="导入本地 .zip 插件包"
                >
                  <FolderUp size={12} />
                  <span>{importingLocal ? "导入中..." : "导入本地包"}</span>
                </button>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={() => loadAll(true)}
                  disabled={loading}
                  title="刷新插件列表"
                >
                  <RefreshCw size={12} className={loading ? "spin" : ""} />
                  <span>刷新</span>
                </button>
              </div>
            </div>

            {catalog.errors.length > 0 && activeNav !== "installed" && (
              <div className="store-warn">
                {catalog.errors.map((e, i) => (
                  <div key={i}>
                    源「{e.sourceName}」拉取异常：{e.error}
                  </div>
                ))}
              </div>
            )}

            {/* 精选推荐轮播横幅（由插件商店 featured 配置单独维护，仅在「全部发现」且无搜索词时展示） */}
            {activeFeatured && (
              <div
                className="store-featured-banner"
                onClick={() => setSelectedPluginId(activeFeatured.id)}
                onMouseEnter={() => setCarouselPaused(true)}
                onMouseLeave={() => setCarouselPaused(false)}
                onFocus={() => setCarouselPaused(true)}
                onBlur={() => setCarouselPaused(false)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter") setSelectedPluginId(activeFeatured.id);
                  else if (e.key === "ArrowLeft" && featuredCount > 1) {
                    e.preventDefault();
                    stepFeatured(-1);
                  } else if (e.key === "ArrowRight" && featuredCount > 1) {
                    e.preventDefault();
                    stepFeatured(1);
                  }
                }}
              >
                <div
                  key={activeFeatured.id}
                  className="store-featured-slide"
                >
                  <div className="store-featured-left">
                    <div className="store-featured-icon">
                      <PluginIconView
                        iconUrl={activeFeatured.iconUrl}
                        name={activeFeatured.name}
                        fallbackKind={resolvePluginIcon(activeFeatured)}
                        size={36}
                      />
                    </div>
                    <div className="store-featured-info">
                      <div className="store-featured-kicker">
                        <Sparkles size={11} />
                        <span>精选推荐</span>
                        {featuredCount > 1 && (
                          <span className="store-featured-rank">
                            {activeFeaturedIndex + 1} / {featuredCount}
                          </span>
                        )}
                      </div>
                      <div className="store-featured-title">
                        <span className="store-featured-name">
                          {activeFeatured.name}
                        </span>
                        <span className="store-pill">
                          v{activeFeatured.version}
                        </span>
                        {activeFeatured.downloads !== null && (
                          <span
                            className="store-pill store-downloads-pill"
                            title={`累计下载 ${activeFeatured.downloads} 次`}
                          >
                            <Download size={10} />
                            <span>{formatDownloads(activeFeatured.downloads)}</span>
                          </span>
                        )}
                        {formatStoreUpdateTime(activeFeatured.updatedAt) && (
                          <span
                            className="store-pill store-downloads-pill"
                            title={`当前版本更新于 ${formatStoreUpdateTimeFull(activeFeatured.updatedAt) ?? ""}`}
                          >
                            <Clock size={10} />
                            <span>{formatStoreUpdateTime(activeFeatured.updatedAt)}</span>
                          </span>
                        )}
                      </div>
                      <div className="store-featured-desc">
                        {activeFeatured.description}
                      </div>
                    </div>
                  </div>
                  <div className="store-featured-actions">
                    <button
                      type="button"
                      className="fluent-btn primary"
                      onClick={(e) => {
                        e.stopPropagation();
                        setSelectedPluginId(activeFeatured.id);
                      }}
                    >
                      查看详情
                    </button>
                  </div>
                </div>

                {featuredCount > 1 && (
                  <div
                    className="store-featured-controls"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <div
                      className="store-featured-dots"
                      role="tablist"
                      aria-label="精选推荐切换"
                    >
                      {featuredPlugins.map((item, idx) => (
                        <button
                          key={item.id}
                          type="button"
                          role="tab"
                          aria-selected={idx === activeFeaturedIndex}
                          aria-label={`切换到第 ${idx + 1} 个精选：${item.name}`}
                          title={`${item.name}${
                            item.downloads !== null
                              ? ` · ${formatDownloads(item.downloads)} 次下载`
                              : ""
                          }`}
                          className={`store-featured-dot${
                            idx === activeFeaturedIndex ? " is-active" : ""
                          }`}
                          onClick={(e) => {
                            e.stopPropagation();
                            setFeaturedIndex(idx);
                          }}
                        />
                      ))}
                    </div>
                    <div className="store-featured-arrows">
                      <button
                        type="button"
                        className="store-featured-arrow"
                        aria-label="上一个精选推荐"
                        title="上一个"
                        onClick={(e) => stepFeatured(-1, e)}
                      >
                        <ChevronLeft size={13} />
                      </button>
                      <button
                        type="button"
                        className="store-featured-arrow"
                        aria-label="下一个精选推荐"
                        title="下一个"
                        onClick={(e) => stepFeatured(1, e)}
                      >
                        <ChevronRight size={13} />
                      </button>
                    </div>
                  </div>
                )}
              </div>
            )}

            {activeNav !== "installed" && (
              <div className="store-list-toolbar">
                <span className="store-list-count">
                  共 {visibleList.length} 个插件
                </span>
                <div
                  className="store-sort-segmented"
                  role="tablist"
                  aria-label="插件排序方式"
                >
                  {STORE_SORT_OPTIONS.map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      role="tab"
                      aria-selected={sortMode === opt.id}
                      title={opt.title}
                      className={`store-sort-btn${
                        sortMode === opt.id ? " is-active" : ""
                      }`}
                      onClick={() => setSortMode(opt.id)}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            )}

            {visibleList.length === 0 ? (
              <div className="empty-state">
                <span>
                  {keyword
                    ? "无匹配插件"
                    : activeNav === "installed"
                    ? "暂无已安装插件"
                    : loading
                    ? "加载中..."
                    : "暂无插件"}
                </span>
              </div>
            ) : (
              <>
                <div className="store-card-grid">
                  {renderedList.map((p) => (
                    <div
                      key={p.id}
                      className="store-grid-card"
                      role="button"
                      tabIndex={0}
                      onClick={() => {
                        setConfirmUninstallId(null);
                        setSelectedPluginId(p.id);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          setConfirmUninstallId(null);
                          setSelectedPluginId(p.id);
                        }
                      }}
                    >
                      <div className="store-grid-card-top">
                        <div className="store-grid-icon">
                          <PluginIconView
                            iconUrl={p.iconUrl}
                            name={p.name}
                            fallbackKind={resolvePluginIcon(p)}
                            size={36}
                          />
                        </div>
                        <div className="store-grid-head">
                          <div className="store-grid-title-row">
                            <span className="store-grid-name">{p.name}</span>
                            <span className="store-version-tag">v{p.version}</span>
                          </div>
                          <div className="store-grid-desc">{p.description}</div>
                        </div>
                      </div>

                      <div className="store-grid-footer">
                        <span className="store-grid-meta">
                          <span>@{p.author} · {getCategoryLabel(p.category)}</span>
                          {formatStoreUpdateTime(p.updatedAt) && (
                            <span
                              className="store-grid-downloads"
                              title={`当前版本更新于 ${formatStoreUpdateTimeFull(p.updatedAt) ?? ""}`}
                            >
                              <Clock size={10} />
                              <span>{formatStoreUpdateTime(p.updatedAt)}</span>
                            </span>
                          )}
                          {p.downloads !== null && (
                            <span className="store-grid-downloads" title={`累计下载 ${p.downloads} 次`}>
                              <Download size={10} />
                              <span>{formatDownloads(p.downloads)}</span>
                            </span>
                          )}
                        </span>
                        {p.installed && p.hasUpdate && p.remoteEntry ? (
                          <button
                            type="button"
                            className="store-quick-btn is-update"
                            disabled={Boolean(installingIds[p.id])}
                            title={
                              p.latestVersion
                                ? `点击更新至 v${p.latestVersion}`
                                : "点击更新插件"
                            }
                            onClick={(e) => handleInstall(p, e)}
                          >
                            <ArrowUpCircle size={11} />
                            <span>
                              {Boolean(installingIds[p.id])
                                ? formatInstallLabel(p.id, true)
                                : "有更新"}
                            </span>
                          </button>
                        ) : p.installed ? (
                          <button
                            type="button"
                            className="store-quick-btn is-installed"
                            onClick={(e) => {
                              e.stopPropagation();
                              setSelectedPluginId(p.id);
                            }}
                          >
                            <Check size={11} />
                            <span>{p.enabled ? "已安装" : "已禁用"}</span>
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="store-quick-btn is-primary"
                            disabled={Boolean(installingIds[p.id])}
                            onClick={(e) => handleInstall(p, e)}
                          >
                            {Boolean(installingIds[p.id])
                              ? formatInstallLabel(p.id, true)
                              : "获取"}
                          </button>
                        )}
                      </div>
                    </div>
                  ))}
                </div>

                {hasMore ? (
                  <div ref={sentinelRef} className="store-load-more">
                    <button
                      type="button"
                      className="store-load-more-btn"
                      onClick={loadMore}
                    >
                      已显示 {renderedList.length} / {visibleList.length} 个插件 · 加载更多
                    </button>
                  </div>
                ) : (
                  visibleList.length > INITIAL_VISIBLE_COUNT && (
                    <div className="store-load-more is-done">
                      已加载全部 {visibleList.length} 个插件
                    </div>
                  )
                )}
              </>
            )}
          </div>
  );
};
