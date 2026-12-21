import React from "react";
import appIconUrl from "../../../src-tauri/icons/128x128@2x.png";
import {
  Bug,
  Check,
  Copy,
  ExternalLink,
  FolderOpen,
  GitBranch,
  RefreshCw,
  Sparkles,
} from "lucide-react";
import type { AppInfo, UpdateCheckResult } from "../../types/config";
import { SettingsCard } from "./FluentControls";

export interface ConfigSectionProps {
  copied: boolean;
  dataRoot: string;
  configJsonText: string;
  handleOpenDataDir: () => Promise<void>;
  handleCopyConfig: () => Promise<void>;
}

export const ConfigSection: React.FC<ConfigSectionProps> = ({
  copied,
  dataRoot,
  configJsonText,
  handleOpenDataDir,
  handleCopyConfig,
}) => {
  return (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">本地配置</h2>
                <p className="win-pane-subtitle">
                  所有设置实时持久化为明文 JSON 文件，便于 Git 版本管理与手动微调
                </p>
              </div>
              <button
                type="button"
                className="win-btn-secondary"
                onClick={handleOpenDataDir}
              >
                <FolderOpen size={13} />
                <span>打开目录</span>
              </button>
            </header>

            <div className="win-code-card">
              <div className="win-code-card-head">
                <span className="win-code-path" title={dataRoot}>
                  ~/.lukit/config.json
                </span>
                <button
                  type="button"
                  className="win-btn-primary"
                  onClick={handleCopyConfig}
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{copied ? "已复制" : "复制 JSON"}</span>
                </button>
              </div>
              <pre className="win-code-preview">{configJsonText}</pre>
            </div>
          </>
  );
};

export interface AboutSectionProps {
  appInfo: AppInfo | null;
  dataRoot: string;
  checkingUpdate: boolean;
  updateResult: UpdateCheckResult | null;
  aboutNotice: string | null;
  handleOpenDataDir: () => Promise<void>;
  handleOpenExternalUrl: (url: string) => Promise<void>;
  handleCheckUpdate: () => Promise<void>;
  handleCopyEnvInfo: () => Promise<void>;
}

export const AboutSection: React.FC<AboutSectionProps> = ({
  appInfo,
  dataRoot,
  checkingUpdate,
  updateResult,
  aboutNotice,
  handleOpenDataDir,
  handleOpenExternalUrl,
  handleCheckUpdate,
  handleCopyEnvInfo,
}) => {
  return (
          <>
            <h2 className="win-section-title">关于</h2>

            <div className="win-about-hero">
              <div className="win-about-brand">
                <img
                  src={appIconUrl}
                  alt={appInfo?.name ?? "Lukit"}
                  className="win-about-logo"
                  draggable={false}
                />
                <div className="win-about-meta">
                  <div className="win-about-name-row">
                    <span className="win-about-name">
                      {appInfo?.name ?? "Lukit"}
                    </span>
                    <span className="win-kbd-pill">
                      v{appInfo?.version ?? "0.1.0"}
                    </span>
                  </div>
                  <div className="win-about-tagline">
                    本地优先、极速唤起的跨平台桌面效率启动器与插件工具箱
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
                  onClick={handleCheckUpdate}
                >
                  <RefreshCw
                    size={13}
                    className={checkingUpdate ? "spin-icon" : ""}
                  />
                  <span>{checkingUpdate ? "检查中..." : "检查更新"}</span>
                </button>
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={handleCopyEnvInfo}
                >
                  <Copy size={13} />
                  <span>复制版本信息</span>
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
                    onClick={() => handleOpenExternalUrl(updateResult.releaseUrl)}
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

            {aboutNotice && (
              <div className="win-inline-notice">{aboutNotice}</div>
            )}

            <SettingsCard
              icon={<GitBranch size={16} />}
              title="GitHub 开源仓库"
              description={appInfo?.repoUrl ?? "https://github.com/taolito/lukit"}
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={() =>
                    handleOpenExternalUrl(
                      appInfo?.repoUrl ?? "https://github.com/taolito/lukit"
                    )
                  }
                >
                  <ExternalLink size={13} />
                  <span>打开仓库</span>
                </button>
              }
            />

            <SettingsCard
              icon={<Sparkles size={16} />}
              title="版本发布与更新日志"
              description="查看历史版本说明、安装包下载与变更记录"
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={() =>
                    handleOpenExternalUrl(
                      appInfo?.releasesUrl ??
                        "https://github.com/taolito/lukit/releases"
                    )
                  }
                >
                  <ExternalLink size={13} />
                  <span>查看 Releases</span>
                </button>
              }
            />

            <SettingsCard
              icon={<Bug size={16} />}
              title="问题反馈与功能建议"
              description="遇到 Bug 或有新插件/功能想法？欢迎在 GitHub Issues 留言"
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={() =>
                    handleOpenExternalUrl(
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

            <SettingsCard
              icon={<FolderOpen size={16} />}
              title="本地数据目录"
              description={appInfo?.dataDir || dataRoot}
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={handleOpenDataDir}
                >
                  <FolderOpen size={13} />
                  <span>打开目录</span>
                </button>
              }
            />
          </>
  );
};
