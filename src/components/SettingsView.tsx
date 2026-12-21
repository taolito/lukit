import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Cloud,
  FileCode2,
  Info,
  Keyboard,
  Palette,
  SlidersHorizontal,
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
  startHotkeyRecordingSession,
  parsePluginShortcutTarget,
  type ParsedPluginShortcutTarget,
} from "../utils/shortcuts";
import {
  KEYWORD_ROUTES,
  PROTOCOL_META,
  type SettingsSection,
  type SettingsViewProps,
} from "./settings/constants";
import { AppearanceSection } from "./settings/AppearanceSection";
import { BehaviorSection } from "./settings/BehaviorSection";
import { SyncSection } from "./settings/SyncSection";
import { ShortcutsSection } from "./settings/ShortcutsSection";
import { AboutSection, ConfigSection } from "./settings/AboutAndConfigSections";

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
  const [pickingAppFile, setPickingAppFile] = useState(false);

  const [searchableTargets, setSearchableTargets] = useState<SearchableTarget[]>([]);
  const [showAddRegexForm, setShowAddRegexForm] = useState(false);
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
  const [confirmUnbindTargetKey, setConfirmUnbindTargetKey] = useState<string | null>(null);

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
    setRecordingPluginTarget(null);
    setRecordingHotkey(false);
    setConfirmUnbindTargetKey(null);
  }, [section]);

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
    const target = recordingPluginTarget;

    const stop = startHotkeyRecordingSession({
      onCancel: () => {
        setRecordingPluginTarget(null);
        setPluginHotkeyFeedback("已取消插件快捷键录制");
      },
      onCapture: async (combo) => {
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
      },
    });

    return () => {
      stop();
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

    const stop = startHotkeyRecordingSession({
      onCancel: () => {
        setRecordingHotkey(false);
        setHotkeyFeedback("已取消快捷键录制");
      },
      onInvalid: () => {
        setHotkeyFeedback("请按下修饰键（Ctrl/Alt/Shift/Win）+ 主键，或按 Esc 取消");
      },
      onCapture: async (combo) => {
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
      },
    });

    return () => {
      stop();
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

  const handleAutoUpdatePluginsChange = (autoUpdatePlugins: boolean) => {
    onUpdateConfig({
      ...config,
      autoUpdatePlugins,
    });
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

  const targetOptions = useMemo(
    () =>
      searchableTargets.map((t) => ({
        value: t.id,
        label: t.title,
        badge: t.category === "plugin" ? "插件" : "应用",
        subtitle: t.subtitle || undefined,
      })),
    [searchableTargets]
  );

  const handlePickLocalApp = async () => {
    setPickingAppFile(true);
    try {
      const picked = await invoke<PickedLocalApp | null>("pick_local_app_file");
      if (!picked) return;
      const normalizedPath = picked.path.trim().toLowerCase();
      const existing = (config.customApps ?? []).find(
        (a) => a.exec.trim().toLowerCase() === normalizedPath
      );
      if (existing) {
        setBehaviorNotice(`「${existing.name}」已在导入列表中`);
        return;
      }
      const entry: CustomAppEntry = {
        id: `custom:app:${Date.now().toString(36)}`,
        name: picked.name.trim() || picked.path,
        exec: picked.path.trim(),
        args: [],
        workingDir: picked.workingDir?.trim() || null,
        aliases: [],
        description: "",
      };
      const nextApps = [...(config.customApps ?? []), entry];
      await onUpdateConfig({ ...config, customApps: nextApps });
      setBehaviorNotice(`已导入「${entry.name}」，现在可在主搜索框直接检索打开`);
    } catch (err) {
      setBehaviorNotice(`选择文件失败：${String(err)}`);
    } finally {
      setPickingAppFile(false);
    }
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
    setRecordingPluginTarget(null);
    setRecordingHotkey(false);
    setConfirmUnbindTargetKey(null);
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
          <AppearanceSection
            config={config}
            autostartEnabled={autostartEnabled}
            togglingAutostart={togglingAutostart}
            autostartNotice={autostartNotice}
            handleThemeChange={handleThemeChange}
            handleMaterialChange={handleMaterialChange}
            handleHideOnBlurChange={handleHideOnBlurChange}
            handleAutoUpdatePluginsChange={handleAutoUpdatePluginsChange}
            handleToggleAutostart={handleToggleAutostart}
          />
        )}

        {section === "behavior" && (
          <BehaviorSection
            config={config}
            appCount={appCount}
            rescanning={rescanning}
            behaviorNotice={behaviorNotice}
            pickingAppFile={pickingAppFile}
            showAddRegexForm={showAddRegexForm}
            setShowAddRegexForm={setShowAddRegexForm}
            regexTargetId={regexTargetId}
            setRegexTargetId={setRegexTargetId}
            regexPattern={regexPattern}
            setRegexPattern={setRegexPattern}
            regexNote={regexNote}
            setRegexNote={setRegexNote}
            regexSample={regexSample}
            setRegexSample={setRegexSample}
            regexValidation={regexValidation}
            targetOptions={targetOptions}
            handlePinyinChange={handlePinyinChange}
            handleRegexMatchChange={handleRegexMatchChange}
            handleRescan={handleRescan}
            handlePickLocalApp={handlePickLocalApp}
            handleDeleteCustomApp={handleDeleteCustomApp}
            handleSaveRegexRule={handleSaveRegexRule}
            handleToggleRegexRule={handleToggleRegexRule}
            handleDeleteRegexRule={handleDeleteRegexRule}
          />
        )}

        {section === "sync" && (
          <SyncSection
            config={config}
            activeProtocol={activeProtocol}
            syncEnabled={syncEnabled}
            activeMeta={activeMeta}
            autoSyncEnabled={autoSyncEnabled}
            autoSyncInterval={autoSyncInterval}
            autoSyncIntervalText={autoSyncIntervalText}
            davUrl={davUrl}
            setDavUrl={setDavUrl}
            davUser={davUser}
            setDavUser={setDavUser}
            davPass={davPass}
            setDavPass={setDavPass}
            gitRepoUrl={gitRepoUrl}
            setGitRepoUrl={setGitRepoUrl}
            gitBranch={gitBranch}
            setGitBranch={setGitBranch}
            gitToken={gitToken}
            setGitToken={setGitToken}
            s3Endpoint={s3Endpoint}
            setS3Endpoint={setS3Endpoint}
            s3Bucket={s3Bucket}
            setS3Bucket={setS3Bucket}
            s3Region={s3Region}
            setS3Region={setS3Region}
            s3AccessKey={s3AccessKey}
            setS3AccessKey={setS3AccessKey}
            s3SecretKey={s3SecretKey}
            setS3SecretKey={setS3SecretKey}
            syncBusy={syncBusy}
            syncNotice={syncNotice}
            showAdvancedSync={showAdvancedSync}
            setShowAdvancedSync={setShowAdvancedSync}
            confirmPullSync={confirmPullSync}
            setConfirmPullSync={setConfirmPullSync}
            confirmPushSync={confirmPushSync}
            setConfirmPushSync={setConfirmPushSync}
            confirmClearKey={confirmClearKey}
            setConfirmClearKey={setConfirmClearKey}
            encStatus={encStatus}
            masterKeyInput={masterKeyInput}
            setMasterKeyInput={setMasterKeyInput}
            cryptoNotice={cryptoNotice}
            handleToggleSyncEnabled={handleToggleSyncEnabled}
            handleProtocolChange={handleProtocolChange}
            handleToggleAutoSync={handleToggleAutoSync}
            handleAutoSyncIntervalChange={handleAutoSyncIntervalChange}
            handleSyncOrSave={handleSyncOrSave}
            handleConfirmPushSync={handleConfirmPushSync}
            handleConfirmPullSync={handleConfirmPullSync}
            handleSaveMasterKey={handleSaveMasterKey}
            handleConfirmClearKey={handleConfirmClearKey}
          />
        )}

        {section === "config" && (
          <ConfigSection
            copied={copied}
            dataRoot={dataRoot}
            configJsonText={configJsonText}
            handleOpenDataDir={handleOpenDataDir}
            handleCopyConfig={handleCopyConfig}
          />
        )}

        {section === "shortcuts" && (
          <ShortcutsSection
            config={config}
            recordingHotkey={recordingHotkey}
            setRecordingHotkey={setRecordingHotkey}
            hotkeyFeedback={hotkeyFeedback}
            setHotkeyFeedback={setHotkeyFeedback}
            installedPlugins={installedPlugins}
            recordingPluginTarget={recordingPluginTarget}
            setRecordingPluginTarget={setRecordingPluginTarget}
            pluginHotkeyFeedback={pluginHotkeyFeedback}
            setPluginHotkeyFeedback={setPluginHotkeyFeedback}
            newShortcutPluginId={newShortcutPluginId}
            setNewShortcutPluginId={setNewShortcutPluginId}
            newShortcutFeature={newShortcutFeature}
            setNewShortcutFeature={setNewShortcutFeature}
            showAddPluginShortcut={showAddPluginShortcut}
            setShowAddPluginShortcut={setShowAddPluginShortcut}
            confirmUnbindTargetKey={confirmUnbindTargetKey}
            setConfirmUnbindTargetKey={setConfirmUnbindTargetKey}
            shortcutKeys={shortcutKeys}
            boundPluginShortcuts={boundPluginShortcuts}
            pluginById={pluginById}
            selectedAddPlugin={selectedAddPlugin}
            handleUnbindPluginShortcut={handleUnbindPluginShortcut}
            handleResetHotkey={handleResetHotkey}
          />
        )}

        {section === "about" && (
          <AboutSection
            appInfo={appInfo}
            dataRoot={dataRoot}
            checkingUpdate={checkingUpdate}
            updateResult={updateResult}
            aboutNotice={aboutNotice}
            handleOpenDataDir={handleOpenDataDir}
            handleOpenExternalUrl={handleOpenExternalUrl}
            handleCheckUpdate={handleCheckUpdate}
            handleCopyEnvInfo={handleCopyEnvInfo}
          />
        )}
      </section>
    </div>
  );
};
