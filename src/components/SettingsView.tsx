import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Clock,
  Cloud,
  CloudDownload,
  CloudUpload,
  Bug,
  Copy,
  ExternalLink,
  EyeOff,
  FileCode2,
  FolderOpen,
  GitBranch,
  HardDrive,
  History,
  Info,
  Keyboard,
  Languages,
  Layers,
  Lock,
  Palette,
  Plus,
  Power,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  X,
} from "lucide-react";
import type {
  AppInfo,
  CustomAppEntry,
  CustomRegexRule,
  LukitConfig,
  MaterialMode,
  PickedLocalApp,
  PullSyncResponse,
  RegexValidationResult,
  SearchableTarget,
  SyncEncryptionStatus,
  SyncProtocol,
  SyncReport,
  ThemeMode,
  UpdateCheckResult,
} from "../types/config";
import type { InstalledPluginSummary } from "../types/store";
import {
  formatKeyEventToHotkey,
  formatOpenModeBadge,
  parsePluginShortcutTarget,
  type ParsedPluginShortcutTarget,
} from "../utils/shortcuts";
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
  | "shortcuts"
  | "about";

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
      "常规",
      "开机",
      "自启",
      "自启动",
      "启动",
      "autostart",
      "startup",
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
      "导入",
      "快捷方式",
      "自定义应用",
      "本地应用",
      "正则",
      "regex",
      "匹配规则",
      "最近",
      "上限",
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
      "定时",
      "自动同步",
      "频率",
      "interval",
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
  {
    section: "about",
    keywords: [
      "关于",
      "about",
      "版本",
      "version",
      "更新",
      "update",
      "github",
      "仓库",
      "开源",
      "反馈",
      "issue",
      "release",
    ],
  },
];

const PROTOCOL_META: Record<
  SyncProtocol,
  { name: string; statusText: string; nativeReady: boolean }
