import React from "react";
import type { FluentIconKind } from "../FluentIcons";
import {
  ArrowLeft,
  ArrowUpCircle,
  Check,
  ChevronLeft,
  ChevronRight,
  Clock,
  Download,
  ExternalLink,
  Image as ImageIcon,
  ShieldCheck,
  SlidersHorizontal,
  ZoomIn,
} from "lucide-react";
import type {
  InstalledPluginFeatureSummary,
  PluginSettingsPayload,
} from "../../types/store";
import {
  PluginIconView,
  formatDownloads,
  formatStoreUpdateTime,
  formatStoreUpdateTimeFull,
  getCategoryLabel,
  renderInlineRichText,
  renderRichDescription,
  type UnifiedPluginModel,
} from "./helpers";
import { PluginFeaturesSection } from "./PluginFeaturesSection";
import { PluginPermissionsCard } from "./PluginPermissionsCard";
import { PluginSettingsCard } from "./PluginSettingsCard";
import { PluginShortcutsCard } from "./PluginShortcutsCard";

export interface PluginDetailViewProps {
  selectedPlugin: UnifiedPluginModel;
  loadingDetail: boolean;
  installingIds: Record<string, boolean>;
  togglingId: string | null;
  uninstallingId: string | null;
  confirmUninstallId: string | null;
  setConfirmUninstallId: React.Dispatch<React.SetStateAction<string | null>>;
  confirmDisableId: string | null;
  setConfirmDisableId: React.Dispatch<React.SetStateAction<string | null>>;
  setSelectedPluginId: React.Dispatch<React.SetStateAction<string | null>>;
  setCarouselIndex: React.Dispatch<React.SetStateAction<number>>;
  setLightboxIndex: React.Dispatch<React.SetStateAction<number | null>>;
  setFailedScreenshots: React.Dispatch<React.SetStateAction<Record<string, boolean>>>;
  pluginSettings: PluginSettingsPayload | null;
  settingsDraft: Record<string, unknown>;
  setSettingsDraft: React.Dispatch<React.SetStateAction<Record<string, unknown>>>;
  savingSettings: boolean;
  settingsSaved?: boolean;
  shortcutSavedPageId?: string | null;
  recordingShortcutTarget: {
    pluginId: string;
    featureCode?: string | null;
    openMode?: "main" | "window" | null;
    label: string;
  } | null;
  setRecordingShortcutTarget: React.Dispatch<
    React.SetStateAction<{
      pluginId: string;
      featureCode?: string | null;
      openMode?: "main" | "window" | null;
      label: string;
    } | null>
  >;
  savingShortcut: boolean;
  effectiveDetailDescription: string;
  effectiveHighlights: string[];
  effectiveFeatures: InstalledPluginFeatureSummary[];
  validScreenshotPairs: Array<{ full: string; thumb: string }>;
  validScreenshots: string[];
  activeCarouselIndex: number;
  onOpenPlugin: (pluginId: string, featureCode?: string) => void;
  onOpenPluginSettings?: (pluginId: string) => void;
  handleSavePluginSettings: (e: React.FormEvent) => Promise<void>;
  handleBindPluginShortcut: (
    pluginId: string,
    displayLabel: string,
    hotkey: string | null,
    featureCode?: string | null,
    openMode?: "main" | "window" | null
  ) => Promise<void>;
  handleInstall: (plugin: UnifiedPluginModel, e?: React.MouseEvent) => Promise<void>;
  formatInstallLabel: (pluginId: string, compact?: boolean) => string;
  handleToggleEnabled: (plugin: UnifiedPluginModel) => Promise<void>;
  handleConfirmUninstall: (plugin: UnifiedPluginModel) => Promise<void>;
  resolvePluginIcon: (p: UnifiedPluginModel) => FluentIconKind;
}

