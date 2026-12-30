import React, { useState } from "react";
import appIconUrl from "../../../src-tauri/icons/128x128@2x.png";
import {
  Bug,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  FileCode2,
  FolderOpen,
  GitBranch,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type { AppInfo, UpdateCheckResult } from "../../types/config";
import type { SectionFeedback } from "../../hooks/useSettingsController";
import {
  InlineBanner,
  SettingsGroup,
  SettingsRow,
} from "./FluentControls";

export interface AboutSectionProps {
  appInfo: AppInfo | null;
  dataRoot: string;
  configJsonText: string;
  copied: boolean;
  checkingUpdate: boolean;
  updateResult: UpdateCheckResult | null;
  feedback: SectionFeedback | null;
  onDismissFeedback: () => void;
  envCopied?: boolean;
  handleOpenDataDir: () => Promise<void>;
  handleCopyConfig: () => Promise<void>;
  handleOpenExternalUrl: (url: string) => Promise<void>;
  handleCheckUpdate: () => Promise<void>;
  handleCopyEnvInfo: () => Promise<void>;
}

export const AboutSection: React.FC<AboutSectionProps> = ({
  appInfo,
  dataRoot,
  configJsonText,
  copied,
  checkingUpdate,
  updateResult,
  feedback,
  onDismissFeedback,
  envCopied = false,
  handleOpenDataDir,
  handleCopyConfig,
  handleOpenExternalUrl,
  handleCheckUpdate,
  handleCopyEnvInfo,
}) => {
  const [showConfigJson, setShowConfigJson] = useState(false);

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">关于与数据</h2>
          <p className="win-pane-subtitle">
            版本信息、软件更新检查、开源仓库与本地数据目录
          </p>
        </div>
      </header>

      {feedback && (
        <InlineBanner
          tone={feedback.tone}
          message={feedback.message}
          detail={feedback.detail}
          onDismiss={onDismissFeedback}
        />
      )}

      <div className="win-about-hero" data-setting-id="about-version">
        <div className="win-about-brand">
          <img
            src={appIconUrl}
            alt={appInfo?.name ?? "Lukit"}
            className="win-about-logo"
            draggable={false}
          />
          <div className="win-about-meta">
            <div className="win-about-name-row">
              <span className="win-about-name">{appInfo?.name ?? "Lukit"}</span>
              <span className="win-kbd-pill">
                v{appInfo?.version ?? "0.1.0"}
              </span>
            </div>
            <div className="win-about-tagline">
              本地优先、用完即走的桌面效率启动器与插件工具箱
            </div>
            <div className="win-about-env">
              <span>
                {(appInfo?.os ?? "windows").toUpperCase()} ·{" "}
                {appInfo?.arch ?? "x86_64"}
              </span>
              <span>·</span>
              <span>{appInfo?.license ?? "MIT"} 开源协议</span>
            </div>
          </div>
        </div>

        <div className="win-about-actions">
          <button
            type="button"
            className="win-btn-primary"
            disabled={checkingUpdate}
            onClick={() => void handleCheckUpdate()}
          >
            <RefreshCw
              size={13}
              className={checkingUpdate ? "win-spin" : ""}
            />
            <span>
              {checkingUpdate
                ? "检查中..."
                : updateResult && !updateResult.hasUpdate
                  ? "已是最新 ✓"
                  : "检查更新"}
            </span>
          </button>
          <button
            type="button"
            className="win-btn-secondary"
            onClick={() => void handleCopyEnvInfo()}
          >
            {envCopied ? <Check size={13} /> : <Copy size={13} />}
            <span>{envCopied ? "已复制" : "复制环境"}</span>
          </button>
        </div>
      </div>

      {updateResult?.hasUpdate && (
        <div className="win-about-update-card">
          <div className="win-about-update-head">
            <div>
              <div className="win-about-update-title">
                {updateResult.message}
              </div>
              {updateResult.releaseName && (
                <div className="win-about-update-sub">
                  {updateResult.releaseName}
                </div>
              )}
            </div>
            <button
              type="button"
              className="win-btn-primary"
              onClick={() => void handleOpenExternalUrl(updateResult.releaseUrl)}
            >
              <ExternalLink size={13} />
              <span>前往下载</span>
            </button>
          </div>
          {updateResult.releaseNotes && (
            <pre className="win-about-release-notes">
              {updateResult.releaseNotes}
            </pre>
          )}
        </div>
      )}

      <SettingsGroup title="本地数据与配置" settingId="about-config">
        <SettingsRow
          icon={<FolderOpen size={15} />}
          title="本地数据目录"
          description={appInfo?.dataDir || dataRoot}
          action={
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() => void handleOpenDataDir()}
            >
              <FolderOpen size={13} />
              <span>打开目录</span>
            </button>
          }
        />

        <div className="win-row">
          <button
            type="button"
            className="win-collapse-trigger is-embedded"
            aria-expanded={showConfigJson}
            onClick={() => setShowConfigJson((v) => !v)}
          >
            <div className="win-collapse-trigger-left">
              <span className="win-settings-card-icon">
                <FileCode2 size={15} />
              </span>
              <div className="win-settings-card-text">
                <div className="win-settings-card-title">
                  查看配置文件（~/.lukit/config.json）
                </div>
                <div className="win-settings-card-desc">
                  已自动脱敏密码与 Token，支持一键复制排查问题
                </div>
              </div>
            </div>
            {showConfigJson ? (
              <ChevronDown size={15} className="win-muted-icon" />
            ) : (
              <ChevronRight size={15} className="win-muted-icon" />
            )}
          </button>

          {showConfigJson && (
            <div className="win-code-drawer">
              <div className="win-code-card-head">
                <span className="win-code-path" title={dataRoot}>
                  ~/.lukit/config.json
                </span>
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={() => void handleCopyConfig()}
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{copied ? "已复制" : "复制 JSON"}</span>
                </button>
              </div>
              <pre className="win-code-preview">{configJsonText}</pre>
            </div>
          )}
        </div>
      </SettingsGroup>

      <SettingsGroup title="开源与反馈">
        <SettingsRow
          icon={<GitBranch size={15} />}
          title="GitHub 开源仓库"
          description={appInfo?.repoUrl ?? "https://github.com/taolito/lukit"}
          action={
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() =>
                void handleOpenExternalUrl(
                  appInfo?.repoUrl ?? "https://github.com/taolito/lukit"
                )
              }
            >
              <ExternalLink size={13} />
              <span>打开仓库</span>
            </button>
          }
        />
        <SettingsRow
          icon={<Sparkles size={15} />}
          title="版本发布与更新日志"
          description="查看历次版本变更记录与离线安装包下载"
          action={
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() =>
                void handleOpenExternalUrl(
                  appInfo?.releasesUrl ??
                    "https://github.com/taolito/lukit/releases"
                )
              }
            >
              <ExternalLink size={13} />
              <span>Releases</span>
            </button>
          }
        />
        <SettingsRow
          icon={<Bug size={15} />}
          title="问题反馈与功能建议"
          description="遇到异常或有新插件/功能建议？欢迎提交 Issue"
          action={
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() =>
                void handleOpenExternalUrl(
                  appInfo?.issuesUrl ??
                    "https://github.com/taolito/lukit/issues"
                )
              }
            >
              <ExternalLink size={13} />
              <span>提交 Issue</span>
            </button>
          }
        />
      </SettingsGroup>
    </>
  );
};
