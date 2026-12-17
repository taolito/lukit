import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Cloud,
  CloudDownload,
  CloudUpload,
  Copy,
  EyeOff,
  FileCode2,
  FolderOpen,
  HardDrive,
  History,
  Keyboard,
  Languages,
  Layers,
  Lock,
  Palette,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
} from "lucide-react";
import type {
  LukitConfig,
  MaterialMode,
  SyncProtocol,
  ThemeMode,
} from "../types/config";
import {
  SegmentedControl,
  SettingsCard,
  ThemeThumbCard,
  WinToggleSwitch,
} from "./settings/FluentControls";

type SettingsSection =
  | "appearance"
  | "behavior"
  | "sync"
  | "config"
  | "shortcuts";

interface SyncReport {
  syncedAt: number;
  pluginCount: number;
  totalBytes: number;
  remoteUrl: string;
}

interface PullSyncResponse {
  config: LukitConfig;
  report: SyncReport;
}

interface SyncEncryptionStatus {
  configured: boolean;
  keyFile: string;
  maxPluginSyncKb: number;
}

interface SettingsViewProps {
  config: LukitConfig;
  appCount: number;
  dataRoot: string;
  filterQuery: string;
  onUpdateConfig: (next: LukitConfig) => Promise<void>;
  onApplyRemoteConfig: (synced: LukitConfig) => void;
  onRescanned: (count: number) => void;
}

const KEYWORD_ROUTES: Array<{ section: SettingsSection; keywords: string[] }> = [
  {
    section: "appearance",
    keywords: [
      "外观",
      "材质",
      "主题",
      "深色",
      "浅色",
      "色彩",
      "mica",
      "acrylic",
      "亚克力",
      "柔雾",
      "冰霜",
      "失焦",
      "隐藏",
      "dark",
      "light",
    ],
  },
  {
    section: "behavior",
    keywords: [
      "最近",
      "上限",
      "启动",
      "检索",
      "拼音",
      "正则",
      "扫描",
      "索引",
      "uwp",
      "recent",
      "pinyin",
      "regex",
      "scan",
    ],
  },
  {
    section: "sync",
    keywords: [
      "同步",
      "webdav",
      "git",
      "s3",
      "云",
      "加密",
      "解密",
      "密钥",
      "隐私",
      "aes",
      "sync",
      "crypto",
    ],
  },
  {
    section: "config",
    keywords: ["配置", "本地", "json", "路径", "目录", "数据", "config"],
  },
  {
    section: "shortcuts",
    keywords: [
      "快捷",
      "按键",
      "热键",
      "hotkey",
      "shortcut",
      "alt",
      "esc",
      "backspace",
      "网格",
    ],
  },
];

const PROTOCOL_PLACEHOLDERS: Record<SyncProtocol, string> = {
  webdav: "https://dav.example.com/dav/",
  git: "https://github.com/yourname/lukit-sync.git",
  s3: "s3://your-bucket/lukit-sync/",
};

function formatKeyEventToHotkey(e: KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
    return null;
  }

  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");

  let keyName: string | null = null;
  if (e.code === "Space" || e.key === " ") {
    keyName = "Space";
  } else if (/^Key[A-Z]$/.test(e.code)) {
    keyName = e.code.slice(3);
  } else if (/^Digit[0-9]$/.test(e.code)) {
    keyName = e.code.slice(5);
  } else if (/^F([1-9]|1[0-2])$/.test(e.code)) {
    keyName = e.code;
  } else if (e.code === "Backquote") {
    keyName = "`";
  } else if (e.code === "Minus") {
    keyName = "-";
  } else if (e.code === "Equal") {
    keyName = "=";
  } else if (e.code === "Tab") {
    keyName = "Tab";
  }

  if (!keyName) return null;
  if (mods.length === 0 && !/^F([1-9]|1[0-2])$/.test(keyName)) {
    return null;
  }

  return [...mods, keyName].join("+");
}

