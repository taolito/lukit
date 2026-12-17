import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Cloud,
  CloudDownload,
  CloudUpload,
  Copy,
  FileJson,
  Keyboard,
  Lock,
  Monitor,
  Moon,
  Palette,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  Unlock,
} from "lucide-react";
import type { LukitConfig, MaterialMode, ThemeMode } from "../types/config";

type SettingsSection = "appearance" | "behavior" | "sync" | "config" | "shortcuts";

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

const DEFAULT_STORE_URL =
  "https://raw.githubusercontent.com/taolito/lukit-store/main/store.json";

const RETENTION_OPTIONS: Array<{ seconds: number; label: string }> = [
  { seconds: 0, label: "立即重置" },
  { seconds: 60, label: "1 分钟" },
  { seconds: 180, label: "3 分钟" },
  { seconds: 300, label: "5 分钟" },
  { seconds: 600, label: "10 分钟" },
];

const KEYWORD_ROUTES: Array<{ section: SettingsSection; keywords: string[] }> = [
  {
    section: "appearance",
    keywords: ["外观", "材质", "主题", "深色", "浅色", "mica", "acrylic", "亚克力", "柔雾", "dark", "light"],
  },
  {
    section: "behavior",
    keywords: ["最近", "数量", "启动", "检索", "拼音", "扫描", "失焦", "隐藏", "保留", "recent", "pinyin", "scan"],
  },
  {
    section: "sync",
    keywords: ["同步", "webdav", "云", "加密", "解密", "密钥", "隐私", "密码", "配额", "sync", "crypto"],
  },
  {
    section: "config",
    keywords: ["配置", "本地", "json", "路径", "数据", "商店", "store", "config"],
  },
  {
    section: "shortcuts",
    keywords: ["快捷", "按键", "热键", "hotkey", "shortcut", "alt", "esc", "backspace"],
  },
];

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
  if (!unixSecs) return "尚未同步";
  try {
    return new Date(unixSecs * 1000).toLocaleString();
  } catch {
    return "已同步";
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

  // 快捷键录制状态
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [hotkeyFeedback, setHotkeyFeedback] = useState<string | null>(null);

  // WebDAV & 统一加密状态
  const [davUrl, setDavUrl] = useState(config.webdav?.url ?? "");
  const [davUser, setDavUser] = useState(config.webdav?.username ?? "");
  const [davPass, setDavPass] = useState(config.webdav?.password ?? "");
  const [davRemotePath, setDavRemotePath] = useState(
    config.webdav?.remotePath || "lukit-sync.json"
  );
  const [syncBusy, setSyncBusy] = useState<"test" | "push" | "pull" | null>(null);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);

  const [encStatus, setEncStatus] = useState<SyncEncryptionStatus | null>(null);
  const [masterKeyInput, setMasterKeyInput] = useState("");
  const [cryptoInput, setCryptoInput] = useState("");
  const [cryptoOutput, setCryptoOutput] = useState("");
  const [cryptoNotice, setCryptoNotice] = useState<string | null>(null);

  useEffect(() => {
    setDavUrl(config.webdav?.url ?? "");
    setDavUser(config.webdav?.username ?? "");
    setDavPass(config.webdav?.password ?? "");
    setDavRemotePath(config.webdav?.remotePath || "lukit-sync.json");
  }, [config.webdav]);

  useEffect(() => {
    invoke<SyncEncryptionStatus>("get_sync_encryption_status")
      .then(setEncStatus)
      .catch(() => {});
  }, []);

  // 顶部输入框在设置模式下输入关键字时，自动切换至对应左侧导航分区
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

  // 快捷键录制全局捕获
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

  const handleThemeChange = (theme: ThemeMode) => {
    onUpdateConfig({ ...config, theme });
  };

  const handleMaterialChange = (material: MaterialMode) => {
    onUpdateConfig({ ...config, material });
  };

  const handleMaxRecentChange = (maxRecentItems: number) => {
    onUpdateConfig({ ...config, maxRecentItems });
  };

  const handleRetentionChange = (viewRetentionSeconds: number) => {
    onUpdateConfig({
      ...config,
      window: { ...config.window, viewRetentionSeconds },
    });
  };

  const handleTogglePinyin = () => {
    onUpdateConfig({
      ...config,
      search: { ...config.search, pinyin: !config.search.pinyin },
    });
  };

  const handleToggleHideOnBlur = () => {
    onUpdateConfig({
      ...config,
      window: { ...config.window, hideOnBlur: !config.window.hideOnBlur },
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

  const buildNextWebDavConfig = () => ({
    ...config.webdav,
    enabled: Boolean(davUrl.trim()),
    url: davUrl.trim(),
    username: davUser.trim(),
    password: davPass,
    remotePath: davRemotePath.trim() || "lukit-sync.json",
  });

  const handleSaveWebDav = async () => {
    const nextWebdav = buildNextWebDavConfig();
    await onUpdateConfig({ ...config, webdav: nextWebdav });
    setSyncNotice("WebDAV 配置已保存");
  };

  const handleTestWebDav = async () => {
    setSyncBusy("test");
    setSyncNotice(null);
    try {
      const nextWebdav = buildNextWebDavConfig();
      await onUpdateConfig({ ...config, webdav: nextWebdav });
      const msg = await invoke<string>("test_webdav_connection", {
        webdav: nextWebdav,
      });
      setSyncNotice(msg);
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handlePushSync = async () => {
    setSyncBusy("push");
    setSyncNotice(null);
    try {
      const nextWebdav = buildNextWebDavConfig();
      await onUpdateConfig({ ...config, webdav: nextWebdav });
      const report = await invoke<SyncReport>("webdav_sync_push");
      const refreshed = await invoke<LukitConfig>("get_config");
      onApplyRemoteConfig(refreshed);
      setSyncNotice(
        `上传成功：含 ${report.pluginCount} 个插件可同步配置（共 ${(report.totalBytes / 1024).toFixed(1)} KB）`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handlePullSync = async () => {
    setSyncBusy("pull");
    setSyncNotice(null);
    try {
      const nextWebdav = buildNextWebDavConfig();
      await onUpdateConfig({ ...config, webdav: nextWebdav });
      const resp = await invoke<PullSyncResponse>("webdav_sync_pull");
      onApplyRemoteConfig(resp.config);
      setSyncNotice(
        `拉取恢复成功：已还原软件配置及 ${resp.report.pluginCount} 个插件配置`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handleMaxPluginQuotaChange = (kb: number) => {
    onUpdateConfig({
      ...config,
      webdav: { ...buildNextWebDavConfig(), maxPluginSyncKb: kb },
    });
  };

  const handleSaveMasterKey = async () => {
    setCryptoNotice(null);
    try {
      const configured = await invoke<boolean>("set_sync_encryption_key", {
        passphrase: masterKeyInput,
      });
      setMasterKeyInput("");
      const status = await invoke<SyncEncryptionStatus>("get_sync_encryption_status");
      setEncStatus(status);
      setCryptoNotice(configured ? "统一加密主密钥已保存（仅存本地）" : "已清除本地主密钥");
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  const handleEncryptSecret = async () => {
    setCryptoNotice(null);
    try {
      const cipher = await invoke<string>("encrypt_sync_secret", {
        plaintext: cryptoInput,
      });
      setCryptoOutput(cipher);
      setCryptoNotice("已使用 AES-256-GCM 加密，可直接写入同步配置");
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  const handleDecryptSecret = async () => {
    setCryptoNotice(null);
    try {
      const plain = await invoke<string>("decrypt_sync_secret", {
        ciphertext: cryptoInput,
      });
      setCryptoOutput(plain);
      setCryptoNotice("解密成功");
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  const handleCopyConfig = async () => {
    try {
      await navigator.clipboard.writeText(configJsonText);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <div className="settings-nav-layout">
      <aside className="settings-sidebar" aria-label="设置导航">
        <div className="nav-group">
          <div className="nav-group-label">常规</div>
          <button
            type="button"
            className={`nav-item ${section === "appearance" ? "is-active" : ""}`}
            onClick={() => setSection("appearance")}
          >
            <Palette size={15} />
            <span>外观与材质</span>
          </button>
          <button
            type="button"
            className={`nav-item ${section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>启动与检索</span>
          </button>
        </div>

        <div className="nav-group">
          <div className="nav-group-label">系统与数据</div>
          <button
            type="button"
            className={`nav-item ${section === "sync" ? "is-active" : ""}`}
            onClick={() => setSection("sync")}
          >
            <Cloud size={15} />
            <span>云同步与加密</span>
          </button>
          <button
            type="button"
            className={`nav-item ${section === "config" ? "is-active" : ""}`}
            onClick={() => setSection("config")}
          >
            <FileJson size={15} />
            <span>本地配置</span>
          </button>
          <button
            type="button"
            className={`nav-item ${section === "shortcuts" ? "is-active" : ""}`}
            onClick={() => setSection("shortcuts")}
          >
            <Keyboard size={15} />
            <span>快捷键</span>
          </button>
        </div>
      </aside>

      <section className="settings-content">
        {section === "appearance" && (
          <>
            <div className="settings-pane-title">外观与材质</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">色彩模式</div>
                  <div className="fluent-row-desc">
                    深色柔雾与浅色冰霜两种 Fluent 2 配色
                  </div>
                </div>
                <div className="segmented-group">
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "dark" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("dark")}
                  >
                    <Moon size={12} />
                    <span>深色</span>
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "light" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("light")}
                  >
                    <Sun size={12} />
                    <span>浅色</span>
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.theme === "system" ? "is-active" : ""}`}
                    onClick={() => handleThemeChange("system")}
                  >
                    <Monitor size={12} />
                    <span>跟随系统</span>
                  </button>
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">窗口材质</div>
                  <div className="fluent-row-desc">
                    Mica 高不透明柔雾（默认）或 Acrylic 亚克力通透模糊
                  </div>
                </div>
                <div className="segmented-group">
                  <button
                    type="button"
                    className={`segmented-btn ${config.material === "mica" ? "is-active" : ""}`}
                    onClick={() => handleMaterialChange("mica")}
                  >
                    Mica 柔雾
                  </button>
                  <button
                    type="button"
                    className={`segmented-btn ${config.material === "acrylic" ? "is-active" : ""}`}
                    onClick={() => handleMaterialChange("acrylic")}
                  >
                    Acrylic 亚克力
                  </button>
                </div>
              </div>
            </div>
          </>
        )}

        {section === "behavior" && (
          <>
            <div className="settings-pane-title">启动与检索</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">常用条目显示上限</div>
                  <div className="fluent-row-desc">
                    控制空输入状态下展示的快捷条目数量，调整后立即生效
                  </div>
                </div>
                <div className="segmented-group">
                  {[5, 7, 14].map((num) => (
                    <button
                      key={num}
                      type="button"
                      className={`segmented-btn ${
                        config.maxRecentItems === num ? "is-active" : ""
                      }`}
                      onClick={() => handleMaxRecentChange(num)}
                    >
                      {num}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">页面状态保留时长</div>
                  <div className="fluent-row-desc">
                    打开插件或设置后隐藏窗口，在此时间内重新唤起仍保持原页面，超时后回到默认搜索框
                  </div>
                </div>
                <div className="segmented-group">
                  {RETENTION_OPTIONS.map((opt) => (
                    <button
                      key={opt.seconds}
                      type="button"
                      className={`segmented-btn ${
                        (config.window?.viewRetentionSeconds ?? 180) === opt.seconds
                          ? "is-active"
                          : ""
                      }`}
                      onClick={() => handleRetentionChange(opt.seconds)}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">拼音与首字母模糊匹配</div>
                  <div className="fluent-row-desc">
                    支持中文全拼与拼音首字母快速检索本地应用与插件
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={config.search.pinyin}
                  className={`fluent-switch ${config.search.pinyin ? "is-on" : ""}`}
                  onClick={handleTogglePinyin}
                />
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">失焦自动隐藏</div>
                  <div className="fluent-row-desc">
                    点击窗口外部区域时自动隐藏启动器
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={config.window.hideOnBlur}
                  className={`fluent-switch ${
                    config.window.hideOnBlur ? "is-on" : ""
                  }`}
                  onClick={handleToggleHideOnBlur}
                />
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">本地应用索引</div>
                  <div className="fluent-row-desc">
                    当前已索引 {appCount} 个本地应用（含 Microsoft Store 应用）
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={handleRescan}
                  disabled={rescanning}
                >
                  <RefreshCw size={13} className={rescanning ? "spin" : ""} />
                  <span>{rescanning ? "扫描中..." : "重新扫描"}</span>
                </button>
              </div>
            </div>
          </>
        )}

        {section === "sync" && (
          <>
            <div className="settings-pane-title">云同步与加密</div>

            <div className="fluent-card">
              <div className="fluent-row" style={{ marginBottom: 10 }}>
                <div className="fluent-row-info">
                  <div className="fluent-row-title">WebDAV 配置同步</div>
                  <div className="fluent-row-desc">
                    同步软件偏好、商店源、启用插件列表及插件通过 sync API 写入的配置 · 上次同步：{formatTimestamp(config.webdav?.lastSyncAt ?? null)}
                  </div>
                </div>
              </div>

              <div className="sync-form-grid">
                <label className="sync-field sync-field-full">
                  <span>WebDAV 目录地址</span>
                  <input
                    type="text"
                    className="fluent-input"
                    placeholder="https://dav.jianguoyun.com/dav/lukit/"
                    value={davUrl}
                    onChange={(e) => setDavUrl(e.target.value)}
                    onBlur={handleSaveWebDav}
                  />
                </label>
                <label className="sync-field">
                  <span>用户名</span>
                  <input
                    type="text"
                    className="fluent-input"
                    placeholder="account@example.com"
                    value={davUser}
                    onChange={(e) => setDavUser(e.target.value)}
                    onBlur={handleSaveWebDav}
                  />
                </label>
                <label className="sync-field">
                  <span>应用专用密码</span>
                  <input
                    type="password"
                    className="fluent-input"
                    placeholder="输入 WebDAV 密码（仅存本地）"
                    value={davPass}
                    onChange={(e) => setDavPass(e.target.value)}
                    onBlur={handleSaveWebDav}
                  />
                </label>
                <label className="sync-field sync-field-full">
                  <span>云端同步文件名</span>
                  <input
                    type="text"
                    className="fluent-input"
                    placeholder="lukit-sync.json"
                    value={davRemotePath}
                    onChange={(e) => setDavRemotePath(e.target.value)}
                    onBlur={handleSaveWebDav}
                  />
                </label>
              </div>

              <div className="sync-actions-row">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleTestWebDav}
                  disabled={syncBusy !== null}
                >
                  <span>{syncBusy === "test" ? "测试中..." : "测试连接"}</span>
                </button>
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={handlePushSync}
                  disabled={syncBusy !== null}
                >
                  <CloudUpload size={13} />
                  <span>{syncBusy === "push" ? "上传中..." : "上传同步"}</span>
                </button>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handlePullSync}
                  disabled={syncBusy !== null}
                >
                  <CloudDownload size={13} />
                  <span>{syncBusy === "pull" ? "拉取中..." : "拉取恢复"}</span>
                </button>
              </div>

              {syncNotice && <div className="sync-notice">{syncNotice}</div>}
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">单插件同步配置上限</div>
                  <div className="fluent-row-desc">
                    插件调用 sync.write 写入可同步配置时的最大数据量（超出将拒绝写入；仅本地数据请走 fs.write）
                  </div>
                </div>
                <div className="segmented-group">
                  {[32, 64, 128, 256].map((kb) => (
                    <button
                      key={kb}
                      type="button"
                      className={`segmented-btn ${
                        (config.webdav?.maxPluginSyncKb ?? 64) === kb ? "is-active" : ""
                      }`}
                      onClick={() => handleMaxPluginQuotaChange(kb)}
                    >
                      {kb} KB
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div className="fluent-card">
              <div className="fluent-row" style={{ marginBottom: 10 }}>
                <div className="fluent-row-info">
                  <div className="fluent-row-title">
                    统一隐私信息加解密入口（AES-256-GCM）
                  </div>
                  <div className="fluent-row-desc">
                    {encStatus?.configured
                      ? "已配置本地加密主密钥（永不上传至 WebDAV）。软件与插件均通过统一 crypto.encrypt / crypto.decrypt 入口加密敏感字段。"
                      : "尚未配置加密主密钥。设置后，同步内容中的密码/Token 可统一加密为 lukit:enc:v1:... 密文。"}
                  </div>
                </div>
                <span className={`enc-badge ${encStatus?.configured ? "is-ready" : ""}`}>
                  <ShieldCheck size={12} />
                  <span>{encStatus?.configured ? "已就绪" : "未配置"}</span>
                </span>
              </div>

              <div className="sync-key-row">
                <input
                  type="password"
                  className="fluent-input"
                  placeholder={
                    encStatus?.configured
                      ? "输入新主密钥以更换，或留空点击保存以清除"
                      : "设置统一加密主密钥（至少 4 位，各设备保持一致）"
                  }
                  value={masterKeyInput}
                  onChange={(e) => setMasterKeyInput(e.target.value)}
                />
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={handleSaveMasterKey}
                >
                  <Lock size={12} />
                  <span>保存主密钥</span>
                </button>
              </div>

              <div className="sync-crypto-tool">
                <input
                  type="text"
                  className="fluent-input"
                  placeholder="输入明文密码或 lukit:enc:v1:... 密文进行统一加解密"
                  value={cryptoInput}
                  onChange={(e) => setCryptoInput(e.target.value)}
                />
                <div className="sync-actions-row">
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={handleEncryptSecret}
                    disabled={!cryptoInput.trim()}
                  >
                    <Lock size={12} />
                    <span>加密</span>
                  </button>
                  <button
                    type="button"
                    className="fluent-btn"
                    onClick={handleDecryptSecret}
                    disabled={!cryptoInput.trim()}
                  >
                    <Unlock size={12} />
                    <span>解密</span>
                  </button>
                </div>
                {cryptoOutput && (
                  <pre className="config-preview" style={{ maxHeight: 72 }}>
                    {cryptoOutput}
                  </pre>
                )}
              </div>

              {cryptoNotice && <div className="sync-notice">{cryptoNotice}</div>}
            </div>
          </>
        )}

        {section === "config" && (
          <>
            <div className="settings-pane-title">本地配置</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">配置文件实时预览</div>
                  <div className="fluent-row-desc">
                    {dataRoot}/config.json
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleCopyConfig}
                >
                  {copied ? <Check size={13} /> : <Copy size={13} />}
                  <span>{copied ? "已复制" : "复制配置"}</span>
                </button>
              </div>
              <pre className="config-preview">{configJsonText}</pre>
            </div>

            <div className="fluent-card">
              <div className="fluent-row-info">
                <div className="fluent-row-title">默认插件商店源</div>
                <div className="mono-url" style={{ marginTop: 4 }}>
                  {DEFAULT_STORE_URL}
                </div>
              </div>
            </div>
          </>
        )}

        {section === "shortcuts" && (
          <>
            <div className="settings-pane-title">快捷键</div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">全局唤起 / 隐藏</div>
                  <div className="fluent-row-desc">
                    点击右侧按键框后直接按下新的组合键即可即时更换（Esc 取消录制）
                  </div>
                </div>
                <div className="hotkey-control-group">
                  <button
                    type="button"
                    className={`hotkey-recorder-btn ${recordingHotkey ? "is-recording" : ""}`}
                    onClick={() => {
                      setHotkeyFeedback(null);
                      setRecordingHotkey((prev) => !prev);
                    }}
                  >
                    {recordingHotkey
                      ? "请按下组合键..."
                      : config.shortcut || "Alt+Space"}
                  </button>
                  {config.shortcut !== "Alt+Space" && (
                    <button
                      type="button"
                      className="fluent-btn"
                      title="恢复默认 Alt+Space"
                      onClick={handleResetHotkey}
                    >
                      <RotateCcw size={12} />
                    </button>
                  )}
                </div>
              </div>
              {hotkeyFeedback && <div className="sync-notice">{hotkeyFeedback}</div>}
            </div>

            <div className="fluent-card">
              <div className="fluent-row">
                <div className="fluent-row-info">
                  <div className="fluent-row-title">退出插件 / 清空输入 / 隐藏</div>
                  <div className="fluent-row-desc">
                    插件模式下输入框为空时按 Backspace 亦可快速退出插件
                  </div>
                </div>
                <span className="kbd-chip">Esc / Backspace</span>
              </div>
            </div>
          </>
        )}
      </section>
    </div>
  );
};
