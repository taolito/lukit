import React from "react";
import type { FluentIconKind } from "../FluentIcons";
import {
  ArrowUpCircle,
  Check,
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
  formatDownloads,
  getCategoryLabel,
  type StoreNavKey,
  type UnifiedPluginModel,
} from "./helpers";

export interface PluginListViewProps {
  activeNav: StoreNavKey;
  keyword: string;
  catalog: StoreCatalogResponse;
  loading: boolean;
  importingLocal: boolean;
  installingIds: Record<string, boolean>;
  visibleList: UnifiedPluginModel[];
  featuredPlugin: UnifiedPluginModel | null;
  setSelectedPluginId: React.Dispatch<React.SetStateAction<string | null>>;
  setConfirmUninstallId: React.Dispatch<React.SetStateAction<string | null>>;
  loadAll: (forceRefresh?: boolean) => Promise<void>;
  handleInstall: (plugin: UnifiedPluginModel, e?: React.MouseEvent) => Promise<void>;
  formatInstallLabel: (pluginId: string, compact?: boolean) => string;
  handleImportLocalPackage: () => Promise<void>;
  resolvePluginIcon: (p: UnifiedPluginModel) => FluentIconKind;
}

export const PluginListView: React.FC<PluginListViewProps> = ({
  activeNav,
  keyword,
  catalog,
  loading,
  importingLocal,
  installingIds,
  visibleList,
  featuredPlugin,
  setSelectedPluginId,
  setConfirmUninstallId,
  loadAll,
  handleInstall,
  formatInstallLabel,
  handleImportLocalPackage,
  resolvePluginIcon,
}) => {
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
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleImportLocalPackage}
                  disabled={importingLocal}
                  title="从本地选择 .zip 插件包直接导入安装"
                >
                  <FolderUp size={12} />
                  <span>{importingLocal ? "导入中..." : "导入本地包"}</span>
                </button>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={() => loadAll(true)}
                  disabled={loading}
                  title="重新拉取远程商店清单"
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

            {/* 精选推荐横幅卡片（仅在「全部发现」且无搜索词时展示） */}
            {featuredPlugin && (
              <div
                className="store-featured-banner"
                onClick={() => setSelectedPluginId(featuredPlugin.id)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter") setSelectedPluginId(featuredPlugin.id);
                }}
              >
                <div className="store-featured-left">
                  <div className="store-featured-icon">
                    <PluginIconView
                      iconUrl={featuredPlugin.iconUrl}
                      name={featuredPlugin.name}
                      fallbackKind={resolvePluginIcon(featuredPlugin)}
                      size={36}
                    />
                  </div>
                  <div className="store-featured-info">
                    <div className="store-featured-kicker">
                      <Sparkles size={11} />
                      <span>精选推荐</span>
                    </div>
                    <div className="store-featured-title">
                      {featuredPlugin.name}
                      <span className="store-pill">
                        v{featuredPlugin.version}
                      </span>
                      {featuredPlugin.downloads !== null && (
                        <span className="store-pill store-downloads-pill">
                          <Download size={10} />
                          <span>{formatDownloads(featuredPlugin.downloads)}</span>
                        </span>
                      )}
                    </div>
                    <div className="store-featured-desc">
                      {featuredPlugin.description}
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={(e) => {
                    e.stopPropagation();
                    setSelectedPluginId(featuredPlugin.id);
                  }}
                >
                  查看详情
                </button>
              </div>
            )}

            {visibleList.length === 0 ? (
              <div className="empty-state">
                <span>
                  {keyword
                    ? "未找到匹配的插件"
                    : activeNav === "installed"
                    ? "尚未安装任何插件"
                    : loading
                    ? "正在拉取商店清单..."
                    : "该分类下暂无插件"}
                </span>
              </div>
            ) : (
              <div className="store-card-grid">
                {visibleList.map((p) => (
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
            )}
          </div>
  );
};
