import React from "react";
import {
  Clock,
  Cloud,
  CloudDownload,
  CloudUpload,
  Lock,
  RefreshCw,
  Save,
  ShieldCheck,
} from "lucide-react";
import type {
  LukitConfig,
  SyncEncryptionStatus,
  SyncProtocol,
} from "../../types/config";
import {
  SegmentedControl,
  SettingsCard,
  WinToggleSwitch,
} from "./FluentControls";
import { PROTOCOL_META, formatTimestamp } from "./constants";

export interface SyncSectionProps {
  config: LukitConfig;
  activeProtocol: SyncProtocol;
  syncEnabled: boolean;
  activeMeta: (typeof PROTOCOL_META)[SyncProtocol];
  autoSyncEnabled: boolean;
  autoSyncInterval: number;
  autoSyncIntervalText: string;
  davUrl: string;
  setDavUrl: React.Dispatch<React.SetStateAction<string>>;
  davUser: string;
  setDavUser: React.Dispatch<React.SetStateAction<string>>;
  davPass: string;
  setDavPass: React.Dispatch<React.SetStateAction<string>>;
  gitRepoUrl: string;
  setGitRepoUrl: React.Dispatch<React.SetStateAction<string>>;
  gitBranch: string;
  setGitBranch: React.Dispatch<React.SetStateAction<string>>;
  gitToken: string;
  setGitToken: React.Dispatch<React.SetStateAction<string>>;
  s3Endpoint: string;
  setS3Endpoint: React.Dispatch<React.SetStateAction<string>>;
  s3Bucket: string;
  setS3Bucket: React.Dispatch<React.SetStateAction<string>>;
  s3Region: string;
  setS3Region: React.Dispatch<React.SetStateAction<string>>;
  s3AccessKey: string;
  setS3AccessKey: React.Dispatch<React.SetStateAction<string>>;
  s3SecretKey: string;
  setS3SecretKey: React.Dispatch<React.SetStateAction<string>>;
  syncBusy: "sync" | "push" | "pull" | null;
  syncNotice: string | null;
  showAdvancedSync: boolean;
  setShowAdvancedSync: React.Dispatch<React.SetStateAction<boolean>>;
  confirmPullSync: boolean;
  setConfirmPullSync: React.Dispatch<React.SetStateAction<boolean>>;
  confirmPushSync: boolean;
  setConfirmPushSync: React.Dispatch<React.SetStateAction<boolean>>;
  confirmClearKey: boolean;
  setConfirmClearKey: React.Dispatch<React.SetStateAction<boolean>>;
  encStatus: SyncEncryptionStatus | null;
  masterKeyInput: string;
  setMasterKeyInput: React.Dispatch<React.SetStateAction<string>>;
  cryptoNotice: string | null;
  handleToggleSyncEnabled: (enabled: boolean) => void;
  handleProtocolChange: (nextProtocol: SyncProtocol) => void;
  handleToggleAutoSync: (autoSyncEnabled: boolean) => void;
  handleAutoSyncIntervalChange: (autoSyncIntervalMinutes: number) => void;
  handleSyncOrSave: () => Promise<void>;
  handleConfirmPushSync: () => Promise<void>;
  handleConfirmPullSync: () => Promise<void>;
  handleSaveMasterKey: () => Promise<void>;
  handleConfirmClearKey: () => Promise<void>;
}

