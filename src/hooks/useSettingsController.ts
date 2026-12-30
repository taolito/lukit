import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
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
  SyncConnectionTestResult,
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
  PROTOCOL_META,
  SETTINGS_SEARCH_INDEX,
  type SettingsSearchEntry,
  type SettingsSection,
  type SettingsViewProps,
} from "../components/settings/constants";
import type { BannerTone } from "../components/settings/FluentControls";

export interface SectionFeedback {
  tone: BannerTone;
  message: string;
  detail?: string | null;
}

function formatError(err: unknown): string {
  if (err instanceof Error) return err.message;
  if (typeof err === "string") return err;
  return String(err);
}

export function useSettingsController({
  config,
  appCount,
  dataRoot,
  filterQuery,
  onUpdateConfig,
  onApplyRemoteConfig,
  onRescanned,
}: SettingsViewProps) {
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [highlightedSettingId, setHighlightedSettingId] = useState<string | null>(null);
  const [searchDismissedQuery, setSearchDismissedQuery] = useState("");

  const [rescanning, setRescanning] = useState(false);
  const [rescanDone, setRescanDone] = useState(false);
  const [pickingAppFile, setPickingAppFile] = useState(false);
  const [behaviorFeedback, setBehaviorFeedback] = useState<SectionFeedback | null>(null);

  const [searchableTargets, setSearchableTargets] = useState<SearchableTarget[]>([]);
  const [showAddRegexForm, setShowAddRegexForm] = useState(false);
  const [regexTargetId, setRegexTargetId] = useState("");
  const [regexPattern, setRegexPattern] = useState("");
  const [regexNote, setRegexNote] = useState("");
  const [regexSample, setRegexSample] = useState("");
  const [regexValidation, setRegexValidation] =
    useState<RegexValidationResult | null>(null);
  const [copied, setCopied] = useState(false);
  const [autostartEnabled, setAutostartEnabled] = useState<boolean>(
    Boolean(config.launchAtLogin)
  );
  const [togglingAutostart, setTogglingAutostart] = useState(false);
  const [appearanceFeedback, setAppearanceFeedback] = useState<SectionFeedback | null>(null);

  // 快捷键录制与反馈
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [hotkeySaved, setHotkeySaved] = useState(false);
  const [shortcutFeedback, setShortcutFeedback] = useState<SectionFeedback | null>(null);
  const [installedPlugins, setInstalledPlugins] = useState<
    InstalledPluginSummary[]
  >([]);
  const [recordingPluginTarget, setRecordingPluginTarget] = useState<{
    pluginId: string;
    featureCode: string | null;
    openMode: "window" | "main" | null;
    label: string;
  } | null>(null);
  const [newShortcutPluginId, setNewShortcutPluginId] = useState("");
  const [newShortcutFeature, setNewShortcutFeature] = useState("");
  const [showAddPluginShortcut, setShowAddPluginShortcut] = useState(false);

  // 云同步与加密：按协议独立状态
  const activeProtocol: SyncProtocol =
    config.webdav?.protocol === "git" || config.webdav?.protocol === "s3"
      ? config.webdav.protocol
      : "webdav";

  const [davUrl, setDavUrl] = useState(config.webdav?.url ?? "");
  const [davUser, setDavUser] = useState(config.webdav?.username ?? "");
  const [davPass, setDavPass] = useState(config.webdav?.password ?? "");
  const [davFolder, setDavFolder] = useState(
    config.webdav?.syncFolder || "lukit"
  );
  const [davRemotePath, setDavRemotePath] = useState(
    config.webdav?.remotePath || "lukit-sync.json"
  );
  const [maxPluginSyncKb, setMaxPluginSyncKb] = useState(
    config.webdav?.maxPluginSyncKb || 64
  );

  const [gitRepoUrl, setGitRepoUrl] = useState(config.webdav?.gitRepoUrl ?? "");
  const [gitBranch, setGitBranch] = useState(config.webdav?.gitBranch || "main");
  const [gitToken, setGitToken] = useState(config.webdav?.gitToken ?? "");

  const [s3Endpoint, setS3Endpoint] = useState(config.webdav?.s3Endpoint ?? "");
  const [s3Bucket, setS3Bucket] = useState(config.webdav?.s3Bucket ?? "");
  const [s3Region, setS3Region] = useState(config.webdav?.s3Region || "auto");
  const [s3AccessKey, setS3AccessKey] = useState(
    config.webdav?.s3AccessKey ?? ""
  );
  const [s3SecretKey, setS3SecretKey] = useState(
    config.webdav?.s3SecretKey ?? ""
  );

  const [syncBusy, setSyncBusy] = useState<"test" | "sync" | "push" | "pull" | null>(
    null
  );
  const [syncDone, setSyncDone] = useState(false);
  const [syncFeedback, setSyncFeedback] = useState<SectionFeedback | null>(null);
  const [showAdvancedSync, setShowAdvancedSync] = useState(false);

  const [confirmPullSync, setConfirmPullSync] = useState(false);
  const [confirmPushSync, setConfirmPushSync] = useState(false);
  const [confirmClearKey, setConfirmClearKey] = useState(false);
  const [confirmUnbindTargetKey, setConfirmUnbindTargetKey] = useState<
    string | null
  >(null);

  const [encStatus, setEncStatus] = useState<SyncEncryptionStatus | null>(null);
  const [masterKeyInput, setMasterKeyInput] = useState("");
  const [keySaved, setKeySaved] = useState(false);

  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(
    null
  );
  const [aboutFeedback, setAboutFeedback] = useState<SectionFeedback | null>(null);
  const [envCopied, setEnvCopied] = useState(false);

  useEffect(() => {
    setDavUrl(config.webdav?.url ?? "");
    setDavUser(config.webdav?.username ?? "");
    setDavPass(config.webdav?.password ?? "");
    setDavFolder(config.webdav?.syncFolder || "lukit");
    setDavRemotePath(config.webdav?.remotePath || "lukit-sync.json");
    setMaxPluginSyncKb(config.webdav?.maxPluginSyncKb || 64);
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

  useEffect(() => {
    if (!rescanDone) return;
    const timer = window.setTimeout(() => setRescanDone(false), 2000);
    return () => window.clearTimeout(timer);
  }, [rescanDone]);

  useEffect(() => {
    if (!hotkeySaved) return;
    const timer = window.setTimeout(() => setHotkeySaved(false), 2000);
    return () => window.clearTimeout(timer);
  }, [hotkeySaved]);

  useEffect(() => {
    if (!syncDone) return;
    const timer = window.setTimeout(() => setSyncDone(false), 2200);
    return () => window.clearTimeout(timer);
  }, [syncDone]);

  useEffect(() => {
    if (!keySaved) return;
    const timer = window.setTimeout(() => setKeySaved(false), 2000);
    return () => window.clearTimeout(timer);
  }, [keySaved]);

  useEffect(() => {
    if (!envCopied) return;
    const timer = window.setTimeout(() => setEnvCopied(false), 2000);
    return () => window.clearTimeout(timer);
  }, [envCopied]);

  useEffect(() => {
    if (!highlightedSettingId) return;
    let highlightedEl: HTMLElement | null = null;
    const timer = window.setTimeout(() => {
      const el = document.querySelector(`[data-setting-id="${highlightedSettingId}"]`);
      if (el instanceof HTMLElement) {
        highlightedEl = el;
        el.scrollIntoView({ behavior: "smooth", block: "center" });
        el.classList.add("is-search-highlight");
      }
    }, 30);
    const clearTimer = window.setTimeout(() => {
      highlightedEl?.classList.remove("is-search-highlight");
      setHighlightedSettingId(null);
    }, 1600);
    return () => {
      window.clearTimeout(timer);
      window.clearTimeout(clearTimer);
      highlightedEl?.classList.remove("is-search-highlight");
    };
  }, [highlightedSettingId, section]);

  // 实时搜索匹配全量设置索引
  const trimmedQuery = filterQuery.trim();
  useEffect(() => {
    if (!trimmedQuery || trimmedQuery !== searchDismissedQuery) {
      setSearchDismissedQuery("");
    }
  }, [trimmedQuery, searchDismissedQuery]);

  const searchResults: SettingsSearchEntry[] = useMemo(() => {
    if (!trimmedQuery) return [];
    const tokens = trimmedQuery.toLowerCase().split(/\s+/).filter(Boolean);
    return SETTINGS_SEARCH_INDEX.filter((entry) => {
      const haystack = `${entry.sectionLabel} ${entry.title} ${entry.description} ${entry.keywords.join(" ")}`.toLowerCase();
      return tokens.every((tok) => haystack.includes(tok));
    });
  }, [trimmedQuery]);

  const isSearching = Boolean(trimmedQuery) && trimmedQuery !== searchDismissedQuery;

  const jumpToSearchEntry = (entry: SettingsSearchEntry) => {
    setSection(entry.section);
    setSearchDismissedQuery(trimmedQuery);
    setHighlightedSettingId(entry.id);
  };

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
      .catch(() => {});
  }, [section, config.pluginShortcuts]);

  useEffect(() => {
    if (!recordingPluginTarget) return;
    document.body.dataset.recordingHotkey = "true";
    const target = recordingPluginTarget;

    const stop = startHotkeyRecordingSession({
      onCancel: () => {
        setRecordingPluginTarget(null);
      },
      onCapture: async (combo) => {
        setRecordingPluginTarget(null);
        setShortcutFeedback(null);
        try {
          const updated = await invoke<LukitConfig>("set_plugin_shortcut", {
            pluginId: target.pluginId,
            featureCode: target.featureCode,
            openMode: target.openMode,
            hotkey: combo,
          });
          onApplyRemoteConfig(updated);
          setShortcutFeedback({
            tone: "success",
            message: `已将「${target.label}」绑定为 ${combo}`,
          });
        } catch (err) {
          setShortcutFeedback({
            tone: "error",
            message: `绑定快捷键 ${combo} 失败`,
            detail: formatError(err),
          });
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
      },
      onInvalid: () => {
        setShortcutFeedback({
          tone: "warning",
          message: "快捷键需包含修饰键（Ctrl / Alt / Shift / Super）或使用功能键 F1–F12",
        });
      },
      onCapture: async (combo) => {
        setRecordingHotkey(false);
        setShortcutFeedback(null);
        try {
          const updated = await invoke<LukitConfig>("update_hotkey", {
            hotkey: combo,
          });
          onApplyRemoteConfig(updated);
          setHotkeySaved(true);
          setShortcutFeedback({
            tone: "success",
            message: `主唤起快捷键已更新为 ${combo}`,
          });
        } catch (err) {
          setShortcutFeedback({
            tone: "error",
            message: `注册全局快捷键 ${combo} 失败`,
            detail: formatError(err),
          });
        }
      },
    });

    return () => {
      stop();
      delete document.body.dataset.recordingHotkey;
    };
  }, [recordingHotkey, recordingPluginTarget, onApplyRemoteConfig]);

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
    remotePath: davRemotePath.trim().replace(/^\/+|\/+$/g, "") || "lukit-sync.json",
    maxPluginSyncKb: Math.max(16, Math.min(512, Math.round(maxPluginSyncKb || 64))),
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
    void onUpdateConfig({ ...config, theme });
  };

  const handleMaterialChange = (material: MaterialMode) => {
    void onUpdateConfig({ ...config, material });
  };

  const handleHideOnBlurChange = (hideOnBlur: boolean) => {
    void onUpdateConfig({
      ...config,
      window: { ...config.window, hideOnBlur },
    });
  };

  const handleViewRetentionChange = (viewRetentionSeconds: number) => {
    void onUpdateConfig({
      ...config,
      window: { ...config.window, viewRetentionSeconds },
    });
  };

  const handleAutoUpdatePluginsChange = (autoUpdatePlugins: boolean) => {
    void onUpdateConfig({
      ...config,
      autoUpdatePlugins,
    });
  };

  const handlePinyinChange = (pinyin: boolean) => {
    void onUpdateConfig({
      ...config,
      search: { ...config.search, pinyin },
    });
  };

  const handleFrecencyChange = (frecency: boolean) => {
    void onUpdateConfig({
      ...config,
      search: { ...config.search, frecency },
    });
  };

  const handleAppsFirstChange = (appsFirst: boolean) => {
    void onUpdateConfig({
      ...config,
      search: { ...config.search, appsFirst },
    });
  };

  const handleClipboardAutoFillChange = (clipboardAutoFillSeconds: number) => {
    void onUpdateConfig({
      ...config,
      search: { ...config.search, clipboardAutoFillSeconds },
    });
  };

  const handleRegexMatchChange = (regexMatch: boolean) => {
    void onUpdateConfig({
      ...config,
      search: { ...config.search, regexMatch },
    });
  };

  const handleRescan = async () => {
    setRescanning(true);
    setBehaviorFeedback(null);
    try {
      const count = await invoke<number>("rescan_apps");
      onRescanned(count);
      setRescanDone(true);
      setBehaviorFeedback({
        tone: "success",
        message: `索引已更新，共收录 ${count} 个本地应用`,
      });
    } catch (err) {
      setBehaviorFeedback({
        tone: "error",
        message: "重新扫描应用索引失败",
        detail: formatError(err),
      });
    } finally {
      setRescanning(false);
    }
  };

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
    setBehaviorFeedback(null);
    try {
      const picked = await invoke<PickedLocalApp | null>("pick_local_app_file");
      if (!picked) return;
      const normalizedPath = picked.path.trim().toLowerCase();
      const existing = (config.customApps ?? []).find(
        (a) => a.exec.trim().toLowerCase() === normalizedPath
      );
      if (existing) {
        setBehaviorFeedback({
          tone: "info",
          message: `「${existing.name}」已在自定义应用列表中`,
        });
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
      setBehaviorFeedback({
        tone: "success",
        message: `已导入「${entry.name}」并加入检索索引`,
      });
    } catch (err) {
      setBehaviorFeedback({
        tone: "error",
        message: "导入本地应用失败",
        detail: formatError(err),
      });
    } finally {
      setPickingAppFile(false);
    }
  };

  const handleDeleteCustomApp = async (entry: CustomAppEntry) => {
    const nextApps = (config.customApps ?? []).filter((a) => a.id !== entry.id);
    await onUpdateConfig({ ...config, customApps: nextApps });
  };

  const handleSaveRegexRule = async () => {
    setBehaviorFeedback(null);
    const target = searchableTargets.find((t) => t.id === regexTargetId);
    const pattern = regexPattern.trim();
    if (!target) {
      setBehaviorFeedback({
        tone: "warning",
        message: "请先选择要绑定的应用或插件目标",
      });
      return;
    }
    if (!pattern) {
      setBehaviorFeedback({
        tone: "warning",
        message: "请填写正则表达式",
      });
      return;
    }
    const check = await invoke<RegexValidationResult>("validate_regex_pattern", {
      pattern,
      sample: null,
    });
    if (!check.valid) {
      setRegexValidation(check);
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
    setBehaviorFeedback({
      tone: "success",
      message: `已新增正则规则，命中时自动推荐「${target.title}」`,
    });
  };

  const handleToggleRegexRule = async (ruleId: string, enabled: boolean) => {
    const nextRules = (config.customRegexRules ?? []).map((r) =>
      r.id === ruleId ? { ...r, enabled } : r
    );
    await onUpdateConfig({ ...config, customRegexRules: nextRules });
  };

  const handleDeleteRegexRule = async (rule: CustomRegexRule) => {
    const nextRules = (config.customRegexRules ?? []).filter(
      (r) => r.id !== rule.id
    );
    await onUpdateConfig({ ...config, customRegexRules: nextRules });
  };

  const handleToggleSyncEnabled = (enabled: boolean) => {
    setConfirmPullSync(false);
    setSyncFeedback(null);
    void onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({
        enabled,
        encryptEnabled: enabled ? true : config.webdav.encryptEnabled,
      }),
    });
  };

  const handleProtocolChange = (nextProtocol: SyncProtocol) => {
    setConfirmPullSync(false);
    setConfirmPushSync(false);
    setSyncFeedback(null);
    void onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ protocol: nextProtocol }),
    });
  };

  const handleToggleAutoSync = (autoSyncEnabled: boolean) => {
    void onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ autoSyncEnabled }),
    });
  };

  const handleAutoSyncIntervalChange = (autoSyncIntervalMinutes: number) => {
    void onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ autoSyncIntervalMinutes }),
    });
  };

  const handleMaxPluginSyncKbChange = (kb: number) => {
    setMaxPluginSyncKb(kb);
    void onUpdateConfig({
      ...config,
      webdav: buildMergedWebDav({ maxPluginSyncKb: kb }),
    });
  };

  const handleTestSyncConnection = async () => {
    setSyncFeedback(null);
    const candidate = buildMergedWebDav();
    setSyncBusy("test");
    try {
      const res = await invoke<SyncConnectionTestResult>("test_sync_connection", {
        webdav: candidate,
      });
      setSyncFeedback({
        tone: res.ok ? "success" : "error",
        message: res.message,
        detail: res.detail ?? null,
      });
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "连接测试异常",
        detail: formatError(err),
      });
    } finally {
      setSyncBusy(null);
    }
  };

  const handleSyncOrSave = async () => {
    setSyncFeedback(null);
    const nextWebdav = buildMergedWebDav({ enabled: true });

    if (activeProtocol === "git" || activeProtocol === "s3") {
      try {
        await onUpdateConfig({ ...config, webdav: nextWebdav });
        setSyncDone(true);
        setSyncFeedback({
          tone: "success",
          message: `已保存 ${PROTOCOL_META[activeProtocol].name} 同步配置`,
          detail: "可点击「测试连接」验证连通性与凭据是否正确",
        });
      } catch (err) {
        setSyncFeedback({
          tone: "error",
          message: "保存配置失败",
          detail: formatError(err),
        });
      }
      return;
    }

    if (!nextWebdav.url) {
      setSyncFeedback({
        tone: "warning",
        message: "请先填写 WebDAV 服务器地址后再执行同步",
      });
      return;
    }

    setSyncBusy("sync");
    try {
      await onUpdateConfig({ ...config, webdav: nextWebdav });
      const resp = await invoke<PullSyncResponse>("webdav_sync_merge");
      onApplyRemoteConfig(resp.config);
      setSyncDone(true);
      const r = resp.report;
      const installed = r.autoInstalledPlugins ?? [];
      if (r.skipped && installed.length === 0) {
        setSyncFeedback({
          tone: "success",
          message: "本地与云端已是最新一致状态，无需传输",
        });
      } else {
        const parts: string[] = [];
        if (r.localUpdated) parts.push("已合入云端变更");
        if (r.remotePushed) parts.push("已推送本地变更");
        if (installed.length > 0) parts.push(`自动补装 ${installed.length} 个插件`);
        setSyncFeedback({
          tone: "success",
          message: parts.length > 0 ? `双向同步完成：${parts.join("，")}` : "双向同步已完成",
          detail: `共 ${r.pluginCount} 个插件配置 · ${(r.totalBytes / 1024).toFixed(1)} KB`,
        });
      }
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "WebDAV 同步失败",
        detail: formatError(err),
      });
    } finally {
      setSyncBusy(null);
    }
  };

  const handleConfirmPushSync = async () => {
    setConfirmPushSync(false);
    setSyncFeedback(null);
    if (activeProtocol !== "webdav" || !davUrl.trim()) {
      setSyncFeedback({ tone: "warning", message: "请先填写 WebDAV 服务器地址" });
      return;
    }
    setSyncBusy("push");
    try {
      await onUpdateConfig({
        ...config,
        webdav: buildMergedWebDav({ enabled: true }),
      });
      const report = await invoke<SyncReport>("webdav_sync_push");
      const refreshed = await invoke<LukitConfig>("get_config");
      onApplyRemoteConfig(refreshed);
      setSyncDone(true);
      setSyncFeedback({
        tone: "success",
        message: "已强制推送本地配置覆盖云端",
        detail: `${report.pluginCount} 个插件配置 · ${(report.totalBytes / 1024).toFixed(1)} KB`,
      });
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "推送覆盖云端失败",
        detail: formatError(err),
      });
    } finally {
      setSyncBusy(null);
    }
  };

  const handleConfirmPullSync = async () => {
    setConfirmPullSync(false);
    setSyncFeedback(null);
    if (activeProtocol !== "webdav" || !davUrl.trim()) {
      setSyncFeedback({ tone: "warning", message: "请先填写 WebDAV 服务器地址" });
      return;
    }
    setSyncBusy("pull");
    try {
      await onUpdateConfig({
        ...config,
        webdav: buildMergedWebDav({ enabled: true }),
      });
      const resp = await invoke<PullSyncResponse>("webdav_sync_pull");
      onApplyRemoteConfig(resp.config);
      setSyncDone(true);
      setSyncFeedback({
        tone: "success",
        message: "已拉取云端备份并覆盖本地配置",
        detail: `${resp.report.pluginCount} 个插件配置`,
      });
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "拉取覆盖本地失败",
        detail: formatError(err),
      });
    } finally {
      setSyncBusy(null);
    }
  };

  const handleSaveMasterKey = async () => {
    setSyncFeedback(null);
    if (!masterKeyInput.trim() && encStatus?.configured) {
      setConfirmClearKey(true);
      return;
    }
    try {
      await invoke<boolean>("set_sync_encryption_key", {
        passphrase: masterKeyInput,
      });
      setMasterKeyInput("");
      const status = await invoke<SyncEncryptionStatus>(
        "get_sync_encryption_status"
      );
      setEncStatus(status);
      setKeySaved(true);
      setSyncFeedback({
        tone: "success",
        message: "端到端加密主密钥已更新（仅保存于本机）",
      });
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "更新加密主密钥失败",
        detail: formatError(err),
      });
    }
  };

  const handleConfirmClearKey = async () => {
    setConfirmClearKey(false);
    setSyncFeedback(null);
    try {
      await invoke<boolean>("set_sync_encryption_key", { passphrase: "" });
      const status = await invoke<SyncEncryptionStatus>(
        "get_sync_encryption_status"
      );
      setEncStatus(status);
      setKeySaved(true);
      setSyncFeedback({
        tone: "info",
        message: "已清除本机加密主密钥",
      });
    } catch (err) {
      setSyncFeedback({
        tone: "error",
        message: "清除主密钥失败",
        detail: formatError(err),
      });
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
    setAppearanceFeedback(null);
    setAutostartEnabled(next);
    try {
      const updated = await invoke<LukitConfig>("set_autostart", {
        enabled: next,
      });
      setAutostartEnabled(Boolean(updated.launchAtLogin));
      onApplyRemoteConfig(updated);
    } catch (err) {
      setAutostartEnabled(!next);
      setAppearanceFeedback({
        tone: "error",
        message: "切换开机自启动失败",
        detail: formatError(err),
      });
    } finally {
      setTogglingAutostart(false);
    }
  };

  const handleOpenDataDir = async () => {
    try {
      await invoke("open_data_dir");
    } catch (err) {
      setAboutFeedback({
        tone: "error",
        message: "无法打开本地数据目录",
        detail: formatError(err),
      });
    }
  };

  const handleOpenExternalUrl = async (url: string) => {
    try {
      await invoke("open_external_url", { url });
    } catch (err) {
      setAboutFeedback({
        tone: "error",
        message: "打开外部链接失败",
        detail: formatError(err),
      });
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    setAboutFeedback(null);
    try {
      const res = await invoke<UpdateCheckResult>("check_app_update");
      setUpdateResult(res);
      if (!res.hasUpdate) {
        setAboutFeedback({
          tone: "success",
          message: res.message || `当前已是最新版本 v${res.currentVersion}`,
        });
      }
    } catch (err) {
      setAboutFeedback({
        tone: "error",
        message: "检查更新失败，请检查网络连接",
        detail: formatError(err),
      });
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
      setEnvCopied(true);
    } catch {
      // ignore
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

  const handleUnbindPluginShortcut = async (
    item: ParsedPluginShortcutTarget,
    label: string
  ) => {
    setRecordingPluginTarget(null);
    setRecordingHotkey(false);
    setConfirmUnbindTargetKey(null);
    setShortcutFeedback(null);
    try {
      const updated = await invoke<LukitConfig>("set_plugin_shortcut", {
        pluginId: item.pluginId,
        featureCode: item.featureCode,
        openMode: item.openMode,
        hotkey: null,
      });
      onApplyRemoteConfig(updated);
      setShortcutFeedback({
        tone: "info",
        message: `已移除「${label}」的快捷键绑定`,
      });
    } catch (err) {
      setShortcutFeedback({
        tone: "error",
        message: "移除快捷键失败",
        detail: formatError(err),
      });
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
    setShortcutFeedback(null);
    try {
      const updated = await invoke<LukitConfig>("update_hotkey", {
        hotkey: "Alt+Space",
      });
      onApplyRemoteConfig(updated);
      setHotkeySaved(true);
      setShortcutFeedback({
        tone: "success",
        message: "已恢复默认主快捷键 Alt+Space",
      });
    } catch (err) {
      setShortcutFeedback({
        tone: "error",
        message: "恢复默认快捷键失败",
        detail: formatError(err),
      });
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

  return {
    section,
    setSection,
    highlightedSettingId,
    isSearching,
    trimmedQuery,
    searchResults,
    jumpToSearchEntry,
    rescanning,
    rescanDone,
    pickingAppFile,
    behaviorFeedback,
    setBehaviorFeedback,
    showAddRegexForm,
    setShowAddRegexForm,
    regexTargetId,
    setRegexTargetId,
    regexPattern,
    setRegexPattern,
    regexNote,
    setRegexNote,
    regexSample,
    setRegexSample,
    regexValidation,
    copied,
    autostartEnabled,
    togglingAutostart,
    appearanceFeedback,
    setAppearanceFeedback,
    recordingHotkey,
    setRecordingHotkey,
    hotkeySaved,
    shortcutFeedback,
    setShortcutFeedback,
    installedPlugins,
    recordingPluginTarget,
    setRecordingPluginTarget,
    newShortcutPluginId,
    setNewShortcutPluginId,
    newShortcutFeature,
    setNewShortcutFeature,
    showAddPluginShortcut,
    setShowAddPluginShortcut,
    activeProtocol,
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
    syncDone,
    syncFeedback,
    setSyncFeedback,
    showAdvancedSync,
    setShowAdvancedSync,
    confirmPullSync,
    setConfirmPullSync,
    confirmPushSync,
    setConfirmPushSync,
    confirmClearKey,
    setConfirmClearKey,
    confirmUnbindTargetKey,
    setConfirmUnbindTargetKey,
    encStatus,
    masterKeyInput,
    setMasterKeyInput,
    keySaved,
    appInfo,
    checkingUpdate,
    updateResult,
    aboutFeedback,
    setAboutFeedback,
    envCopied,
    configJsonText,
    shortcutKeys,
    targetOptions,
    boundPluginShortcuts,
    pluginById,
    selectedAddPlugin,
    syncEnabled,
    activeMeta,
    autoSyncEnabled,
    autoSyncInterval,
    autoSyncIntervalText,
    handleThemeChange,
    handleMaterialChange,
    handleHideOnBlurChange,
    handleViewRetentionChange,
    handleAutoUpdatePluginsChange,
    handlePinyinChange,
    handleFrecencyChange,
    handleAppsFirstChange,
    handleClipboardAutoFillChange,
    handleRegexMatchChange,
    handleRescan,
    handlePickLocalApp,
    handleDeleteCustomApp,
    handleSaveRegexRule,
    handleToggleRegexRule,
    handleDeleteRegexRule,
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
    handleToggleAutostart,
    handleOpenDataDir,
    handleOpenExternalUrl,
    handleCheckUpdate,
    handleCopyEnvInfo,
    handleCopyConfig,
    handleUnbindPluginShortcut,
    handleResetHotkey,
  };
}