> = {
  webdav: {
    name: "WebDAV",
    statusText: "支持原生加密直连",
    nativeReady: true,
  },
  git: {
    name: "Git 仓库",
    statusText: "独立配置托管（直连开发中）",
    nativeReady: false,
  },
  s3: {
    name: "S3 对象存储",
    statusText: "独立配置托管（直连开发中）",
    nativeReady: false,
  },
};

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

  // 本地导入快捷方式/应用 & 自定义匹配正则状态
  const [behaviorNotice, setBehaviorNotice] = useState<string | null>(null);
  const [showAddAppForm, setShowAddAppForm] = useState(false);
  const [newAppName, setNewAppName] = useState("");
  const [newAppExec, setNewAppExec] = useState("");
  const [newAppWorkingDir, setNewAppWorkingDir] = useState("");
  const [newAppAliases, setNewAppAliases] = useState("");
  const [newAppArgs, setNewAppArgs] = useState("");
  const [pickingAppFile, setPickingAppFile] = useState(false);

  const [searchableTargets, setSearchableTargets] = useState<SearchableTarget[]>([]);
  const [showAddRegexForm, setShowAddRegexForm] = useState(false);
  const [regexTargetFilter, setRegexTargetFilter] = useState("");
  const [regexTargetId, setRegexTargetId] = useState("");
  const [regexPattern, setRegexPattern] = useState("");
  const [regexNote, setRegexNote] = useState("");
  const [regexSample, setRegexSample] = useState("");
  const [regexValidation, setRegexValidation] = useState<RegexValidationResult | null>(null);
  const [copied, setCopied] = useState(false);
  const [autostartEnabled, setAutostartEnabled] = useState<boolean>(Boolean(config.launchAtLogin));
  const [togglingAutostart, setTogglingAutostart] = useState(false);
  const [autostartNotice, setAutostartNotice] = useState<string | null>(null);

  // 快捷键录制
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [hotkeyFeedback, setHotkeyFeedback] = useState<string | null>(null);
  const [installedPlugins, setInstalledPlugins] = useState<InstalledPluginSummary[]>([]);
  const [recordingPluginTarget, setRecordingPluginTarget] = useState<{
    pluginId: string;
    featureCode: string | null;
    openMode: "window" | "main" | null;
    label: string;
  } | null>(null);
  const [pluginHotkeyFeedback, setPluginHotkeyFeedback] = useState<string | null>(null);
  const [newShortcutPluginId, setNewShortcutPluginId] = useState("");
  const [newShortcutFeature, setNewShortcutFeature] = useState("");

  const [showAddPluginShortcut, setShowAddPluginShortcut] = useState(false);

  // 云同步与加密：按协议独立状态，互不干扰
  const activeProtocol: SyncProtocol =
    config.webdav?.protocol === "git" || config.webdav?.protocol === "s3"
      ? config.webdav.protocol
      : "webdav";

  // WebDAV 字段
  const [davUrl, setDavUrl] = useState(config.webdav?.url ?? "");
  const [davUser, setDavUser] = useState(config.webdav?.username ?? "");
  const [davPass, setDavPass] = useState(config.webdav?.password ?? "");
  const [davFolder, setDavFolder] = useState(
    config.webdav?.syncFolder || "lukit"
  );

  // Git 仓库字段
  const [gitRepoUrl, setGitRepoUrl] = useState(
    config.webdav?.gitRepoUrl ?? ""
  );
  const [gitBranch, setGitBranch] = useState(
    config.webdav?.gitBranch || "main"
  );
  const [gitToken, setGitToken] = useState(config.webdav?.gitToken ?? "");

  // S3 对象存储字段
  const [s3Endpoint, setS3Endpoint] = useState(
    config.webdav?.s3Endpoint ?? ""
  );
  const [s3Bucket, setS3Bucket] = useState(config.webdav?.s3Bucket ?? "");
  const [s3Region, setS3Region] = useState(config.webdav?.s3Region || "auto");
  const [s3AccessKey, setS3AccessKey] = useState(
    config.webdav?.s3AccessKey ?? ""
  );
  const [s3SecretKey, setS3SecretKey] = useState(
    config.webdav?.s3SecretKey ?? ""
  );

  const [syncBusy, setSyncBusy] = useState<"sync" | "push" | "pull" | null>(null);
  const [syncNotice, setSyncNotice] = useState<string | null>(null);
  const [showAdvancedSync, setShowAdvancedSync] = useState(false);

  // 关键操作二次确认状态
  const [confirmPullSync, setConfirmPullSync] = useState(false);
  const [confirmPushSync, setConfirmPushSync] = useState(false);
  const [confirmClearKey, setConfirmClearKey] = useState(false);

  const [encStatus, setEncStatus] = useState<SyncEncryptionStatus | null>(null);
  const [masterKeyInput, setMasterKeyInput] = useState("");
  const [cryptoNotice, setCryptoNotice] = useState<string | null>(null);

  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(null);
  const [aboutNotice, setAboutNotice] = useState<string | null>(null);

  useEffect(() => {
    setDavUrl(config.webdav?.url ?? "");
    setDavUser(config.webdav?.username ?? "");
    setDavPass(config.webdav?.password ?? "");
    setDavFolder(config.webdav?.syncFolder || "lukit");
    setGitRepoUrl(config.webdav?.gitRepoUrl ?? "");
    setGitBranch(config.webdav?.gitBranch || "main");
    setGitToken(config.webdav?.gitToken ?? "");
    setS3Endpoint(config.webdav?.s3Endpoint ?? "");
    setS3Bucket(config.webdav?.s3Bucket ?? "");
    setS3Region(config.webdav?.s3Region || "auto");
    setS3AccessKey(config.webdav?.s3AccessKey ?? "");
    setS3SecretKey(config.webdav?.s3SecretKey ?? "");
  }, [config.webdav]);

  useEffect(() => {
    invoke<SyncEncryptionStatus>("get_sync_encryption_status")
      .then(setEncStatus)
      .catch(() => {});
    invoke<AppInfo>("get_app_info")
      .then(setAppInfo)
      .catch(() => {});
  }, []);

  // 临时操作提示在显示数秒后自动消失（录制中或同步进行中保持显示）
  useEffect(() => {
    if (!pluginHotkeyFeedback || recordingPluginTarget) return;
    const timer = window.setTimeout(() => setPluginHotkeyFeedback(null), 3500);
    return () => window.clearTimeout(timer);
  }, [pluginHotkeyFeedback, recordingPluginTarget]);

  useEffect(() => {
    if (!hotkeyFeedback || recordingHotkey) return;
    const timer = window.setTimeout(() => setHotkeyFeedback(null), 3500);
    return () => window.clearTimeout(timer);
  }, [hotkeyFeedback, recordingHotkey]);

  useEffect(() => {
    if (!syncNotice || syncBusy) return;
    const timer = window.setTimeout(() => setSyncNotice(null), 4500);
    return () => window.clearTimeout(timer);
  }, [syncNotice, syncBusy]);

  useEffect(() => {
    if (!cryptoNotice) return;
    const timer = window.setTimeout(() => setCryptoNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [cryptoNotice]);

  useEffect(() => {
    if (!autostartNotice) return;
    const timer = window.setTimeout(() => setAutostartNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [autostartNotice]);

  useEffect(() => {
    if (!aboutNotice) return;
    const timer = window.setTimeout(() => setAboutNotice(null), 4000);
    return () => window.clearTimeout(timer);
  }, [aboutNotice]);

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

  useEffect(() => {
    if (section !== "shortcuts") return;
    invoke<InstalledPluginSummary[]>("list_installed_plugins")
      .then((list) => {
        setInstalledPlugins(list);
        setNewShortcutPluginId((prev) => {
          if (prev && list.some((p) => p.id === prev)) return prev;
          const firstEnabled = list.find((p) => p.enabled) ?? list[0];
          return firstEnabled ? firstEnabled.id : "";
        });
      })
      .catch((err) => {
        setPluginHotkeyFeedback(`加载已安装插件失败：${String(err)}`);
      });
  }, [section, config.pluginShortcuts]);

  // 插件快捷键录制捕获
  useEffect(() => {
    if (!recordingPluginTarget) return;
    document.body.dataset.recordingHotkey = "true";

    const onKeyDown = async (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();

      if (e.key === "Escape") {
        setRecordingPluginTarget(null);
        setPluginHotkeyFeedback("已取消插件快捷键录制");
        return;
      }

      const combo = formatKeyEventToHotkey(e);
      if (!combo) return;

      const target = recordingPluginTarget;
      setRecordingPluginTarget(null);
      try {
        const updated = await invoke<LukitConfig>("set_plugin_shortcut", {
          pluginId: target.pluginId,
          featureCode: target.featureCode,
          openMode: target.openMode,
          hotkey: combo,
        });
        onApplyRemoteConfig(updated);
        setPluginHotkeyFeedback(`已绑定「${target.label}」为 ${combo}`);
      } catch (err) {
        setPluginHotkeyFeedback(String(err));
      }
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      if (!recordingHotkey) {
        delete document.body.dataset.recordingHotkey;
      }
    };
  }, [recordingPluginTarget, recordingHotkey, onApplyRemoteConfig]);

  // 快捷键录制捕获
  useEffect(() => {
    if (!recordingHotkey) {
      if (!recordingPluginTarget) {
        delete document.body.dataset.recordingHotkey;
      }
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
        gitToken: config.webdav?.gitToken ? "••••••••" : "",
        s3SecretKey: config.webdav?.s3SecretKey ? "••••••••" : "",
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

  const buildMergedWebDav = (overrides?: Partial<LukitConfig["webdav"]>) => ({
    ...config.webdav,
    protocol: activeProtocol,
    url: davUrl.trim(),
    username: davUser.trim(),
    password: davPass,
    syncFolder: davFolder.trim().replace(/^\/+|\/+$/g, "") || "lukit",
    remotePath: config.webdav?.remotePath || "lukit-sync.json",
    gitRepoUrl: gitRepoUrl.trim(),
    gitBranch: gitBranch.trim() || "main",
    gitToken: gitToken.trim(),
    s3Endpoint: s3Endpoint.trim(),
    s3Bucket: s3Bucket.trim(),
    s3Region: s3Region.trim() || "auto",
    s3AccessKey: s3AccessKey.trim(),
    s3SecretKey: s3SecretKey.trim(),
    ...overrides,
  });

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

  const handleClipboardAutoFillChange = (clipboardAutoFillSeconds: number) => {
    onUpdateConfig({
      ...config,
      search: { ...config.search, clipboardAutoFillSeconds },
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

  useEffect(() => {
    if (!behaviorNotice) return;
    const timer = window.setTimeout(() => setBehaviorNotice(null), 3800);
    return () => window.clearTimeout(timer);
  }, [behaviorNotice]);

  useEffect(() => {
    if (section !== "behavior") return;
    let cancelled = false;
    invoke<SearchableTarget[]>("list_searchable_targets")
      .then((list) => {
        if (!cancelled) setSearchableTargets(list);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [section, config.customApps, appCount]);

  useEffect(() => {
    if (!showAddRegexForm) return;
    const trimmed = regexPattern.trim();
    if (!trimmed) {
      setRegexValidation(null);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      invoke<RegexValidationResult>("validate_regex_pattern", {
        pattern: trimmed,
        sample: regexSample.trim() || null,
      })
        .then((res) => {
          if (!cancelled) setRegexValidation(res);
        })
        .catch(() => {});
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [showAddRegexForm, regexPattern, regexSample]);

  const filteredTargets = useMemo(() => {
    const q = regexTargetFilter.trim().toLowerCase();
    if (!q) return searchableTargets;
    return searchableTargets.filter(
      (t) =>
        t.title.toLowerCase().includes(q) ||
        t.subtitle.toLowerCase().includes(q) ||
        t.id.toLowerCase().includes(q)
    );
  }, [searchableTargets, regexTargetFilter]);

  const handlePickLocalApp = async () => {
    setPickingAppFile(true);
    try {
      const picked = await invoke<PickedLocalApp | null>("pick_local_app_file");
      if (!picked) return;
      setNewAppName(picked.name);
      setNewAppExec(picked.path);
      setNewAppWorkingDir(picked.workingDir ?? "");
      setShowAddAppForm(true);
    } catch (err) {
      setBehaviorNotice(`选择文件失败：${String(err)}`);
    } finally {
      setPickingAppFile(false);
    }
  };

  const handleSaveCustomApp = async () => {
    const name = newAppName.trim();
    const exec = newAppExec.trim();
    if (!name || !exec) {
      setBehaviorNotice("请填写应用名称和本地路径");
      return;
    }
    const aliases = newAppAliases
      .split(/[,，\s]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const args = newAppArgs
      .trim()
      .split(/\s+/)
      .filter(Boolean);
    const entry: CustomAppEntry = {
      id: `custom:app:${Date.now().toString(36)}`,
      name,
      exec,
      args,
      workingDir: newAppWorkingDir.trim() || null,
      aliases,
      description: "",
    };
    const nextApps = [...(config.customApps ?? []), entry];
    await onUpdateConfig({ ...config, customApps: nextApps });
    setNewAppName("");
    setNewAppExec("");
    setNewAppWorkingDir("");
    setNewAppAliases("");
    setNewAppArgs("");
    setShowAddAppForm(false);
    setBehaviorNotice(`已导入「${name}」，现在可在主搜索框直接检索打开`);
  };

  const handleDeleteCustomApp = async (entry: CustomAppEntry) => {
    const nextApps = (config.customApps ?? []).filter((a) => a.id !== entry.id);
    await onUpdateConfig({ ...config, customApps: nextApps });
    setBehaviorNotice(`已移除导入项「${entry.name}」`);
  };

  const handleSaveRegexRule = async () => {
    const target = searchableTargets.find((t) => t.id === regexTargetId);
    const pattern = regexPattern.trim();
    if (!target) {
      setBehaviorNotice("请选择要绑定的目标应用或插件");
      return;
    }
    if (!pattern) {
      setBehaviorNotice("请输入正则表达式");
      return;
    }
    const check = await invoke<RegexValidationResult>("validate_regex_pattern", {
      pattern,
      sample: null,
    });
    if (!check.valid) {
      setRegexValidation(check);
      setBehaviorNotice(check.error ?? "正则表达式语法无效");
      return;
    }
    const rule: CustomRegexRule = {
      id: `regex:${Date.now().toString(36)}`,
      targetId: target.id,
      targetLabel: target.title,
      targetCategory: target.category,
      pattern,
      note: regexNote.trim(),
      enabled: true,
    };
    const nextRules = [...(config.customRegexRules ?? []), rule];
    await onUpdateConfig({ ...config, customRegexRules: nextRules });
    setRegexTargetId("");
    setRegexTargetFilter("");
    setRegexPattern("");
    setRegexNote("");
    setRegexSample("");
    setRegexValidation(null);
    setShowAddRegexForm(false);
    setBehaviorNotice(`已为「${target.title}」添加自定义匹配正则`);
  };

  const handleToggleRegexRule = async (ruleId: string, enabled: boolean) => {
    const nextRules = (config.customRegexRules ?? []).map((r) =>
      r.id === ruleId ? { ...r, enabled } : r
    );
    await onUpdateConfig({ ...config, customRegexRules: nextRules });
  };

  const handleDeleteRegexRule = async (rule: CustomRegexRule) => {
    const nextRules = (config.customRegexRules ?? []).filter((r) => r.id !== rule.id);
    await onUpdateConfig({ ...config, customRegexRules: nextRules });
    setBehaviorNotice(`已删除「${rule.targetLabel || rule.targetId}」的正则规则`);
  };

  const handleToggleSyncEnabled = (enabled: boolean) => {
    setConfirmPullSync(false);
    onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({
        enabled,
        encryptEnabled: enabled ? true : config.webdav.encryptEnabled,
      }),
    });
  };

  const handleProtocolChange = (nextProtocol: SyncProtocol) => {
    setSyncNotice(null);
    setConfirmPullSync(false);
    onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ protocol: nextProtocol }),
    });
  };

  const handleToggleAutoSync = (autoSyncEnabled: boolean) => {
    onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ autoSyncEnabled }),
    });
  };

  const handleAutoSyncIntervalChange = (autoSyncIntervalMinutes: number) => {
    onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ autoSyncIntervalMinutes }),
    });
  };

  const handleSyncOrSave = async () => {
    const nextWebdav = buildMergedWebDav({ enabled: true });
    await onUpdateConfig({ ...config, webdav: nextWebdav });

    if (activeProtocol === "git") {
      setSyncNotice(
        nextWebdav.gitRepoUrl
          ? `已保存 Git 仓库配置（${nextWebdav.gitBranch} 分支）；当前版本原生直连仅支持 WebDAV。`
          : "请先填写 Git 仓库地址"
      );
      return;
    }

    if (activeProtocol === "s3") {
      setSyncNotice(
        nextWebdav.s3Endpoint && nextWebdav.s3Bucket
          ? `已保存 S3 对象存储配置（Bucket: ${nextWebdav.s3Bucket}）；当前版本原生直连仅支持 WebDAV。`
          : "请先填写 S3 Endpoint 与 Bucket 名称"
      );
      return;
    }

    if (!nextWebdav.url) {
      setSyncNotice("请先输入有效的 WebDAV 服务器地址");
      return;
    }

    setSyncBusy("sync");
    setSyncNotice(null);
    try {
      const resp = await invoke<PullSyncResponse>("webdav_sync_merge");
      onApplyRemoteConfig(resp.config);
      const r = resp.report;
      const installed = r.autoInstalledPlugins ?? [];
      const missing = r.missingPlugins ?? [];
      const installedTip =
        installed.length > 0 ? `，已自动补装插件：${installed.join("、")}` : "";
      const missingTip =
        missing.length > 0
          ? `（官方商店未找到：${missing.join("、")}）`
          : "";

      if (r.skipped && installed.length === 0) {
        setSyncNotice(`本地与云端配置已是最新，无需变更${missingTip}`);
      } else if (r.localUpdated && r.remotePushed) {
        setSyncNotice(
          `同步完成：已字段级合并 ${r.mergedFields ?? 0} 项变更并推送至云端${installedTip}${missingTip}`
        );
      } else if (r.localUpdated) {
        setSyncNotice(
          `同步完成：已将云端最新变更合并至本地${installedTip}${missingTip}`
        );
      } else if (r.remotePushed) {
        setSyncNotice(
          `同步完成：已将本地变更推送至云端（${(r.totalBytes / 1024).toFixed(1)} KB）${installedTip}${missingTip}`
        );
      } else {
        setSyncNotice(`同步完成${installedTip}${missingTip}`);
      }
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handleConfirmPushSync = async () => {
    setConfirmPushSync(false);
    if (activeProtocol !== "webdav" || !davUrl.trim()) {
      setSyncNotice("强制推送需要已配置的 WebDAV 服务器地址");
      return;
    }
    setSyncBusy("push");
    setSyncNotice(null);
    try {
      await onUpdateConfig({
        ...config,
        webdav: buildMergedWebDav({ enabled: true }),
      });
      const report = await invoke<SyncReport>("webdav_sync_push");
      const refreshed = await invoke<LukitConfig>("get_config");
      onApplyRemoteConfig(refreshed);
      setSyncNotice(
        `强制推送成功：已将本地配置与 ${report.pluginCount} 个插件数据覆盖到云端（${(report.totalBytes / 1024).toFixed(1)} KB）`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handleConfirmPullSync = async () => {
    setConfirmPullSync(false);
    if (activeProtocol !== "webdav" || !davUrl.trim()) {
      setSyncNotice("拉取恢复需要已配置的 WebDAV 服务器地址");
      return;
    }
    setSyncBusy("pull");
    setSyncNotice(null);
    try {
      await onUpdateConfig({
        ...config,
        webdav: buildMergedWebDav({ enabled: true }),
      });
      const resp = await invoke<PullSyncResponse>("webdav_sync_pull");
      onApplyRemoteConfig(resp.config);
      const installed = resp.report.autoInstalledPlugins ?? [];
      const missing = resp.report.missingPlugins ?? [];
      const installedTip =
        installed.length > 0 ? `，已自动补装插件：${installed.join("、")}` : "";
      const missingTip =
        missing.length > 0
          ? `（官方商店未找到：${missing.join("、")}）`
          : "";
      setSyncNotice(
        `拉取成功：已备份本地快照并恢复配置及 ${resp.report.pluginCount} 个插件同步数据${installedTip}${missingTip}`
      );
    } catch (err) {
      setSyncNotice(String(err));
    } finally {
      setSyncBusy(null);
    }
  };

  const handleSaveMasterKey = async () => {
    if (!masterKeyInput.trim() && encStatus?.configured) {
      setConfirmClearKey(true);
      return;
    }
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
        configured ? "端到端加密主密钥已更新（仅存本机）" : "未设置主密钥"
      );
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  const handleConfirmClearKey = async () => {
    setConfirmClearKey(false);
    setCryptoNotice(null);
    try {
      await invoke<boolean>("set_sync_encryption_key", { passphrase: "" });
      const status = await invoke<SyncEncryptionStatus>(
        "get_sync_encryption_status"
      );
      setEncStatus(status);
      setCryptoNotice("已清除本机加密主密钥");
    } catch (err) {
      setCryptoNotice(String(err));
    }
  };

  useEffect(() => {
    invoke<boolean>("get_autostart_status")
      .then((enabled) => setAutostartEnabled(Boolean(enabled)))
      .catch(() => setAutostartEnabled(Boolean(config.launchAtLogin)));
  }, [config.launchAtLogin]);

  const handleToggleAutostart = async (next: boolean) => {
    if (togglingAutostart) return;
    setTogglingAutostart(true);
    setAutostartNotice(null);
    setAutostartEnabled(next);
    try {
      const updated = await invoke<LukitConfig>("set_autostart", {
        enabled: next,
      });
      setAutostartEnabled(Boolean(updated.launchAtLogin));
      onApplyRemoteConfig(updated);
    } catch (err) {
      setAutostartEnabled(!next);
      setAutostartNotice(`设置开机自启动失败：${String(err)}`);
    } finally {
      setTogglingAutostart(false);
    }
  };

  const handleOpenDataDir = async () => {
    try {
      await invoke("open_data_dir");
    } catch (err) {
      console.error("[lukit] open_data_dir failed:", err);
    }
  };

  const handleOpenExternalUrl = async (url: string) => {
    try {
      await invoke("open_external_url", { url });
    } catch (err) {
      setAboutNotice(`打开链接失败：${String(err)}`);
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setAboutNotice(null);
    try {
      const res = await invoke<UpdateCheckResult>("check_app_update");
      setUpdateResult(res);
      if (!res.hasUpdate) {
        setAboutNotice(res.message);
      }
    } catch (err) {
      setAboutNotice(String(err));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleCopyEnvInfo = async () => {
    const ver = appInfo?.version ?? "0.1.0";
    const os = appInfo?.os ?? "unknown";
    const arch = appInfo?.arch ?? "unknown";
    const text = `Lukit v${ver} (${os}/${arch})\n数据目录: ${appInfo?.dataDir || dataRoot}`;
    try {
      await navigator.clipboard.writeText(text);
      setAboutNotice("已复制版本与环境信息到剪贴板");
    } catch {
      setAboutNotice("复制失败，请手动查看版本信息");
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

  const handleUnbindPluginShortcut = async (item: ParsedPluginShortcutTarget, label: string) => {
    try {
      const updated = await invoke<LukitConfig>("set_plugin_shortcut", {
        pluginId: item.pluginId,
        featureCode: item.featureCode,
        openMode: item.openMode,
        hotkey: null,
      });
      onApplyRemoteConfig(updated);
      setPluginHotkeyFeedback(`已解绑「${label}」的快捷键`);
    } catch (err) {
      setPluginHotkeyFeedback(String(err));
    }
  };

  const boundPluginShortcuts = useMemo(() => {
    const map = config.pluginShortcuts ?? {};
    return Object.entries(map)
      .map(([k, v]) => parsePluginShortcutTarget(k, v))
      .sort((a, b) => a.targetKey.localeCompare(b.targetKey));
  }, [config.pluginShortcuts]);

  const pluginById = useMemo(() => {
    const m = new Map<string, InstalledPluginSummary>();
    for (const p of installedPlugins) {
      m.set(p.id, p);
    }
    return m;
  }, [installedPlugins]);

  const selectedAddPlugin = pluginById.get(newShortcutPluginId) ?? null;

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
  const activeMeta = PROTOCOL_META[activeProtocol];
  const autoSyncEnabled = Boolean(config.webdav?.autoSyncEnabled);
  const autoSyncInterval = [15, 30, 60, 360, 1440].includes(
    config.webdav?.autoSyncIntervalMinutes
  )
    ? config.webdav.autoSyncIntervalMinutes
    : 30;
  const autoSyncIntervalText =
    autoSyncInterval >= 60
      ? `${autoSyncInterval / 60} 小时`
      : `${autoSyncInterval} 分钟`;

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
            <span>常规与外观</span>
          </button>
          <button
            type="button"
            className={`win-nav-item ${section === "behavior" ? "is-active" : ""}`}
            onClick={() => setSection("behavior")}
          >
            <SlidersHorizontal size={15} />
            <span>检索与索引</span>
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
          <button
            type="button"
            className={`win-nav-item ${section === "about" ? "is-active" : ""}`}
            onClick={() => setSection("about")}
          >
            <Info size={15} />
            <span>关于</span>
          </button>
        </div>
      </aside>

      {/* 右侧 9 列 WinUI 3 内容区 */}
      <section className="win-settings-content">
        {section === "appearance" && (
          <>
            <header className="win-pane-header">
              <div className="win-pane-header-text">
                <h2 className="win-pane-title">常规与外观</h2>
                <p className="win-pane-subtitle">
                  管理开机自启动、色彩主题、窗口柔雾表面材质与失焦隐藏行为，变更实时生效
                </p>
              </div>
            </header>

            <SettingsCard
              icon={<Power size={16} />}
              title="开机自动启动"
              description={
                autostartNotice ||
                "默认开启，可随时自定义关闭；登录系统时自动在后台静默启动并驻留系统托盘"
              }
              action={
                <WinToggleSwitch
                  checked={autostartEnabled}
                  disabled={togglingAutostart}
                  onChange={handleToggleAutostart}
                  ariaLabel="开机自动启动"
                />
              }
            />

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
                <h2 className="win-pane-title">检索与索引</h2>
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
              icon={<Clock size={16} />}
              title="剪贴板自动填充时效"
              description="唤起 Lukit 时仅自动填入该时间段内最新复制的文本，超时自动忽略"
              action={
                <SegmentedControl<number>
                  value={config.search.clipboardAutoFillSeconds ?? 10}
                  onChange={handleClipboardAutoFillChange}
                  options={[
                    { value: 0, label: "关闭" },
                    { value: 5, label: "5 秒" },
                    { value: 10, label: "10 秒" },
                    { value: 30, label: "30 秒" },
                    { value: 60, label: "1 分钟" },
                  ]}
                />
              }
            />

            <SettingsCard
              icon={<HardDrive size={16} />}
              title="本地应用与 UWP 索引"
              description={`当前已索引 ${appCount} 个应用（含系统工具、Store 应用与手动导入项）`}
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

            {behaviorNotice && (
              <div className="win-inline-notice">{behaviorNotice}</div>
            )}

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-header">
                <div className="win-plugin-shortcuts-title-wrap">
                  <FolderOpen size={15} />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      导入本地快捷方式与应用
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      添加任意目录的 .lnk / .exe / 脚本等快捷方式或便携应用，导入后即可在搜索框直接检索打开
                    </div>
                  </div>
                </div>
                <div className="win-about-actions">
                  <button
                    type="button"
                    className="win-btn-primary"
                    disabled={pickingAppFile}
                    onClick={handlePickLocalApp}
                  >
                    <FolderOpen size={13} />
                    <span>{pickingAppFile ? "选择中..." : "选择文件"}</span>
                  </button>
                  <button
                    type="button"
                    className="win-btn-secondary"
                    onClick={() => setShowAddAppForm((v) => !v)}
                  >
                    <Plus size={13} />
                    <span>{showAddAppForm ? "收起" : "手动添加"}</span>
                  </button>
                </div>
              </div>

              {showAddAppForm && (
                <div className="win-custom-form">
                  <div className="win-custom-form-grid">
                    <label className="win-field">
                      <span className="win-field-label">应用名称</span>
                      <input
                        className="win-input"
                        placeholder="例如：微信便携版 / 部署脚本"
                        value={newAppName}
                        onChange={(e) => setNewAppName(e.target.value)}
                      />
                    </label>
                    <label className="win-field">
                      <span className="win-field-label">别名关键词（可选，逗号分隔）</span>
                      <input
                        className="win-input"
                        placeholder="例如：wx, wechat"
                        value={newAppAliases}
                        onChange={(e) => setNewAppAliases(e.target.value)}
                      />
                    </label>
                  </div>
                  <label className="win-field">
                    <span className="win-field-label">目标路径（.lnk / .exe / .url / 脚本）</span>
                    <div className="win-input-row">
                      <input
                        className="win-input"
                        placeholder="例如：D:\Tools\App\app.exe 或桌面快捷方式路径"
                        value={newAppExec}
                        onChange={(e) => setNewAppExec(e.target.value)}
                      />
                      <button
                        type="button"
                        className="win-btn-secondary"
                        disabled={pickingAppFile}
                        onClick={handlePickLocalApp}
                      >
                        浏览
                      </button>
                    </div>
                  </label>
                  <div className="win-custom-form-grid">
                    <label className="win-field">
                      <span className="win-field-label">启动参数（可选）</span>
                      <input
                        className="win-input"
                        placeholder="例如：--profile work"
                        value={newAppArgs}
                        onChange={(e) => setNewAppArgs(e.target.value)}
                      />
                    </label>
                    <label className="win-field">
                      <span className="win-field-label">工作目录（可选）</span>
                      <input
                        className="win-input"
                        placeholder="默认使用目标所在目录"
                        value={newAppWorkingDir}
                        onChange={(e) => setNewAppWorkingDir(e.target.value)}
                      />
                    </label>
                  </div>
                  <div className="win-custom-form-actions">
                    <button
                      type="button"
                      className="win-btn-secondary"
                      onClick={() => setShowAddAppForm(false)}
                    >
                      取消
                    </button>
                    <button
                      type="button"
                      className="win-btn-primary"
                      onClick={handleSaveCustomApp}
                    >
                      <Save size={13} />
                      <span>保存并加入索引</span>
                    </button>
                  </div>
                </div>
              )}

              {(config.customApps ?? []).length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未导入本地快捷方式或应用，点击右上角「选择文件」即可快速添加。
                </div>
              ) : (
                <div className="win-plugin-shortcuts-list">
                  {(config.customApps ?? []).map((entry) => (
                    <div key={entry.id} className="win-custom-row">
                      <div className="win-custom-row-main">
                        <div className="win-custom-row-title-line">
                          <span className="win-custom-row-title">{entry.name}</span>
                          {entry.aliases.map((al) => (
                            <span key={al} className="win-tag-pill">
                              {al}
                            </span>
                          ))}
                        </div>
                        <div className="win-custom-row-sub" title={entry.exec}>
                          {entry.exec}
                        </div>
                      </div>
                      <button
                        type="button"
                        className="win-icon-btn-subtle"
                        title="移除此导入项"
                        onClick={() => handleDeleteCustomApp(entry)}
                      >
                        <X size={14} />
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-header">
                <div className="win-plugin-shortcuts-title-wrap">
                  <Sparkles size={15} />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      自定义匹配正则
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      为任意应用或插件添加正则表达式，输入或粘贴命中文本时自动置顶匹配
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className="win-btn-primary"
                  onClick={() => setShowAddRegexForm((v) => !v)}
                >
                  <Plus size={13} />
                  <span>{showAddRegexForm ? "收起" : "新增正则"}</span>
                </button>
              </div>

              {showAddRegexForm && (
                <div className="win-custom-form">
                  <div className="win-custom-form-grid">
                    <label className="win-field">
                      <span className="win-field-label">筛选目标应用 / 插件</span>
                      <input
                        className="win-input"
                        placeholder="输入名称筛选..."
                        value={regexTargetFilter}
                        onChange={(e) => setRegexTargetFilter(e.target.value)}
                      />
                    </label>
                    <label className="win-field">
                      <span className="win-field-label">绑定目标</span>
                      <select
                        className="win-select"
                        value={regexTargetId}
                        onChange={(e) => setRegexTargetId(e.target.value)}
                      >
                        <option value="">请选择应用或插件...</option>
                        {filteredTargets.slice(0, 120).map((t) => (
                          <option key={t.id} value={t.id}>
                            [{t.category === "plugin" ? "插件" : "应用"}] {t.title}
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>
                  <div className="win-custom-form-grid">
                    <label className="win-field">
                      <span className="win-field-label">正则表达式（Rust regex 语法）</span>
                      <input
                        className="win-input win-input-mono"
                        placeholder="例如：^[A-Z]{2,}-\d+$ 或 ^https?://"
                        value={regexPattern}
                        onChange={(e) => setRegexPattern(e.target.value)}
                      />
                    </label>
                    <label className="win-field">
                      <span className="win-field-label">备注说明（可选）</span>
                      <input
                        className="win-input"
                        placeholder="例如：工单号 / 链接 / 色值"
                        value={regexNote}
                        onChange={(e) => setRegexNote(e.target.value)}
                      />
                    </label>
                  </div>
                  <label className="win-field">
                    <span className="win-field-label">实时测试文本（可选）</span>
                    <input
                      className="win-input"
                      placeholder="输入一段示例文本验证是否命中..."
                      value={regexSample}
                      onChange={(e) => setRegexSample(e.target.value)}
                    />
                  </label>
                  {regexValidation && (
                    <div
                      className={`win-regex-test-status ${
                        !regexValidation.valid
                          ? "is-error"
                          : regexValidation.matched === true
                          ? "is-match"
                          : "is-neutral"
                      }`}
                    >
                      {!regexValidation.valid
                        ? regexValidation.error
                        : regexValidation.matched === true
                        ? "正则有效 · 示例文本已命中"
                        : regexValidation.matched === false
                        ? "正则有效 · 示例文本未命中"
                        : "正则语法校验通过"}
                    </div>
                  )}
                  <div className="win-custom-form-actions">
                    <button
                      type="button"
                      className="win-btn-secondary"
                      onClick={() => setShowAddRegexForm(false)}
                    >
                      取消
                    </button>
                    <button
                      type="button"
                      className="win-btn-primary"
                      onClick={handleSaveRegexRule}
                    >
                      <Save size={13} />
                      <span>保存规则</span>
                    </button>
                  </div>
                </div>
              )}

              {(config.customRegexRules ?? []).length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未配置自定义匹配正则，点击右上角「新增正则」即可为常用应用或插件绑定快速匹配规则。
                </div>
              ) : (
                <div className="win-plugin-shortcuts-list">
                  {(config.customRegexRules ?? []).map((rule) => (
                    <div key={rule.id} className="win-custom-row">
                      <div className="win-custom-row-main">
                        <div className="win-custom-row-title-line">
                          <span className="win-tag-pill">
                            {rule.targetCategory === "plugin" ? "插件" : "应用"}
                          </span>
                          <span className="win-custom-row-title">
                            {rule.targetLabel || rule.targetId}
                          </span>
                          <code className="win-regex-pill">{rule.pattern}</code>
                        </div>
                        {rule.note && (
                          <div className="win-custom-row-sub">{rule.note}</div>
                        )}
                      </div>
                      <div className="win-custom-row-actions">
                        <WinToggleSwitch
                          checked={rule.enabled}
                          onChange={(checked) =>
                            handleToggleRegexRule(rule.id, checked)
                          }
                          ariaLabel={`启用 ${rule.targetLabel} 正则规则`}
                        />
                        <button
                          type="button"
                          className="win-icon-btn-subtle"
                          title="删除此正则规则"
                          onClick={() => handleDeleteRegexRule(rule)}
                        >
                          <X size={14} />
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </>
        )}

        {section === "sync" && (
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

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-head">
                <div className="win-plugin-shortcuts-title-wrap">
                  <Sparkles size={15} className="win-muted-icon" />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      插件快捷键管理（{boundPluginShortcuts.length}）
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      集中管理所有插件绑定的全局热键，支持点击键帽重新录制、新增或解绑（窗口打开方式由插件声明决定）
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className={
                    showAddPluginShortcut ? "win-btn-secondary" : "win-btn-primary"
                  }
                  onClick={() => {
                    setShowAddPluginShortcut((v) => !v);
                    setPluginHotkeyFeedback(null);
                  }}
                >
                  <Plus size={13} />
                  <span>{showAddPluginShortcut ? "收起新增" : "新增快捷键"}</span>
                </button>
              </div>

              {boundPluginShortcuts.length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未绑定任何插件快捷键，点击右上角「新增快捷键」绑定，或在插件设置页中通过 API 绑定
                </div>
              ) : (
                <div className="win-plugin-shortcuts-list">
                  {boundPluginShortcuts.map((item) => {
                    const plugin = pluginById.get(item.pluginId);
                    const pluginName = plugin?.name ?? item.pluginId;
                    const feat = item.featureCode
                      ? plugin?.features?.find((f) => f.code === item.featureCode)
                      : null;
                    const displayLabel = item.featureCode
                      ? `${pluginName} · ${feat?.explain || item.featureCode}`
                      : pluginName;
                    const isRec =
                      recordingPluginTarget?.pluginId === item.pluginId &&
                      recordingPluginTarget?.featureCode === item.featureCode &&
                      recordingPluginTarget?.openMode === item.openMode;
                    const keys = item.hotkey.split("+").filter(Boolean);

                    return (
                      <div key={item.targetKey} className="win-plugin-shortcut-row">
                        <div className="win-plugin-shortcut-meta">
                          <span className="win-plugin-shortcut-name">
                            {displayLabel}
                          </span>
                          {(item.openMode === "window" ||
                            (!item.openMode &&
                              Boolean(feat?.windowMode || plugin?.windowMode))) && (
                            <span className="win-kbd-pill">
                              {formatOpenModeBadge("window")}
                            </span>
                          )}
                          {!plugin && (
                            <span className="win-kbd-pill">未安装</span>
                          )}
                        </div>
                        <div className="win-plugin-shortcut-actions">
                          <button
                            type="button"
                            className={`win-kbd-trigger ${isRec ? "is-recording" : ""}`}
                            title="点击重新录制该插件快捷键"
                            onClick={() => {
                              setRecordingHotkey(false);
                              setPluginHotkeyFeedback(null);
                              setRecordingPluginTarget((prev) =>
                                prev &&
                                prev.pluginId === item.pluginId &&
                                prev.featureCode === item.featureCode &&
                                prev.openMode === item.openMode
                                  ? null
                                  : {
                                      pluginId: item.pluginId,
                                      featureCode: item.featureCode,
                                      openMode: item.openMode,
                                      label: displayLabel,
                                    }
                              );
                            }}
                          >
                            {isRec ? (
                              <kbd className="win-kbd is-accent">等待按键...</kbd>
                            ) : (
                              keys.map((k) => (
                                <kbd key={k} className="win-kbd">
                                  {k}
                                </kbd>
                              ))
                            )}
                          </button>
                          <button
                            type="button"
                            className="win-btn-secondary win-btn-icon-sm"
                            title="解绑此快捷键"
                            onClick={() =>
                              handleUnbindPluginShortcut(item, displayLabel)
                            }
                          >
                            <X size={12} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {showAddPluginShortcut && (
                installedPlugins.length === 0 ? (
                  <div className="win-plugin-shortcuts-empty">
                    当前暂无已安装的插件，请先在「插件商店」安装或启用插件后再绑定快捷键
                  </div>
                ) : (
                <div className="win-plugin-shortcut-add">
                  <select
                    className="win-select"
                    value={newShortcutPluginId}
                    onChange={(e) => {
                      setNewShortcutPluginId(e.target.value);
                      setNewShortcutFeature("");
                    }}
                  >
                    {installedPlugins.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                        {p.enabled ? "" : "（已禁用）"}
                      </option>
                    ))}
                  </select>

                  {selectedAddPlugin &&
                    selectedAddPlugin.features &&
                    selectedAddPlugin.features.length > 0 && (
                      <select
                        className="win-select"
                        value={newShortcutFeature}
                        onChange={(e) => setNewShortcutFeature(e.target.value)}
                      >
                        <option value="">默认入口</option>
                        {selectedAddPlugin.features.map((f) => (
                          <option key={f.code} value={f.code}>
                            {f.explain || f.code}
                          </option>
                        ))}
                      </select>
                    )}

                  <button
                    type="button"
                    className="win-btn-primary"
                    disabled={!selectedAddPlugin || !selectedAddPlugin.enabled}
                    onClick={() => {
                      if (!selectedAddPlugin) return;
                      const fc = newShortcutFeature || null;
                      const feat = fc
                        ? selectedAddPlugin.features?.find((f) => f.code === fc)
                        : null;
                      const label = fc
                        ? `${selectedAddPlugin.name} · ${feat?.explain || fc}`
                        : selectedAddPlugin.name;
                      setRecordingHotkey(false);
                      setPluginHotkeyFeedback("请按下要绑定的组合键（按 Esc 取消）");
                      setRecordingPluginTarget({
                        pluginId: selectedAddPlugin.id,
                        featureCode: fc,
                        openMode: null,
                        label,
                      });
                    }}
                  >
                    <Keyboard size={13} />
                    <span>
                      {recordingPluginTarget ? "等待按键..." : "录制并绑定"}
                    </span>
                  </button>
                </div>
                )
              )}

              {pluginHotkeyFeedback && (
                <div className="win-inline-notice">{pluginHotkeyFeedback}</div>
              )}
            </div>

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
              icon={<ShieldCheck size={16} />}
              title="以管理员权限打开所选应用"
              description="在搜索结果或最近打开磁贴上按住 Ctrl 配合回车或单击，直接以管理员身份提权运行"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">Ctrl</kbd>
                  <kbd className="win-kbd">Enter</kbd>
                  <span style={{ fontSize: 11, color: "var(--text-tertiary)", margin: "0 2px" }}>/</span>
                  <kbd className="win-kbd">Ctrl</kbd>
                  <kbd className="win-kbd">单击</kbd>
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

        {section === "about" && (
          <>
            <h2 className="win-section-title">关于</h2>

            <div className="win-about-hero">
              <div className="win-about-brand">
                <div className="win-about-logo" aria-hidden="true">
                  L
                </div>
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
        )}
      </section>
    </div>
  );
};