export const SyncSection: React.FC<SyncSectionProps> = ({
  config,
  activeProtocol,
  syncEnabled,
  activeMeta,
  autoSyncEnabled,
  autoSyncInterval,
  autoSyncIntervalText,
  davUrl,
  setDavUrl,
  davUser,
  setDavUser,
  davPass,
  setDavPass,
  gitRepoUrl,
  setGitRepoUrl,
  gitBranch,
  setGitBranch,
  gitToken,
  setGitToken,
  s3Endpoint,
  setS3Endpoint,
  s3Bucket,
  setS3Bucket,
  s3Region,
  setS3Region,
  s3AccessKey,
  setS3AccessKey,
  s3SecretKey,
  setS3SecretKey,
  syncBusy,
  syncNotice,
  showAdvancedSync,
  setShowAdvancedSync,
  confirmPullSync,
  setConfirmPullSync,
  confirmPushSync,
  setConfirmPushSync,
  confirmClearKey,
  setConfirmClearKey,
  encStatus,
  masterKeyInput,
  setMasterKeyInput,
  cryptoNotice,
  handleToggleSyncEnabled,
  handleProtocolChange,
  handleToggleAutoSync,
  handleAutoSyncIntervalChange,
  handleSyncOrSave,
  handleConfirmPushSync,
  handleConfirmPullSync,
  handleSaveMasterKey,
  handleConfirmClearKey,
}) => {
  return (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">云同步与加密</h2>
                <p className="win-pane-subtitle">
                  跨设备加密同步本地配置与插件清单，各协议配置独立保存、互不覆盖
                </p>
              </div>
              <span className="win-security-badge">
                <ShieldCheck size={13} />
                <span>AES-256-GCM</span>
              </span>
            </header>

            <SettingsCard
              icon={<Cloud size={16} />}
              title="启用端到端加密同步"
              description={`当前生效协议：${activeMeta.name} · ${formatTimestamp(config.webdav?.lastSyncAt ?? null)}`}
              action={
                <WinToggleSwitch
                  checked={syncEnabled}
                  onChange={handleToggleSyncEnabled}
                  ariaLabel="启用端到端加密同步"
                />
              }
            />

            <div
              className={`win-sync-panel ${syncEnabled ? "" : "is-dimmed"}`}
              aria-disabled={!syncEnabled}
            >
              <div className="win-sync-row">
                <div className="win-sync-protocol-info">
                  <span className="win-sync-label">同步后端协议</span>
                  <span
                    className={`win-protocol-pill ${activeMeta.nativeReady ? "is-ready" : "is-staged"}`}
                  >
                    <span className="win-protocol-dot" />
                    <span>
                      当前：{activeMeta.name}（{activeMeta.statusText}）
                    </span>
                  </span>
                </div>
                <SegmentedControl<SyncProtocol>
                  value={activeProtocol}
                  onChange={handleProtocolChange}
                  options={[
                    { value: "webdav", label: "WebDAV" },
                    { value: "git", label: "Git 仓库" },
                    { value: "s3", label: "S3 对象存储" },
                  ]}
                />
              </div>

              {/* 按协议彻底隔离的专属表单区 */}
              {activeProtocol === "webdav" && (
                <>
                  <div className="win-sync-field-label">WebDAV 服务器地址</div>
                  <div className="win-sync-url-row">
                    <input
                      type="text"
                      className="win-mono-input"
                      value={davUrl}
                      onChange={(e) => setDavUrl(e.target.value)}
                      placeholder="https://dav.jianguoyun.com/dav/"
                      spellCheck={false}
                    />
                    <button
                      type="button"
                      className="win-btn-primary"
                      disabled={syncBusy !== null}
                      onClick={handleSyncOrSave}
                      title="对比本地与云端配置，执行字段级合并并将变更推送到云端"
                    >
                      <RefreshCw size={13} />
                      <span>
                        {syncBusy === "sync" ? "同步中..." : "立即同步"}
                      </span>
                    </button>
                  </div>
                </>
              )}

              {activeProtocol === "git" && (
                <>
                  <div className="win-sync-field-label">
                    Git 远端仓库地址与分支
                  </div>
                  <div className="win-sync-url-row">
                    <input
                      type="text"
                      className="win-mono-input"
                      value={gitRepoUrl}
                      onChange={(e) => setGitRepoUrl(e.target.value)}
                      placeholder="https://github.com/yourname/lukit-sync.git"
                      spellCheck={false}
                    />
                    <input
                      type="text"
                      className="win-mono-input win-branch-input"
                      value={gitBranch}
                      onChange={(e) => setGitBranch(e.target.value)}
                      placeholder="main"
                      spellCheck={false}
                    />
                    <button
                      type="button"
                      className="win-btn-primary"
                      onClick={handleSyncOrSave}
                    >
                      <Save size={13} />
                      <span>保存配置</span>
                    </button>
                  </div>
                </>
              )}

              {activeProtocol === "s3" && (
                <>
                  <div className="win-sync-field-label">
                    S3 Endpoint、Bucket 与 Region
                  </div>
                  <div className="win-sync-url-row">
                    <input
                      type="text"
                      className="win-mono-input"
                      value={s3Endpoint}
                      onChange={(e) => setS3Endpoint(e.target.value)}
                      placeholder="https://<account>.r2.cloudflarestorage.com"
                      spellCheck={false}
                    />
                    <button
                      type="button"
                      className="win-btn-primary"
                      onClick={handleSyncOrSave}
                    >
                      <Save size={13} />
                      <span>保存配置</span>
                    </button>
                  </div>
                  <div className="win-sync-two-col">
                    <input
                      type="text"
                      className="win-mono-input"
                      value={s3Bucket}
                      onChange={(e) => setS3Bucket(e.target.value)}
                      placeholder="Bucket 名称（如 lukit-backup）"
                      spellCheck={false}
                    />
                    <input
                      type="text"
                      className="win-mono-input"
                      value={s3Region}
                      onChange={(e) => setS3Region(e.target.value)}
                      placeholder="Region（默认 auto）"
                      spellCheck={false}
                    />
                  </div>
                </>
              )}

              <div className="win-sync-schedule-box">
                <div className="win-sync-schedule-head">
                  <div className="win-sync-schedule-info">
                    <div className="win-sync-schedule-title">
                      <Clock size={13} />
                      <span>定时自动同步</span>
                    </div>
                    <div className="win-sync-schedule-desc">
                      {autoSyncEnabled
                        ? activeProtocol === "webdav"
                          ? `已开启：启动时自动检查拉取，每 ${autoSyncIntervalText} 双向合并并补装缺失插件`
                          : `已开启定时配置（每 ${autoSyncIntervalText}），当前协议原生直连接入后自动生效`
                        : "启用 WebDAV 后启动时会自动检查合并，开启定时后按间隔后台双向同步"}
                    </div>
                  </div>
                  <WinToggleSwitch
                    checked={autoSyncEnabled}
                    onChange={handleToggleAutoSync}
                    ariaLabel="定时自动同步"
                  />
                </div>
                {autoSyncEnabled && (
                  <div className="win-sync-schedule-freq">
                    <span className="win-sync-scope-label">同步频率</span>
                    <SegmentedControl<number>
                      value={autoSyncInterval}
                      onChange={handleAutoSyncIntervalChange}
                      options={[
                        { value: 15, label: "15 分钟" },
                        { value: 30, label: "30 分钟" },
                        { value: 60, label: "1 小时" },
                        { value: 360, label: "6 小时" },
                        { value: 1440, label: "24 小时" },
                      ]}
                    />
                  </div>
                )}
              </div>

              <div className="win-sync-footer">
                <div className="win-sync-scope">
                  <span className="win-sync-scope-label">同步范围</span>
                  <kbd className="win-kbd-pill">config.json</kbd>
                  <kbd className="win-kbd-pill">community-plugins.json</kbd>
                </div>
                <button
                  type="button"
                  className="win-link-btn"
                  onClick={() => setShowAdvancedSync((v) => !v)}
                >
                  {showAdvancedSync
                    ? "收起凭据与拉取/推送"
                    : activeProtocol === "webdav"
                      ? "账号密码 / 拉取与推送 / 主密钥"
                      : "访问令牌 / 本机主密钥"}
                </button>
              </div>

              {showAdvancedSync && (
                <div className="win-sync-advanced">
                  {activeProtocol === "webdav" && (
                    <>
                      <div className="win-sync-two-col">
                        <input
                          type="text"
                          className="win-mono-input"
                          value={davUser}
                          onChange={(e) => setDavUser(e.target.value)}
                          placeholder="WebDAV 账号"
                          spellCheck={false}
                        />
                        <input
                          type="password"
                          className="win-mono-input"
                          value={davPass}
                          onChange={(e) => setDavPass(e.target.value)}
                          placeholder="WebDAV 应用密码"
                        />
                      </div>
                      <div className="win-sync-manual-row">
                        <span className="win-sync-scope-label">
                          手动覆盖操作
                        </span>
                        <div className="win-sync-manual-actions">
                          {confirmPullSync ? (
                            <div className="win-confirm-inline">
                              <button
                                type="button"
                                className="win-btn-warn"
                                disabled={syncBusy !== null}
                                onClick={handleConfirmPullSync}
                              >
                                {syncBusy === "pull"
                                  ? "拉取中..."
                                  : "确认覆盖本地"}
                              </button>
                              <button
                                type="button"
                                className="win-btn-secondary"
                                onClick={() => setConfirmPullSync(false)}
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <button
                              type="button"
                              className="win-btn-secondary"
                              disabled={syncBusy !== null}
                              onClick={() => {
                                setConfirmPushSync(false);
                                setConfirmPullSync(true);
                              }}
                            >
                              <CloudDownload size={13} />
                              <span>拉取覆盖本地</span>
                            </button>
                          )}

                          {confirmPushSync ? (
                            <div className="win-confirm-inline">
                              <button
                                type="button"
                                className="win-btn-warn"
                                disabled={syncBusy !== null}
                                onClick={handleConfirmPushSync}
                              >
                                {syncBusy === "push"
                                  ? "推送中..."
                                  : "确认覆盖云端"}
                              </button>
                              <button
                                type="button"
                                className="win-btn-secondary"
                                onClick={() => setConfirmPushSync(false)}
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <button
                              type="button"
                              className="win-btn-secondary"
                              disabled={syncBusy !== null}
                              onClick={() => {
                                setConfirmPullSync(false);
                                setConfirmPushSync(true);
                              }}
                            >
                              <CloudUpload size={13} />
                              <span>推送覆盖云端</span>
                            </button>
                          )}
                        </div>
                      </div>
                    </>
                  )}

                  {activeProtocol === "git" && (
                    <div className="win-sync-key-row">
                      <input
                        type="password"
                        className="win-mono-input"
                        value={gitToken}
                        onChange={(e) => setGitToken(e.target.value)}
                        placeholder="Git Personal Access Token（PAT）"
                      />
                      <button
                        type="button"
                        className="win-btn-secondary"
                        onClick={handleSyncOrSave}
                      >
                        保存 Token
                      </button>
                    </div>
                  )}

                  {activeProtocol === "s3" && (
                    <div className="win-sync-two-col">
                      <input
                        type="text"
                        className="win-mono-input"
                        value={s3AccessKey}
                        onChange={(e) => setS3AccessKey(e.target.value)}
                        placeholder="S3 Access Key ID"
                        spellCheck={false}
                      />
                      <input
                        type="password"
                        className="win-mono-input"
                        value={s3SecretKey}
                        onChange={(e) => setS3SecretKey(e.target.value)}
                        placeholder="S3 Secret Access Key"
                      />
                    </div>
                  )}

                  <div className="win-sync-key-row">
                    <Lock size={13} className="win-muted-icon" />
                    <input
                      type="password"
                      className="win-mono-input"
                      value={masterKeyInput}
                      onChange={(e) => {
                        setMasterKeyInput(e.target.value);
                        setConfirmClearKey(false);
                      }}
                      placeholder={
                        encStatus?.configured
                          ? "已配置本机主密钥（留空点击可清除，输入新密码可更新）"
                          : "设置端到端加密主密钥（仅存本机）"
                      }
                    />
                    {confirmClearKey ? (
                      <div className="win-confirm-inline">
                        <button
                          type="button"
                          className="win-btn-warn"
                          onClick={handleConfirmClearKey}
                        >
                          确认清除
                        </button>
                        <button
                          type="button"
                          className="win-btn-secondary"
                          onClick={() => setConfirmClearKey(false)}
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        className="win-btn-secondary"
                        onClick={handleSaveMasterKey}
                      >
                        {!masterKeyInput.trim() && encStatus?.configured
                          ? "清除密钥"
                          : "保存密钥"}
                      </button>
                    )}
                  </div>
                  {cryptoNotice && (
                    <div className="win-inline-notice">{cryptoNotice}</div>
                  )}
                </div>
              )}

              {syncNotice && (
                <div className="win-inline-notice">{syncNotice}</div>
              )}
            </div>
          </>
  );
};
