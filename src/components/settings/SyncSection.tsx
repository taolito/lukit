import React from "react";
import {
  ChevronDown,
  ChevronRight,
  Clock,
  Cloud,
  CloudDownload,
  CloudUpload,
  Lock,
  PlugZap,
  RefreshCw,
  Save,
  ShieldCheck,
} from "lucide-react";
import type {
  LukitConfig,
  SyncEncryptionStatus,
  SyncProtocol,
} from "../../types/config";
import type { SectionFeedback } from "../../hooks/useSettingsController";
import {
  InlineBanner,
  SegmentedControl,
  SettingsExpander,
  SettingsGroup,
  SettingsRow,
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
  davFolder: string;
  setDavFolder: React.Dispatch<React.SetStateAction<string>>;
  davRemotePath: string;
  setDavRemotePath: React.Dispatch<React.SetStateAction<string>>;
  maxPluginSyncKb: number;
  handleMaxPluginSyncKbChange: (kb: number) => void;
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
  syncBusy: "test" | "sync" | "push" | "pull" | null;
  syncDone?: boolean;
  feedback: SectionFeedback | null;
  onDismissFeedback: () => void;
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
  keySaved?: boolean;
  handleToggleSyncEnabled: (enabled: boolean) => void;
  handleProtocolChange: (nextProtocol: SyncProtocol) => void;
  handleToggleAutoSync: (autoSyncEnabled: boolean) => void;
  handleAutoSyncIntervalChange: (autoSyncIntervalMinutes: number) => void;
  handleTestSyncConnection: () => Promise<void>;
  handleSyncOrSave: () => Promise<void>;
  handleConfirmPushSync: () => Promise<void>;
  handleConfirmPullSync: () => Promise<void>;
  handleSaveMasterKey: () => Promise<void>;
  handleConfirmClearKey: () => Promise<void>;
}