export const PluginDetailView: React.FC<PluginDetailViewProps> = ({
  selectedPlugin,
  loadingDetail,
  installingIds,
  togglingId,
  uninstallingId,
  confirmUninstallId,
  setConfirmUninstallId,
  confirmDisableId,
  setConfirmDisableId,
  setSelectedPluginId,
  setCarouselIndex,
  setLightboxIndex,
  setFailedScreenshots,
  pluginSettings,
  settingsDraft,
  setSettingsDraft,
  savingSettings,
  settingsSaved = false,
  shortcutSavedPageId = null,
  recordingShortcutTarget,
  setRecordingShortcutTarget,
  savingShortcut,
  effectiveDetailDescription,
  effectiveHighlights,
  effectiveFeatures,
  validScreenshotPairs,
  validScreenshots,
  activeCarouselIndex,
  onOpenPlugin,
  onOpenPluginSettings,
  handleSavePluginSettings,
  handleBindPluginShortcut,
  handleInstall,
  formatInstallLabel,
  handleToggleEnabled,
  handleConfirmUninstall,
  resolvePluginIcon,
}) => {
  return (
    <div className="store-detail-view">
      <div className="store-detail-topbar">
        <button
          type="button"
          className="fluent-btn"
          onClick={() => {
            setSelectedPluginId(null);
            setConfirmUninstallId(null);
            setConfirmDisableId(null);
          }}
        >
          <ArrowLeft size={13} />
          <span>返回列表</span>
        </button>

        <div className="store-detail-badges">
          <span className="store-pill">
            {getCategoryLabel(selectedPlugin.category)}
          </span>
          <span className="store-verified-badge">
            <ShieldCheck size={12} />
            <span>SHA-256 已校验</span>
          </span>
        </div>
      </div>

      <div className="fluent-card store-detail-hero">
        <div className="store-detail-hero-left">
          <div className="store-detail-icon">
            <PluginIconView
              iconUrl={selectedPlugin.iconUrl}
              name={selectedPlugin.name}
              fallbackKind={resolvePluginIcon(selectedPlugin)}
              size={48}
            />
          </div>
          <div className="store-detail-meta">
            <div className="store-detail-title-row">
              <h3>{selectedPlugin.name}</h3>
              <span className="store-pill">
                v
                {selectedPlugin.installed && selectedPlugin.installedVersion
                  ? selectedPlugin.installedVersion
                  : selectedPlugin.version}
              </span>
              {selectedPlugin.installed &&
                selectedPlugin.hasUpdate &&
                selectedPlugin.latestVersion && (
                  <span className="store-pill is-update">
                    可更新至 v{selectedPlugin.latestVersion}
                  </span>
                )}
            </div>
            <div className="store-detail-sub">
              <span>@{selectedPlugin.author}</span>
              <span>·</span>
              <span>{selectedPlugin.size}</span>
              {selectedPlugin.downloads !== null && (
                <>
                  <span>·</span>
                  <span className="store-downloads-inline">
                    <Download size={11} />
                    <span>{formatDownloads(selectedPlugin.downloads)} 次下载</span>
                  </span>
                </>
              )}
              {formatStoreUpdateTime(selectedPlugin.updatedAt) && (
                <>
                  <span>·</span>
                  <span
                    className="store-downloads-inline"
                    title={`当前版本更新于 ${formatStoreUpdateTimeFull(selectedPlugin.updatedAt) ?? ""}`}
                  >
                    <Clock size={11} />
                    <span>更新于 {formatStoreUpdateTime(selectedPlugin.updatedAt)}</span>
                  </span>
                </>
              )}
            </div>
          </div>
        </div>

        <div className="store-detail-actions">
          {!selectedPlugin.installed ? (
            <button
              type="button"
              className="fluent-btn primary"
              disabled={Boolean(installingIds[selectedPlugin.id])}
              onClick={() => handleInstall(selectedPlugin)}
            >
              <Download size={13} />
              <span>
                {Boolean(installingIds[selectedPlugin.id])
                  ? formatInstallLabel(selectedPlugin.id, false)
                  : "获取并安装"}
              </span>
            </button>
          ) : (
            <>
              {selectedPlugin.hasUpdate && selectedPlugin.remoteEntry && (
                <button
                  type="button"
                  className="fluent-btn primary"
                  disabled={Boolean(installingIds[selectedPlugin.id])}
                  onClick={() => handleInstall(selectedPlugin)}
                >
                  <ArrowUpCircle size={13} />
                  <span>
                    {Boolean(installingIds[selectedPlugin.id])
                      ? formatInstallLabel(selectedPlugin.id, false)
                      : selectedPlugin.latestVersion
                      ? `更新至 v${selectedPlugin.latestVersion}`
                      : "更新"}
                  </span>
                </button>
              )}
              <button
                type="button"
                className={
                  selectedPlugin.hasUpdate && selectedPlugin.remoteEntry
                    ? "fluent-btn"
                    : "fluent-btn primary"
                }
                disabled={!selectedPlugin.enabled}
                title={selectedPlugin.enabled ? "打开插件" : "请先启用该插件"}
                onClick={() =>
                  onOpenPlugin(
                    selectedPlugin.id,
                    selectedPlugin.defaultFeatureCode
                  )
                }
              >
                <ExternalLink size={13} />
                <span>打开</span>
              </button>
              {selectedPlugin.settingsEntry && onOpenPluginSettings && (
                <button
                  type="button"
                  className="fluent-btn"
                  disabled={!selectedPlugin.enabled}
                  title={
                    selectedPlugin.enabled ? "打开插件设置" : "请先启用该插件"
                  }
                  onClick={() => onOpenPluginSettings(selectedPlugin.id)}
                >
                  <SlidersHorizontal size={13} />
                  <span>插件设置</span>
                </button>
              )}
              {selectedPlugin.enabled &&
              confirmDisableId === selectedPlugin.id ? (
                <div className="uninstall-confirm-group">
                  <button
                    type="button"
                    className="fluent-btn warn-solid"
                    disabled={togglingId === selectedPlugin.id}
                    onClick={() => handleToggleEnabled(selectedPlugin)}
                  >
                    {togglingId === selectedPlugin.id ? "禁用中..." : "确认禁用"}
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => setConfirmDisableId(null)}
                  >
                    取消
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="fluent-btn"
                  disabled={togglingId === selectedPlugin.id}
                  onClick={() => {
                    if (selectedPlugin.enabled) {
                      setConfirmUninstallId(null);
                      setConfirmDisableId(selectedPlugin.id);
                    } else {
                      handleToggleEnabled(selectedPlugin);
                    }
                  }}
                >
                  <span>{selectedPlugin.enabled ? "禁用" : "启用插件"}</span>
                </button>
              )}

              {confirmUninstallId === selectedPlugin.id ? (
                <div className="uninstall-confirm-group">
                  <button
                    type="button"
                    className="fluent-btn danger-solid"
                    disabled={uninstallingId === selectedPlugin.id}
                    onClick={() => handleConfirmUninstall(selectedPlugin)}
                  >
                    {uninstallingId === selectedPlugin.id
                      ? "卸载中..."
                      : "确认卸载"}
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={() => setConfirmUninstallId(null)}
                  >
                    取消
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="text-danger-btn"
                  onClick={() => {
                    setConfirmDisableId(null);
                    setConfirmUninstallId(selectedPlugin.id);
                  }}
                >
                  卸载
                </button>
              )}
            </>
          )}
        </div>
      </div>

      {validScreenshots.length > 0 && (
        <div className="fluent-card store-detail-card store-preview-card">
          <div className="store-preview-head">
            <div className="store-detail-card-title" style={{ marginBottom: 0 }}>
              <ImageIcon size={13} />
              <span>功能预览</span>
            </div>
            <span className="store-preview-count">
              {activeCarouselIndex + 1} / {validScreenshots.length} · 点击放大
            </span>
          </div>
          <div className="store-carousel">
            {validScreenshots.length > 1 && (
              <button
                type="button"
                className="store-carousel-nav prev"
                aria-label="上一张预览图"
                onClick={() =>
                  setCarouselIndex(
                    (activeCarouselIndex - 1 + validScreenshots.length) %
                      validScreenshots.length
                  )
                }
              >
                <ChevronLeft size={16} />
              </button>
            )}
            <button
              type="button"
              className="store-carousel-stage"
              onClick={() => setLightboxIndex(activeCarouselIndex)}
              title={`点击查看大图 (${activeCarouselIndex + 1}/${validScreenshots.length})`}
            >
              <img
                key={validScreenshotPairs[activeCarouselIndex]?.thumb}
                src={validScreenshotPairs[activeCarouselIndex]?.thumb}
                alt={`${selectedPlugin.name} 预览图 ${activeCarouselIndex + 1}`}
                loading="lazy"
                decoding="async"
                onError={() => {
                  const pair = validScreenshotPairs[activeCarouselIndex];
                  if (pair?.thumb) {
                    setFailedScreenshots((prev) => ({
                      ...prev,
                      [pair.thumb]: true,
                    }));
                  }
                }}
              />
              <span className="store-screenshot-zoom">
                <ZoomIn size={13} />
              </span>
            </button>
            {validScreenshots.length > 1 && (
              <button
                type="button"
                className="store-carousel-nav next"
                aria-label="下一张预览图"
                onClick={() =>
                  setCarouselIndex(
                    (activeCarouselIndex + 1) % validScreenshots.length
                  )
                }
              >
                <ChevronRight size={16} />
              </button>
            )}
          </div>
          {validScreenshots.length > 1 && (
            <div
              className="store-carousel-dots"
              role="tablist"
              aria-label="预览图切换"
            >
              {validScreenshots.map((url, idx) => (
                <button
                  key={`${url}-${idx}`}
                  type="button"
                  role="tab"
                  aria-selected={idx === activeCarouselIndex}
                  aria-label={`切换到第 ${idx + 1} 张预览图`}
                  className={`store-carousel-dot${idx === activeCarouselIndex ? " active" : ""}`}
                  onClick={() => setCarouselIndex(idx)}
                />
              ))}
            </div>
          )}
        </div>
      )}

      <div className="store-detail-columns">
        {/* 左栏：核心亮点 + 功能介绍 + 触发指令 */}
        <div className="fluent-card store-detail-card">
          {effectiveHighlights.length > 0 && (
            <div className="store-highlights-block">
              <div className="store-detail-card-title">核心亮点</div>
              <ul className="store-highlights-list">
                {effectiveHighlights.map((hl, idx) => (
                  <li key={idx}>
                    <Check size={12} className="store-highlight-check" />
                    <span>{renderInlineRichText(hl)}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
          <div className="store-detail-card-title">
            功能介绍
            {loadingDetail && (
              <span
                style={{
                  marginLeft: 8,
                  fontSize: 11,
                  fontWeight: 400,
                  color: "var(--text-tertiary)",
                }}
              >
                加载中...
              </span>
            )}
          </div>
          {renderRichDescription(effectiveDetailDescription)}

          <PluginFeaturesSection
            selectedPlugin={selectedPlugin}
            effectiveFeatures={effectiveFeatures}
            onOpenPlugin={onOpenPlugin}
          />
        </div>

        {/* 右栏：沙箱权限声明 + 来源与哈希 */}
        <PluginPermissionsCard selectedPlugin={selectedPlugin} />
      </div>

      {selectedPlugin.installed && (
        <PluginShortcutsCard
          selectedPlugin={selectedPlugin}
          shortcutSavedPageId={shortcutSavedPageId}
          recordingShortcutTarget={recordingShortcutTarget}
          setRecordingShortcutTarget={setRecordingShortcutTarget}
          savingShortcut={savingShortcut}
          handleBindPluginShortcut={handleBindPluginShortcut}
        />
      )}

      {pluginSettings && pluginSettings.schema.length > 0 && (
        <PluginSettingsCard
          pluginSettings={pluginSettings}
          settingsDraft={settingsDraft}
          setSettingsDraft={setSettingsDraft}
          savingSettings={savingSettings}
          settingsSaved={settingsSaved}
          handleSavePluginSettings={handleSavePluginSettings}
        />
      )}
    </div>
  );
};
