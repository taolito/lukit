import React from "react";
import type { FluentIconKind } from "../FluentIcons";
import {
  AppWindow,
  ArrowLeft,
  ArrowUpCircle,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Download,
  ExternalLink,
  Image as ImageIcon,
  Keyboard,
  ShieldCheck,
  SlidersHorizontal,
  ZoomIn,
} from "lucide-react";
import { formatWindowModeLabel } from "../../utils/shortcuts";
import type {
  InstalledPluginFeatureSummary,
  InstalledPluginPageSummary,
  PluginFileMatchRule,
  PluginOverMatchRule,
  PluginSettingsPayload,
} from "../../types/store";
import {
  PERMISSION_DESCRIPTIONS,
  PluginIconView,
  formatDownloads,
  formatShaPreview,
  getCategoryLabel,
  renderInlineRichText,
  renderRichDescription,
  type UnifiedPluginModel,
} from "./helpers";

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
  const [httpDomainsExpanded, setHttpDomainsExpanded] = React.useState(false);

  React.useEffect(() => {
    setHttpDomainsExpanded(false);
  }, [selectedPlugin.id]);

  const groupedPermissions = React.useMemo(() => {
    const httpDomains: string[] = [];
    const seenDomains = new Set<string>();
    const otherPerms: string[] = [];
    let httpInsertIndex = -1;

    for (const rawPerm of selectedPlugin.permissions) {
      const perm = rawPerm.trim();
      if (!perm) continue;
      if (perm.startsWith("http.fetch:")) {
        if (httpInsertIndex === -1) {
          httpInsertIndex = otherPerms.length;
        }
        const domain = perm.slice("http.fetch:".length).trim();
        if (domain && !seenDomains.has(domain)) {
          seenDomains.add(domain);
          httpDomains.push(domain);
        }
      } else if (perm === "http.fetch") {
        if (httpInsertIndex === -1) {
          httpInsertIndex = otherPerms.length;
        }
        if (!seenDomains.has("*")) {
          seenDomains.add("*");
          httpDomains.push("*");
        }
      } else {
        otherPerms.push(perm);
      }
    }

    return { httpDomains, otherPerms, httpInsertIndex };
  }, [selectedPlugin.permissions]);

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
                      v{selectedPlugin.installed && selectedPlugin.installedVersion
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
                      title={
                        selectedPlugin.enabled
                          ? "打开插件"
                          : "请先启用该插件"
                      }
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
                          selectedPlugin.enabled
                            ? "打开插件设置"
                            : "请先启用该插件"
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
                          {togglingId === selectedPlugin.id
                            ? "禁用中..."
                            : "确认禁用"}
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
                        <span>
                          {selectedPlugin.enabled ? "禁用" : "启用插件"}
                        </span>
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
                        onClick={() => { setConfirmDisableId(null); setConfirmUninstallId(selectedPlugin.id); }}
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
                  <div className="store-carousel-dots" role="tablist" aria-label="预览图切换">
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

                {(() => {
                  const formatOverRule = (rule: PluginOverMatchRule) => {
                    const base = rule.label?.trim()
                      ? `兜底 · ${rule.label.trim()}`
                      : "任意文本兜底";
                    const min = rule.minLength ?? null;
                    const max = rule.maxLength ?? null;
                    const lenPart =
                      min && max
                        ? `${min}~${max} 字`
                        : min
                        ? `≥${min} 字`
                        : max
                        ? `≤${max} 字`
                        : "";
                    const label = lenPart ? `${base} (${lenPart})` : base;
                    const tipParts = [base];
                    if (lenPart) tipParts.push(`长度 ${lenPart}`);
                    if (rule.include && rule.include.length > 0) {
                      tipParts.push(`包含：${rule.include.join(" | ")}`);
                    }
                    if (rule.exclude && rule.exclude.length > 0) {
                      tipParts.push(`排除：${rule.exclude.join(" | ")}`);
                    }
                    return { label, title: tipParts.join(" · ") };
                  };

                  const formatFileRule = (rule: PluginFileMatchRule) => {
                    const typeNorm = (rule.fileType ?? "").trim().toLowerCase();
                    const typeLabel =
                      typeNorm === "directory" || typeNorm === "dir" || typeNorm === "folder"
                        ? "目录"
                        : typeNorm === "any"
                        ? "文件/目录"
                        : "文件";
                    const exts = (rule.extensions ?? [])
                      .map((e) => e.trim().replace(/^\.+/, ""))
                      .filter(Boolean);
                    let detail = "";
                    if (exts.length > 0) {
                      const shown = exts.slice(0, 4).map((e) => `.${e}`).join(" / ");
                      detail = exts.length > 4 ? `${shown} 等 ${exts.length} 类` : shown;
                    } else if (rule.regex?.trim()) {
                      detail = `/${rule.regex.trim()}/`;
                    }
                    const min = rule.minLength ?? null;
                    const max = rule.maxLength ?? null;
                    const countPart =
                      min && max
                        ? `${min}~${max} 个`
                        : min && min > 1
                        ? `≥${min} 个`
                        : max
                        ? `≤${max} 个`
                        : "";
                    const parts = [typeLabel, detail, countPart].filter(Boolean);
                    return {
                      label: parts.join(" · "),
                      title: [
                        `附件匹配：${typeLabel}`,
                        exts.length > 0 ? `扩展名：${exts.map((e) => `.${e}`).join(", ")}` : "",
                        rule.regex?.trim() ? `正则：${rule.regex.trim()}` : "",
                        countPart ? `数量：${countPart}` : "",
                      ]
                        .filter(Boolean)
                        .join(" | "),
                    };
                  };

                  const entryList: InstalledPluginFeatureSummary[] =
                    effectiveFeatures.length > 0
                      ? effectiveFeatures
                      : [
                          {
                            code: selectedPlugin.defaultFeatureCode || "default",
                            explain: selectedPlugin.name,
                            isMain: true,
                            matchPluginName: true,
                            cmds: selectedPlugin.cmds,
                            regexCmds: selectedPlugin.regexCmds,
                            over: [],
                            fileCmds: [],
                            imageCmd: false,
                          },
                        ];

                  return (
                    <>
                      <div
                        className="store-feature-section-head"
                        style={{ marginTop: 14 }}
                      >
                        <div className="store-detail-card-title">
                          功能入口与匹配规则
                        </div>
                        {entryList.length > 1 && (
                          <span className="store-pill">
                            共 {entryList.length} 个入口
                          </span>
                        )}
                      </div>

                      <div className="store-feature-list">
                        {entryList.map((feat, idx) => {
                          const isMain = feat.isMain ?? idx === 0;
                          const matchPluginName = feat.matchPluginName ?? isMain;
                          const displayName =
                            feat.explain?.trim() ||
                            (isMain ? selectedPlugin.name : feat.code);
                          const cmds = feat.cmds ?? [];
                          const regexCmds = feat.regexCmds ?? [];
                          const overRules = feat.over ?? [];
                          const fileRules = feat.fileCmds ?? [];
                          const hasImageCmd = Boolean(feat.imageCmd);
                          const showImplicitPluginName =
                            matchPluginName &&
                            selectedPlugin.name.trim().length > 0 &&
                            displayName !== selectedPlugin.name &&
                            !cmds.includes(selectedPlugin.name);
                          const hasAnyRule =
                            cmds.length > 0 ||
                            regexCmds.length > 0 ||
                            overRules.length > 0 ||
                            fileRules.length > 0 ||
                            hasImageCmd ||
                            showImplicitPluginName;

                          return (
                            <div
                              key={`${feat.code}-${idx}`}
                              className="store-feature-card"
                            >
                              <div className="store-feature-head">
                                <div className="store-feature-title-group">
                                  <span className="store-feature-name">
                                    {displayName}
                                  </span>
                                  <span
                                    className={`store-feature-badge${
                                      isMain ? " is-main" : ""
                                    }`}
                                  >
                                    {isMain ? "主入口" : "子入口"}
                                  </span>
                                  {feat.code && feat.code !== displayName && (
                                    <code className="store-feature-code">
                                      {feat.code}
                                    </code>
                                  )}
                                  {!isMain && (
                                    <span
                                      className={`store-feature-scope${
                                        matchPluginName ? " is-shared" : ""
                                      }`}
                                      title={
                                        matchPluginName
                                          ? `搜索插件名「${selectedPlugin.name}」时也会匹配此子入口`
                                          : `仅按此子入口自身名称与规则匹配，搜索「${selectedPlugin.name}」不会命中`
                                      }
                                    >
                                      {matchPluginName ? "跟随插件名" : "独立匹配"}
                                    </span>
                                  )}
                                  {isMain && !matchPluginName && (
                                    <span
                                      className="store-feature-scope"
                                      title="不自动注入插件名/ID，仅按此入口自身名称与规则匹配"
                                    >
                                      独立匹配
                                    </span>
                                  )}
                                </div>

                                {selectedPlugin.installed &&
                                  selectedPlugin.enabled &&
                                  entryList.length > 1 && (
                                    <button
                                      type="button"
                                      className="store-feature-open-btn"
                                      title={`打开「${displayName}」入口`}
                                      onClick={() =>
                                        onOpenPlugin(selectedPlugin.id, feat.code)
                                      }
                                    >
                                      <ExternalLink size={11} />
                                      <span>打开</span>
                                    </button>
                                  )}
                              </div>

                              {!hasAnyRule ? (
                                <div className="store-muted-hint">
                                  {matchPluginName &&
                                  displayName !== selectedPlugin.name
                                    ? `搜索「${displayName}」或「${selectedPlugin.name}」即可打开`
                                    : matchPluginName
                                    ? `搜索「${displayName}」即可打开`
                                    : `仅搜索「${displayName}」触发（不跟随主插件名）`}
                                </div>
                              ) : (
                                <div className="store-trigger-list">
                                  {cmds.map((cmd) => (
                                    <span
                                      key={`cmd-${cmd}`}
                                      className="kbd-chip"
                                      title={`关键词触发：${cmd}`}
                                    >
                                      {cmd}
                                    </span>
                                  ))}
                                  {showImplicitPluginName && (
                                    <span
                                      className="kbd-chip is-implicit"
                                      title={`可通过插件名「${selectedPlugin.name}」触发`}
                                    >
                                      插件名：{selectedPlugin.name}
                                    </span>
                                  )}
                                  {regexCmds.map((rx, rIdx) => (
                                    <span
                                      key={`rx-${rIdx}`}
                                      className="regex-chip"
                                      title={`正则自动匹配：${rx}`}
                                    >
                                      /{rx}/
                                    </span>
                                  ))}
                                  {overRules.map((rule, oIdx) => {
                                    const info = formatOverRule(rule);
                                    return (
                                      <span
                                        key={`over-${oIdx}`}
                                        className="store-rule-chip is-over"
                                        title={info.title}
                                      >
                                        {info.label}
                                      </span>
                                    );
                                  })}
                                  {fileRules.map((rule, fIdx) => {
                                    const info = formatFileRule(rule);
                                    return (
                                      <span
                                        key={`file-${fIdx}`}
                                        className="store-rule-chip is-file"
                                        title={info.title}
                                      >
                                        {info.label}
                                      </span>
                                    );
                                  })}
                                  {hasImageCmd && (
                                    <span
                                      className="store-rule-chip is-media"
                                      title="剪贴板携带图片附件时自动匹配"
                                    >
                                      剪贴板图片
                                    </span>
                                  )}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    </>
                  );
                })()}
              </div>

              {/* 右栏：沙箱权限声明 + 来源与哈希 */}
              <div className="fluent-card store-detail-card">
                <div className="store-detail-card-title">沙箱权限声明</div>
                {selectedPlugin.permissions.length === 0 ? (
                  <div className="store-muted-hint">
                    无需系统权限，仅在沙箱内运行
                  </div>
                ) : (
                  <ul className="store-perm-list">
                    {(() => {
                      const nodes: React.ReactNode[] = [];
                      const renderHttpGroup = () => (
                        <li
                          key="__http_fetch_group__"
                          className="store-perm-item store-perm-item-expandable"
                        >
                          <ShieldCheck size={13} className="store-perm-icon" />
                          <div className="store-perm-body">
                            <button
                              type="button"
                              className="store-perm-toggle"
                              aria-expanded={httpDomainsExpanded}
                              onClick={() => setHttpDomainsExpanded((prev) => !prev)}
                            >
                              <div className="store-perm-name-row">
                                <span className="store-perm-name">网络请求</span>
                                <span className="store-perm-count">
                                  {groupedPermissions.httpDomains.length} 个白名单域名
                                </span>
                                <span className="store-perm-chevron" aria-hidden="true">
                                  {httpDomainsExpanded ? (
                                    <ChevronDown size={13} />
                                  ) : (
                                    <ChevronRight size={13} />
                                  )}
                                </span>
                              </div>
                              <div className="store-perm-desc">
                                仅允许访问白名单域名，点击
                                {httpDomainsExpanded ? "收起" : "展开"}列表
                              </div>
                            </button>
                            {httpDomainsExpanded && (
                              <div className="store-perm-domains">
                                {groupedPermissions.httpDomains.map((domain) => (
                                  <code key={domain} className="store-perm-domain-chip">
                                    {domain}
                                  </code>
                                ))}
                              </div>
                            )}
                          </div>
                        </li>
                      );

                      groupedPermissions.otherPerms.forEach((perm, idx) => {
                        if (
                          groupedPermissions.httpDomains.length > 0 &&
                          idx === groupedPermissions.httpInsertIndex
                        ) {
                          nodes.push(renderHttpGroup());
                        }
                        const info = PERMISSION_DESCRIPTIONS[perm] || {
                          title: perm,
                          desc: "自定义插件声明权限",
                        };
                        nodes.push(
                          <li key={perm} className="store-perm-item">
                            <ShieldCheck size={13} className="store-perm-icon" />
                            <div className="store-perm-body">
                              <div className="store-perm-name">{info.title}</div>
                              <div className="store-perm-desc">{info.desc}</div>
                            </div>
                          </li>
                        );
                      });

                      if (
                        groupedPermissions.httpDomains.length > 0 &&
                        groupedPermissions.httpInsertIndex >=
                          groupedPermissions.otherPerms.length
                      ) {
                        nodes.push(renderHttpGroup());
                      }

                      return nodes;
                    })()}
                  </ul>
                )}

                <div className="store-detail-source-footer">
                  <div className="store-source-line">
                    <span>来源仓库</span>
                    <strong>{selectedPlugin.sourceName}</strong>
                  </div>
                  <div className="store-source-line">
                    <span>SHA-256</span>
                    <code title={selectedPlugin.sha256}>
                      {formatShaPreview(selectedPlugin.sha256)}
                    </code>
                  </div>
                </div>
              </div>
            </div>

            {selectedPlugin.installed && (() => {
              const declaredPages: InstalledPluginPageSummary[] =
                selectedPlugin.pages.length > 0
                  ? selectedPlugin.pages
                  : [
                      {
                        id: "main",
                        title: "主界面",
                        kind: "main",
                        default: true,
                        allowShortcut: true,
                        suggestedShortcut: selectedPlugin.suggestedShortcut,
                        boundShortcut: selectedPlugin.boundShortcut,
                      },
                    ];
              const bindablePages = declaredPages.filter((p) => p.allowShortcut);
              const hasWindowPage = declaredPages.some((p) => p.kind === "window");
              return (
                <div className="fluent-card store-settings-card">
                  <div className="store-pane-header">
                    <div
                      className="store-detail-card-title"
                      style={{ display: "flex", alignItems: "center", gap: 6 }}
                    >
                      <Keyboard size={14} />
                      <span>页面全局快捷键</span>
                    </div>
                    <span
                      className="store-pill"
                      style={{ display: "inline-flex", alignItems: "center", gap: 4 }}
                    >
                      <AppWindow size={11} />
                      {hasWindowPage
                        ? `共 ${declaredPages.length} 个声明页面（含独立窗口）`
                        : declaredPages.length > 1
                        ? `共 ${declaredPages.length} 个主界面页面`
                        : "仅主界面"}
                    </span>
                  </div>

                  {bindablePages.length === 0 ? (
                    <div className="store-muted-hint">
                      无可绑定快捷键的页面
                    </div>
                  ) : (
                    <div
                      style={{
                        display: "flex",
                        flexDirection: "column",
                        gap: 8,
                      }}
                    >
                      {bindablePages.map((page) => {
                        const isRec =
                          recordingShortcutTarget?.pluginId === selectedPlugin.id &&
                          recordingShortcutTarget?.featureCode === page.id;
                        const pageLabel = `${selectedPlugin.name} · ${page.title}`;
                        const modeBadge =
                          page.kind === "window"
                            ? page.windowMode
                              ? formatWindowModeLabel(page.windowMode)
                              : "独立窗口"
                            : page.route
                            ? `主界面 · ${page.route}`
                            : "主界面";
                        return (
                          <div
                            key={page.id}
                            style={{
                              display: "flex",
                              alignItems: "center",
                              justifyContent: "space-between",
                              gap: 10,
                              flexWrap: "wrap",
                              padding: "8px 10px",
                              borderRadius: 9,
                              background: "var(--layer-sub)",
                              border: "1px solid var(--stroke-soft)",
                            }}
                          >
                            <div
                              style={{
                                display: "flex",
                                flexDirection: "column",
                                gap: 3,
                              }}
                            >
                              <div
                                style={{
                                  display: "flex",
                                  alignItems: "center",
                                  gap: 6,
                                  flexWrap: "wrap",
                                  fontSize: 12.5,
                                  color: "var(--text-primary)",
                                }}
                              >
                                <span style={{ fontWeight: 500 }}>{page.title}</span>
                                <code
                                  style={{
                                    fontSize: 11,
                                    color: "var(--text-tertiary)",
                                  }}
                                >
                                  {page.id}
                                </code>
                                <span className="store-pill">{modeBadge}</span>
                              </div>
                              <div
                                style={{
                                  fontSize: 11.5,
                                  color: "var(--text-tertiary)",
                                }}
                              >
                                热键：
                                {page.boundShortcut ? (
                                  <span
                                    className="kbd-chip"
                                    style={{ marginLeft: 4, fontWeight: 600 }}
                                  >
                                    {page.boundShortcut}
                                  </span>
                                ) : (
                                  <span style={{ marginLeft: 4 }}>未绑定</span>
                                )}
                                {shortcutSavedPageId === page.id && (
                                  <Check
                                    size={12}
                                    style={{
                                      marginLeft: 6,
                                      verticalAlign: "-2px",
                                      color: "var(--accent)",
                                    }}
                                  />
                                )}
                              </div>
                            </div>

                            <div
                              style={{
                                display: "flex",
                                alignItems: "center",
                                gap: 6,
                                flexWrap: "wrap",
                              }}
                            >
                              <button
                                type="button"
                                className={
                                  isRec ? "fluent-btn primary" : "fluent-btn"
                                }
                                disabled={savingShortcut || !selectedPlugin.enabled}
                                onClick={() =>
                                  setRecordingShortcutTarget((prev) =>
                                    prev?.pluginId === selectedPlugin.id &&
                                    prev.featureCode === page.id
                                      ? null
                                      : {
                                          pluginId: selectedPlugin.id,
                                          featureCode: page.id,
                                          openMode: page.kind,
                                          label: pageLabel,
                                        }
                                  )
                                }
                              >
                                {isRec
                                  ? "按下组合键（Esc 取消）"
                                  : page.boundShortcut
                                  ? "重新录制"
                                  : "录制快捷键"}
                              </button>
                              {page.suggestedShortcut &&
                                page.suggestedShortcut !== page.boundShortcut && (
                                  <button
                                    type="button"
                                    className="fluent-btn"
                                    disabled={
                                      savingShortcut || !selectedPlugin.enabled
                                    }
                                    onClick={() =>
                                      handleBindPluginShortcut(
                                        selectedPlugin.id,
                                        pageLabel,
                                        page.suggestedShortcut ?? null,
                                        page.id,
                                        page.kind
                                      )
                                    }
                                  >
                                    采用推荐 ({page.suggestedShortcut})
                                  </button>
                                )}
                              {page.boundShortcut && (
                                <button
                                  type="button"
                                  className="text-danger-btn"
                                  disabled={savingShortcut}
                                  onClick={() =>
                                    handleBindPluginShortcut(
                                      selectedPlugin.id,
                                      pageLabel,
                                      null,
                                      page.id,
                                      page.kind
                                    )
                                  }
                                >
                                  清除
                                </button>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })()}

            {pluginSettings && pluginSettings.schema.length > 0 && (
              <form
                className="fluent-card store-settings-card"
                onSubmit={handleSavePluginSettings}
              >
                <div className="store-pane-header">
                  <div className="store-detail-card-title">
                    插件配置
                  </div>
                  <button
                    type="submit"
                    className="fluent-btn primary"
                    disabled={savingSettings}
                  >
                    {savingSettings ? "保存中..." : settingsSaved ? "已保存 ✓" : "保存配置"}
                  </button>
                </div>
                <div className="store-settings-list">
                  {pluginSettings.schema.map((field) => {
                    const masked = pluginSettings.secretPreviews?.[field.key];
                    const curVal = settingsDraft[field.key];
                    return (
                      <label key={field.key} className="store-settings-field">
                        <div className="store-settings-label-row">
                          <span className="store-settings-label">
                            {field.label}
                          </span>
                          {field.secret && (
                            <span className="store-pill">
                              {masked ? `已加密托管：${masked}` : "宿主加密托管"}
                            </span>
                          )}
                          {field.sync && !field.secret && (
                            <span className="store-pill">参与云同步</span>
                          )}
                        </div>
                        {field.description && (
                          <span className="store-perm-desc">
                            {field.description}
                          </span>
                        )}
                        {field.type === "boolean" ? (
                          <input
                            type="checkbox"
                            checked={Boolean(curVal)}
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]: e.target.checked,
                              }))
                            }
                          />
                        ) : field.type === "select" && field.options?.length ? (
                          <select
                            className="fluent-input"
                            value={String(curVal ?? "")}
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]: e.target.value,
                              }))
                            }
                          >
                            {field.options.map((opt) => (
                              <option key={opt.value} value={opt.value}>
                                {opt.label}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            type={
                              field.secret || field.type === "password"
                                ? "password"
                                : field.type === "number"
                                ? "number"
                                : "text"
                            }
                            className="fluent-input"
                            placeholder={
                              field.secret && masked
                                ? "留空保持不变，输入新值覆盖"
                                : field.placeholder || ""
                            }
                            value={
                              curVal === undefined || curVal === null
                                ? ""
                                : String(curVal)
                            }
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]:
                                  field.type === "number"
                                    ? Number(e.target.value)
                                    : e.target.value,
                              }))
                            }
                          />
                        )}
                      </label>
                    );
                  })}
                </div>
              </form>
            )}
          </div>
  );
};