const QUOTA_OPTIONS = [
  { value: 32, label: "32 KB" },
  { value: 64, label: "64 KB" },
  { value: 128, label: "128 KB" },
  { value: 256, label: "256 KB" },
];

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
  davFolder,
  setDavFolder,
  davRemotePath,
  setDavRemotePath,
  maxPluginSyncKb,
  handleMaxPluginSyncKbChange,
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
  syncDone = false,
  feedback,
  onDismissFeedback,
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
  keySaved = false,
  handleToggleSyncEnabled,
  handleProtocolChange,
  handleToggleAutoSync,
  handleAutoSyncIntervalChange,
  handleTestSyncConnection,
  handleSyncOrSave,
  handleConfirmPushSync,
  handleConfirmPullSync,
  handleSaveMasterKey,
  handleConfirmClearKey,
}) => {
  const matchedQuota = QUOTA_OPTIONS.some((o) => o.value === maxPluginSyncKb)
    ? maxPluginSyncKb
    : 64;

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">云同步与安全</h2>
          <p className="win-pane-subtitle">
            端到端加密同步配置、插件清单与密钥数据（支持先测试连接再启用）
          </p>
        </div>
        <span className="win-security-badge">
          <ShieldCheck size={13} />
          <span>AES-256-GCM</span>
        </span>
      </header>

      {feedback && (
        <InlineBanner
          tone={feedback.tone}
          message={feedback.message}
          detail={feedback.detail}
          onDismiss={onDismissFeedback}
        />
      )}

      {/* 总开关与协议连接区：关闭同步时仍允许填写凭据与测试连接 */}
      <SettingsGroup settingId="sync-connection">
        <SettingsRow
          icon={<Cloud size={15} />}
          title="启用端到端加密同步"
          description={`${activeMeta.name} · ${formatTimestamp(config.webdav?.lastSyncAt ?? null)}`}
          badge={
            <span
              className={`win-protocol-pill ${activeMeta.nativeReady ? "is-ready" : "is-staged"}`}
            >
              <span className="win-protocol-dot" />
              <span>{activeMeta.nativeReady ? "原生直连" : "可测连"}</span>
            </span>
          }
          action={
            <WinToggleSwitch
              checked={syncEnabled}
              onChange={handleToggleSyncEnabled}
              ariaLabel="启用端到端加密同步"
            />
          }
        />

        <div className="win-sync-form-body">
          <div className="win-sync-row">
            <div className="win-sync-protocol-info">
              <span className="win-sync-label">同步协议</span>
              <span className="win-sync-protocol-hint">{activeMeta.statusText}</span>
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

          {activeProtocol === "webdav" && (
            <div className="win-sync-fields">
              <label className="win-field">
                <span className="win-field-label">服务器地址</span>
                <input
                  type="text"
                  className="win-input win-input-mono"
                  value={davUrl}
                  onChange={(e) => setDavUrl(e.target.value)}
                  placeholder="https://dav.jianguoyun.com/dav/"
                  spellCheck={false}
                />
              </label>
              <div className="win-sync-two-col">
                <label className="win-field">
                  <span className="win-field-label">账号</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={davUser}
                    onChange={(e) => setDavUser(e.target.value)}
                    placeholder="WebDAV 用户名 / 邮箱"
                    spellCheck={false}
                  />
                </label>
                <label className="win-field">
                  <span className="win-field-label">应用专用密码</span>
                  <input
                    type="password"
                    className="win-input win-input-mono"
                    value={davPass}
                    onChange={(e) => setDavPass(e.target.value)}
                    placeholder="输入应用密码（本机加密存储）"
                  />
                </label>
              </div>
            </div>
          )}

          {activeProtocol === "git" && (
            <div className="win-sync-fields">
              <div className="win-sync-url-row">
                <label className="win-field win-flex-1">
                  <span className="win-field-label">Git HTTPS 仓库地址</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={gitRepoUrl}
                    onChange={(e) => setGitRepoUrl(e.target.value)}
                    placeholder="https://github.com/yourname/lukit-sync.git"
                    spellCheck={false}
                  />
                </label>
                <label className="win-field win-branch-field">
                  <span className="win-field-label">分支</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={gitBranch}
                    onChange={(e) => setGitBranch(e.target.value)}
                    placeholder="main"
                    spellCheck={false}
                  />
                </label>
              </div>
              <label className="win-field">
                <span className="win-field-label">Personal Access Token（私有仓库必填）</span>
                <input
                  type="password"
                  className="win-input win-input-mono"
                  value={gitToken}
                  onChange={(e) => setGitToken(e.target.value)}
                  placeholder="ghp_... / GitLab / Gitee Token"
                />
              </label>
            </div>
          )}

          {activeProtocol === "s3" && (
            <div className="win-sync-fields">
              <label className="win-field">
                <span className="win-field-label">Endpoint 地址</span>
                <input
                  type="text"
                  className="win-input win-input-mono"
                  value={s3Endpoint}
                  onChange={(e) => setS3Endpoint(e.target.value)}
                  placeholder="https://<account>.r2.cloudflarestorage.com"
                  spellCheck={false}
                />
              </label>
              <div className="win-sync-two-col">
                <label className="win-field">
                  <span className="win-field-label">Bucket 名称</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={s3Bucket}
                    onChange={(e) => setS3Bucket(e.target.value)}
                    placeholder="lukit-backup"
                    spellCheck={false}
                  />
                </label>
                <label className="win-field">
                  <span className="win-field-label">Region</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={s3Region}
                    onChange={(e) => setS3Region(e.target.value)}
                    placeholder="auto"
                    spellCheck={false}
                  />
                </label>
              </div>
              <div className="win-sync-two-col">
                <label className="win-field">
                  <span className="win-field-label">Access Key ID</span>
                  <input
                    type="text"
                    className="win-input win-input-mono"
                    value={s3AccessKey}
                    onChange={(e) => setS3AccessKey(e.target.value)}
                    placeholder="AKIA..."
                    spellCheck={false}
                  />
                </label>
                <label className="win-field">
                  <span className="win-field-label">Secret Access Key</span>
                  <input
                    type="password"
                    className="win-input win-input-mono"
                    value={s3SecretKey}
                    onChange={(e) => setS3SecretKey(e.target.value)}
                    placeholder="Secret Key（本机加密存储）"
                  />
                </label>
              </div>
            </div>
          )}

          {/* 统一操作栏：测试连接 + 立即同步 / 保存配置 */}
          <div className="win-sync-action-bar">
            <div className="win-sync-scope">
              <span className="win-sync-scope-label">同步范围</span>
              <kbd className="win-kbd-pill">config.json</kbd>
              <kbd className="win-kbd-pill">plugins</kbd>
            </div>
            <div className="win-sync-btn-group">
              <button
                type="button"
                className="win-btn-secondary"
                disabled={syncBusy !== null}
                onClick={() => void handleTestSyncConnection()}
                title={`测试当前表单中 ${activeMeta.name} 的连通性与鉴权`}
              >
                <PlugZap
                  size={13}
                  className={syncBusy === "test" ? "win-spin" : ""}
                />
                <span>{syncBusy === "test" ? "测试中..." : "测试连接"}</span>
              </button>
              <button
                type="button"
                className="win-btn-primary"
                disabled={syncBusy !== null}
                onClick={() => void handleSyncOrSave()}
                title={
                  activeProtocol === "webdav"
                    ? "保存配置并执行本地与云端双向合并同步"
                    : "保存当前协议配置"
                }
              >
                {activeProtocol === "webdav" ? (
                  <RefreshCw
                    size={13}
                    className={syncBusy === "sync" ? "win-spin" : ""}
                  />
                ) : (
                  <Save size={13} />
                )}
                <span>
                  {syncBusy === "sync"
                    ? "同步中..."
                    : syncDone
                      ? activeProtocol === "webdav"
                        ? "已同步 ✓"
                        : "已保存 ✓"
                      : activeProtocol === "webdav"
                        ? "立即同步"
                        : "保存配置"}
                </span>
              </button>
            </div>
          </div>
        </div>
      </SettingsGroup>

      {/* 父子层级：定时自动同步开关 -> 子项同步频率 */}
      <SettingsExpander
        settingId="sync-schedule"
        icon={<Clock size={15} />}
        title="定时自动同步"
        description={
          autoSyncEnabled
            ? activeProtocol === "webdav"
              ? `后台每 ${autoSyncIntervalText} 自动双向合并同步`
              : `已设定每 ${autoSyncIntervalText}（协议原生同步就绪后自动生效）`
            : "开启后按固定周期静默同步，无需手动触发"
        }
        expanded={autoSyncEnabled}
        action={
          <WinToggleSwitch
            checked={autoSyncEnabled}
            onChange={handleToggleAutoSync}
            ariaLabel="定时自动同步"
          />
        }
      >
        <div className="win-sub-inline-row">
          <div className="win-settings-card-text">
            <div className="win-settings-card-title">同步频率</div>
            <div className="win-settings-card-desc">
              空闲状态下无变更时跳过传输，失败后指数退避
            </div>
          </div>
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
      </SettingsExpander>

      {/* 高级路径、加密主密钥与手动覆盖折叠区 */}
      <div className="win-group" data-setting-id="sync-security">
        <div className="win-group-surface">
          <button
            type="button"
            className="win-collapse-trigger"
            aria-expanded={showAdvancedSync}
            onClick={() => setShowAdvancedSync((v) => !v)}
          >
            <div className="win-collapse-trigger-left">
              <span className="win-settings-card-icon">
                <Lock size={15} />
              </span>
              <div className="win-settings-card-text">
                <div className="win-row-title-line">
                  <span className="win-settings-card-title">
                    加密主密钥与高级选项
                  </span>
                  <span
                    className={`win-tag-pill ${encStatus?.configured ? "is-ok" : ""}`}
                  >
                    {encStatus?.configured ? "主密钥已配置" : "未设主密钥"}
                  </span>
                </div>
                <div className="win-settings-card-desc">
                  管理 AES-256-GCM 密钥、远端路径、单插件配额与强制推拉覆盖
                </div>
              </div>
            </div>
            {showAdvancedSync ? (
              <ChevronDown size={15} className="win-muted-icon" />
            ) : (
              <ChevronRight size={15} className="win-muted-icon" />
            )}
          </button>

          {showAdvancedSync && (
            <div className="win-expander-body">
              <div className="win-sub-stack">
                <div className="win-field">
                  <span className="win-field-label">
                    本机加密主密钥（用于加密插件 SK / 敏感字段，绝不上传云端）
                  </span>
                  <div className="win-sync-key-row">
                    <input
                      type="password"
                      className="win-input win-input-mono"
                      value={masterKeyInput}
                      onChange={(e) => {
                        setMasterKeyInput(e.target.value);
                        setConfirmClearKey(false);
                      }}
                      placeholder={
                        encStatus?.configured
                          ? "已配置主密钥（输入新值更新，留空点击可清除）"
                          : "输入至少 4 位加密口令..."
                      }
                    />
                    {confirmClearKey ? (
                      <div className="win-confirm-inline">
                        <button
                          type="button"
                          className="win-btn-warn"
                          onClick={() => void handleConfirmClearKey()}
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
                        onClick={() => void handleSaveMasterKey()}
                      >
                        {keySaved
                          ? "已更新 ✓"
                          : !masterKeyInput.trim() && encStatus?.configured
                            ? "清除密钥"
                            : "保存密钥"}
                      </button>
                    )}
                  </div>
                </div>

                {activeProtocol === "webdav" && (
                  <div className="win-sync-two-col">
                    <label className="win-field">
                      <span className="win-field-label">远端同步目录</span>
                      <input
                        type="text"
                        className="win-input win-input-mono"
                        value={davFolder}
                        onChange={(e) => setDavFolder(e.target.value)}
                        placeholder="lukit"
                        spellCheck={false}
                      />
                    </label>
                    <label className="win-field">
                      <span className="win-field-label">远端文件名</span>
                      <input
                        type="text"
                        className="win-input win-input-mono"
                        value={davRemotePath}
                        onChange={(e) => setDavRemotePath(e.target.value)}
                        placeholder="lukit-sync.json"
                        spellCheck={false}
                      />
                    </label>
                  </div>
                )}

                <div className="win-sub-inline-row">
                  <div className="win-settings-card-text">
                    <div className="win-settings-card-title">单插件同步配额上限</div>
                    <div className="win-settings-card-desc">
                      限制单个插件 sync-data.json 体积，防止同步包膨胀
                    </div>
                  </div>
                  <SegmentedControl<number>
                    value={matchedQuota}
                    onChange={handleMaxPluginSyncKbChange}
                    options={QUOTA_OPTIONS}
                  />
                </div>

                {activeProtocol === "webdav" && (
                  <div className="win-sync-manual-row">
                    <div className="win-settings-card-text">
                      <div className="win-settings-card-title">强制单向覆盖</div>
                      <div className="win-settings-card-desc">
                        常规同步会自动三方合并；仅在修复冲突时使用强制覆盖
                      </div>
                    </div>
                    <div className="win-sync-manual-actions">
                      {confirmPullSync ? (
                        <div className="win-confirm-inline">
                          <button
                            type="button"
                            className="win-btn-warn"
                            disabled={syncBusy !== null}
                            onClick={() => void handleConfirmPullSync()}
                          >
                            {syncBusy === "pull" ? "拉取中..." : "确认覆盖本地"}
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
                            onClick={() => void handleConfirmPushSync()}
                          >
                            {syncBusy === "push" ? "推送中..." : "确认覆盖云端"}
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
                )}
              </div>
            </div>
          )}
        </div>
      </div>
    </>
  );
};