function formatTimestamp(unixSecs: number | null): string {
  if (!unixSecs) return "尚未执行云端同步";
  try {
    return `最近同步：${new Date(unixSecs * 1000).toLocaleString()}`;
  } catch {
    return "最近同步：已完成";
  }
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  config,
  appCount,
  dataRoot,
  filterQuery,
  onUpdateConfig,
  onApplyRemoteConfig,
  onRescanned,
}) => {
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [rescanning, setRescanning] = useState(false);
  const [copied, setCopied] = useState(false);

  // 快捷键录制
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [hotkeyFeedback, setHotkeyFeedback] = useState<string | null>(null);

  // 云同步与加密
  const protocol: SyncProtocol =
    config.webdav?.protocol === "git" || config.webdav?.protocol === "s3"
      ? config.webdav.protocol
      : "webdav";
  const [davUrl, setDavUrl] = useState(config.webdav?.url ?? "");
  const [davUser, setDavUser] = useState(config.webdav?.username ?? "");
  const [davPass, setDavPass] = useState(config.webdav?.password ?? "");
  const [syncBusy, setSyncBusy] = useState<"push" | "pull" | null>(null);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);
  const [showAdvancedSync, setShowAdvancedSync] = useState(false);

  const [encStatus, setEncStatus] = useState<SyncEncryptionStatus | null>(null);
  const [masterKeyInput, setMasterKeyInput] = useState("");
  const [cryptoNotice, setCryptoNotice] = useState<string | null>(null);

  useEffect(() => {
    setDavUrl(config.webdav?.url ?? "");
    setDavUser(config.webdav?.username ?? "");
    setDavPass(config.webdav?.password ?? "");
  }, [config.webdav]);

  useEffect(() => {
    invoke<SyncEncryptionStatus>("get_sync_encryption_status")
      .then(setEncStatus)
      .catch(() => {});
  }, []);

  // 顶部搜索框关键词自动跳转对应设置分区
  useEffect(() => {
    const q = filterQuery.trim().toLowerCase();
    if (!q) return;
    for (const route of KEYWORD_ROUTES) {
      if (route.keywords.some((kw) => q.includes(kw) || kw.includes(q))) {
        setSection(route.section);
        break;
      }
    }
  }, [filterQuery]);

  // 快捷键录制捕获
  useEffect(() => {
    if (!recordingHotkey) {
      delete document.body.dataset.recordingHotkey;
      return;
    }
    document.body.dataset.recordingHotkey = "true";

    const onKeyDown = async (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.key === "Escape") {
        setRecordingHotkey(false);
        setHotkeyFeedback("已取消快捷键录制");
        return;
      }

      const combo = formatKeyEventToHotkey(e);
      if (!combo) {
        setHotkeyFeedback("请按下修饰键（Ctrl/Alt/Shift/Win）+ 主键，或按 Esc 取消");
        return;
      }

      setRecordingHotkey(false);
      try {
        const updated = await invoke<LukitConfig>("update_hotkey", {
          hotkey: combo,
        });
        onApplyRemoteConfig(updated);
        setHotkeyFeedback(`已生效：${updated.shortcut}`);
      } catch (err) {
        setHotkeyFeedback(String(err));
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      delete document.body.dataset.recordingHotkey;
    };
  }, [recordingHotkey, onApplyRemoteConfig]);

  const configJsonText = useMemo(() => {
    const redacted = {
      ...config,
      webdav: {
        ...config.webdav,
        password: config.webdav?.password ? "••••••••" : "",
      },
    };
    return JSON.stringify(redacted, null, 2);
  }, [config]);

  const shortcutKeys = useMemo(() => {
    const raw = (config.shortcut || "Alt+Space").trim();
    return raw
      .split("+")
      .map((s) => s.trim())
      .filter(Boolean);
  }, [config.shortcut]);

  const handleThemeChange = (theme: ThemeMode) => {
    onUpdateConfig({ ...config, theme });
  };

  const handleMaterialChange = (material: MaterialMode) => {
    onUpdateConfig({ ...config, material });
  };

  const handleHideOnBlurChange = (hideOnBlur: boolean) => {
    onUpdateConfig({
      ...config,
      window: { ...config.window, hideOnBlur },
    });
  };

  const handleMaxRecentChange = (maxRecentItems: number) => {
    onUpdateConfig({ ...config, maxRecentItems });
  };

  const handlePinyinChange = (pinyin: boolean) => {
    onUpdateConfig({
      ...config,
      search: { ...config.search, pinyin },
    });
  };

  const handleRegexMatchChange = (regexMatch: boolean) => {
    onUpdateConfig({
      ...config,
      search: { ...config.search, regexMatch },
    });
  };

  const handleRescan = async () => {
    setRescanning(true);
    try {
      const count = await invoke<number>("rescan_apps");
      onRescanned(count);
    } finally {
      setRescanning(false);
    }
  };

  const handleToggleSyncEnabled = (enabled: boolean) => {
    onUpdateConfig({
      ...config,
      webdav: {
        ...config.webdav,
        protocol,
        url: davUrl.trim(),
        username: davUser.trim(),
        password: davPass,
        enabled,
        encryptEnabled: enabled ? true : config.webdav.encryptEnabled,
      },
    });
  };

  const handleProtocolChange = (nextProtocol: SyncProtocol) => {
    setSyncNotice(null);
    onUpdateConfig({
      ...config,
      webdav: {
        ...config.webdav,
        protocol: nextProtocol,
        url: davUrl.trim(),
        username: davUser.trim(),
        password: davPass,
      },
    });
  };

  const handleSyncNow = async () => {
    const trimmedUrl = davUrl.trim();
    const nextWebdav = {
      ...config.webdav,
      enabled: true,
      protocol,
      url: trimmedUrl,
      username: davUser.trim(),
      password: davPass,
      syncFolder: config.webdav?.syncFolder || "lukit",
      remotePath: config.webdav?.remotePath || "lukit-sync.json",
    };

    await onUpdateConfig({ ...config, webdav: nextWebdav });

    if (protocol !== "webdav") {
      setSyncNotice(
        `已保存 ${protocol === "git" ? "Git 仓库" : "S3 对象存储"} 同步配置，当前版本原生直连仅支持 WebDAV 协议。`
      );
      return;
    }

    if (!trimmedUrl) {
      setSyncNotice("请先输入有效的 WebDAV 远端地址");
      return;
    }

    setSyncBusy("push");
    setSyncNotice(null);
    try {
      const report = await invoke<SyncReport>("webdav_sync_push");
      const refreshed = await invoke<LukitConfig>("get_config");
      onApplyRemoteConfig(refreshed);
      setSyncNotice(
        `同步成功：已上传配置与 ${report.pluginCount} 个插件数据（${(report.totalBytes / 1024).toFixed(1)} KB）`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handlePullSync = async () => {
    if (protocol !== "webdav" || !davUrl.trim()) {
      setSyncNotice("拉取恢复需要已配置的 WebDAV 远端地址");
      return;
    }
    setSyncBusy("pull");
    setSyncNotice(null);
    try {
      await onUpdateConfig({
        ...config,
        webdav: {
          ...config.webdav,
          enabled: true,
          protocol,
          url: davUrl.trim(),
          username: davUser.trim(),
          password: davPass,
        },
      });
      const resp = await invoke<PullSyncResponse>("webdav_sync_pull");
      onApplyRemoteConfig(resp.config);
      setSyncNotice(
        `拉取成功：已恢复软件配置及 ${resp.report.pluginCount} 个插件同步数据`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handleSaveMasterKey = async () => {
    setCryptoNotice(null);
    try {
      const configured = await invoke<boolean>("set_sync_encryption_key", {
        passphrase: masterKeyInput,
      });
      setMasterKeyInput("");
      const status = await invoke<SyncEncryptionStatus>(
        "get_sync_encryption_status"
      );
      setEncStatus(status);
      setCryptoNotice(
        configured ? "端到端加密主密钥已更新（仅存本机）" : "已清除本机加密主密钥"
      );
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  const handleOpenDataDir = async () => {
    try {
      await invoke("open_data_dir");
    } catch (err) {
      console.error("[lukit] open_data_dir failed:", err);
    }
  };

  const handleCopyConfig = async () => {
    try {
      await navigator.clipboard.writeText(configJsonText);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  };

  const handleResetHotkey = async () => {
    try {
      const updated = await invoke<LukitConfig>("update_hotkey", {
        hotkey: "Alt+Space",
      });
      onApplyRemoteConfig(updated);
      setHotkeyFeedback("已恢复默认快捷键 Alt+Space");
    } catch (err) {
      setHotkeyFeedback(String(err));
    }
  };

  const syncEnabled = Boolean(config.webdav?.enabled);

  return (
    <div className="win-settings-layout">
      {/* 左侧 3 列 Fluent NavigationView */}
      <aside className="win-settings-sidebar" aria-label="设置导航">
        <div className="win-nav-group">
          <button
            type="button"
            className={`win-nav-item ${section === "appearance" ? "is-active" : ""}`}
            onClick={() => setSection("appearance")}
          >
            <Palette size={15} />
            <span>外观与材质</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>启动与检索</span>
          </button>
        </div>

        <div className="win-nav-group">
          <div className="win-nav-group-label">系统与数据</div>
          <button
            type="button"
            className={`win-nav-item ${section === "sync" ? "is-active" : ""}`}
            onClick={() => setSection("sync")}
          >
            <Cloud size={15} />
            <span>云同步与加密</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "config" ? "is-active" : ""}`}
            onClick={() => setSection("config")}
          >
            <FileCode2 size={15} />
            <span>本地配置</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "shortcuts" ? "is-active" : ""}`}
            onClick={() => setSection("shortcuts")}
          >
            <Keyboard size={15} />
            <span>快捷键</span>
          </button>
        </div>
      </aside>

      {/* 右侧 9 列 WinUI 3 内容区 */}
      <section className="win-settings-content">
        {section === "appearance" && (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">外观与材质</h2>
                <p className="win-pane-subtitle">
                  自定义色彩主题、窗口柔雾表面材质与失焦隐藏行为，变更实时生效
                </p>
              </div>
            </header>

            <div className="win-section-block">
              <div className="win-block-label">色彩模式</div>
              <div className="win-theme-grid">
                <ThemeThumbCard
                  mode="dark"
                  label="深色柔雾"
                  active={config.theme === "dark"}
                  onSelect={handleThemeChange}
                />
                <ThemeThumbCard
                  mode="light"
                  label="浅色冰霜"
                  active={config.theme === "light"}
                  onSelect={handleThemeChange}
                />
                <ThemeThumbCard
                  mode="system"
                  label="跟随系统"
                  active={config.theme === "system"}
                  onSelect={handleThemeChange}
                />
              </div>
            </div>

            <SettingsCard
              icon={<Layers size={16} />}
              title="窗口表面材质"
              description="默认使用高不透明 Mica 柔雾，彻底避免底层窗口文字透出干扰"
              action={
                <SegmentedControl<MaterialMode>
                  value={config.material || "mica"}
                  onChange={handleMaterialChange}
                  options={[
                    { value: "mica", label: "Mica 柔雾" },
                    { value: "acrylic", label: "Acrylic" },
                  ]}
                />
              }
            />

            <SettingsCard
              icon={<EyeOff size={16} />}
              title="失焦时自动隐藏窗口"
              description="切换到其他桌面应用时自动收起 Lukit 悬浮主窗"
              action={
                <WinToggleSwitch
                  checked={config.window.hideOnBlur}
                  onChange={handleHideOnBlurChange}
                  ariaLabel="失焦时自动隐藏窗口"
                />
              }
            />
          </>
        )}

        {section === "behavior" && (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">启动与检索</h2>
                <p className="win-pane-subtitle">
                  控制最近打开磁贴数量、中文拼音检索、插件正则直达与本地应用索引
                </p>
              </div>
            </header>

            <SettingsCard
              icon={<History size={16} />}
              title="最近打开显示上限"
              description="空输入状态下 7 列正方形瓷贴展示的最近使用项数量"
              action={
                <SegmentedControl<number>
                  value={
                    [5, 8, 10].includes(config.maxRecentItems)
                      ? config.maxRecentItems
                      : 5
                  }
                  onChange={handleMaxRecentChange}
                  options={[
                    { value: 5, label: "5 项" },
                    { value: 8, label: "8 项" },
                    { value: 10, label: "10 项" },
                  ]}
                />
              }
            />

            <SettingsCard
              icon={<Languages size={16} />}
              title="中文全拼与首字母检索"
              description="使用 nucleo-matcher 索引，应用始终优先于插件"
              action={
                <WinToggleSwitch
                  checked={config.search.pinyin}
                  onChange={handlePinyinChange}
                  ariaLabel="中文全拼与首字母检索"
                />
              }
            />

            <SettingsCard
              icon={<Sparkles size={16} />}
              title="插件正则自动识别"
              description="粘贴 JSON、色值或输入算式时自动置顶匹配插件"
              action={
                <WinToggleSwitch
                  checked={config.search.regexMatch ?? true}
                  onChange={handleRegexMatchChange}
                  ariaLabel="插件正则自动识别"
                />
              }
            />

            <SettingsCard
              icon={<HardDrive size={16} />}
              title="本地应用与 UWP 索引"
              description={`当前已索引 ${appCount} 个应用（含系统工具与 Microsoft Store 应用）`}
              action={
                <button
                  type="button"
                  className="win-btn-secondary"
                  disabled={rescanning}
                  onClick={handleRescan}
                >
                  <RefreshCw
                    size={13}
                    className={rescanning ? "is-spinning" : ""}
                  />
                  <span>{rescanning ? "扫描中..." : "重新扫描"}</span>
                </button>
              }
            />
          </>
        )}

        {section === "sync" && (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">云同步与加密</h2>
                <p className="win-pane-subtitle">
                  跨设备加密同步本地配置与插件清单，主密钥仅保留在本机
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
              description={formatTimestamp(config.webdav?.lastSyncAt ?? null)}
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
                <span className="win-sync-label">同步后端协议</span>
                <SegmentedControl<SyncProtocol>
                  value={protocol}
                  onChange={handleProtocolChange}
                  options={[
                    { value: "webdav", label: "WebDAV" },
                    { value: "git", label: "Git 仓库" },
                    { value: "s3", label: "S3 对象存储" },
                  ]}
                />
              </div>

              <div className="win-sync-url-row">
                <input
                  type="text"
                  className="win-mono-input"
                  value={davUrl}
                  onChange={(e) => setDavUrl(e.target.value)}
                  placeholder={PROTOCOL_PLACEHOLDERS[protocol]}
                  spellCheck={false}
                />
                <button
                  type="button"
                  className="win-btn-primary"
                  disabled={syncBusy !== null}
                  onClick={handleSyncNow}
                >
                  <CloudUpload size={13} />
                  <span>{syncBusy === "push" ? "同步中..." : "立即同步"}</span>
                </button>
              </div>

              <div className="win-sync-footer">
                <div className="win-sync-scope">
                  <span className="win-sync-scope-label">同步范围</span>
                  <kbd className="win-kbd-pill">config.json</kbd>
                  <kbd className="win-kbd-pill">stores.json</kbd>
                  <kbd className="win-kbd-pill">community-plugins.json</kbd>
                </div>
                <button
                  type="button"
                  className="win-link-btn"
                  onClick={() => setShowAdvancedSync((v) => !v)}
                >
                  {showAdvancedSync ? "收起凭据与密钥" : "凭据 / 拉取 / 主密钥"}
                </button>
              </div>

              {showAdvancedSync && (
                <div className="win-sync-advanced">
                  <div className="win-sync-cred-grid">
                    <input
                      type="text"
                      className="win-mono-input"
                      value={davUser}
                      onChange={(e) => setDavUser(e.target.value)}
                      placeholder="账号 / Access Key"
                      spellCheck={false}
                    />
                    <input
                      type="password"
                      className="win-mono-input"
                      value={davPass}
                      onChange={(e) => setDavPass(e.target.value)}
                      placeholder="应用密码 / Secret Key"
                    />
                    <button
                      type="button"
                      className="win-btn-secondary"
                      disabled={syncBusy !== null}
                      onClick={handlePullSync}
                    >
                      <CloudDownload size={13} />
                      <span>{syncBusy === "pull" ? "拉取中..." : "拉取恢复"}</span>
                    </button>
                  </div>

                  <div className="win-sync-key-row">
                    <Lock size={13} className="win-muted-icon" />
                    <input
                      type="password"
                      className="win-mono-input"
                      value={masterKeyInput}
                      onChange={(e) => setMasterKeyInput(e.target.value)}
                      placeholder={
                        encStatus?.configured
                          ? "已配置本机主密钥（输入新密码可更新）"
                          : "设置端到端加密主密钥（仅存本机）"
                      }
                    />
                    <button
                      type="button"
                      className="win-btn-secondary"
                      onClick={handleSaveMasterKey}
                    >
                      保存密钥
                    </button>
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
        )}

        {section === "config" && (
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
        )}

        {section === "shortcuts" && (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">快捷键</h2>
                <p className="win-pane-subtitle">
                  全局唤起热键与纯键盘导航操作，点击唤起键帽可重新录制
                </p>
              </div>
              {config.shortcut !== "Alt+Space" && (
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={handleResetHotkey}
                >
                  <RotateCcw size={13} />
                  <span>恢复默认</span>
                </button>
              )}
            </header>

            <SettingsCard
              icon={<Keyboard size={16} />}
              title="唤起 / 隐藏主搜索框"
              description={
                recordingHotkey
                  ? "请按下新的组合键（如 Ctrl+Space），按 Esc 取消"
                  : hotkeyFeedback || "点击右侧键帽可自定义全局唤起快捷键"
              }
              action={
                <button
                  type="button"
                  className={`win-kbd-trigger ${recordingHotkey ? "is-recording" : ""}`}
                  onClick={() => {
                    setHotkeyFeedback(null);
                    setRecordingHotkey((v) => !v);
                  }}
                >
                  {recordingHotkey ? (
                    <kbd className="win-kbd is-accent">等待按键...</kbd>
                  ) : (
                    shortcutKeys.map((k) => (
                      <kbd key={k} className="win-kbd">
                        {k}
                      </kbd>
                    ))
                  )}
                </button>
              }
            />

            <SettingsCard
              icon={<RotateCcw size={16} />}
              title="退出当前停靠插件"
              description="在设置、插件商店或停靠插件内按 Esc，或空输入按 Backspace 返回"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">Esc</kbd>
                  <kbd className="win-kbd">Backspace</kbd>
                </div>
              }
            />

            <SettingsCard
              icon={<SlidersHorizontal size={16} />}
              title="7 列正方形网格导航"
              description="使用方向键在应用与插件磁贴间快速移动，按回车直接启动"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">↑</kbd>
                  <kbd className="win-kbd">↓</kbd>
                  <kbd className="win-kbd">←</kbd>
                  <kbd className="win-kbd">→</kbd>
                  <kbd className="win-kbd">Enter</kbd>
                </div>
              }
            />
          </>
        )}
      </section>
    </div>
  );
};
