import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ChevronLeft,
  ChevronRight,
  Compass,
  Package,
  X,
} from "lucide-react";
import { resolveFluentIconKind } from "./FluentIcons";
import type { LukitConfig } from "../types/config";
import { startHotkeyRecordingSession } from "../utils/shortcuts";
import type {
  InstalledPluginFeatureSummary,
  InstalledPluginSummary,
  PluginInstallProgress,
  PluginSettingsPayload,
  StoreCatalogResponse,
  StorePluginDetail,
  StorePluginView,
} from "../types/store";
import {
  BUILTIN_CATEGORIES,
  getCategoryLabel,
  inferCategory,
  isNewerVersion,
  isSafeImageUrl,
  parseIsoTimestamp,
  renderCategoryIcon,
  sortStorePlugins,
  type AutoUpdatedPluginInfo,
  type LocalImportResult,
  type PluginStoreViewProps,
  type StoreNavKey,
  type StoreSortMode,
  type UnifiedPluginModel,
} from "./plugin-store/helpers";
import { PluginDetailView } from "./plugin-store/PluginDetailView";
import { PluginListView } from "./plugin-store/PluginListView";

export const PluginStoreView: React.FC<PluginStoreViewProps> = ({
  filterQuery,
  onOpenPlugin,
  onOpenPluginSettings,
  onConfigUpdated,
}) => {
  const [activeNav, setActiveNav] = useState<StoreNavKey>("all");
  const [sortMode, setSortMode] = useState<StoreSortMode>("recommended");
  const [selectedPluginId, setSelectedPluginId] = useState<string | null>(null);
  const [confirmUninstallId, setConfirmUninstallId] = useState<string | null>(
    null
  );
  const [confirmDisableId, setConfirmDisableId] = useState<string | null>(null);
  const [importingLocal, setImportingLocal] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [carouselIndex, setCarouselIndex] = useState<number>(0);
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [failedScreenshots, setFailedScreenshots] = useState<Record<string, boolean>>({});

  const [catalog, setCatalog] = useState<StoreCatalogResponse>({
    plugins: [],
    featured: [],
    errors: [],
  });
  const [installed, setInstalled] = useState<InstalledPluginSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [installingIds, setInstallingIds] = useState<Record<string, boolean>>({});
  const [installProgress, setInstallProgress] = useState<
    Record<string, PluginInstallProgress>
  >({});
  const [updatingAll, setUpdatingAll] = useState(false);
  const [updateAllProgress, setUpdateAllProgress] = useState<{
    done: number;
    total: number;
  } | null>(null);
  const [detailCache, setDetailCache] = useState<
    Record<string, StorePluginDetail>
  >({});
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [uninstallingId, setUninstallingId] = useState<string | null>(null);
  const [settingsSaved, setSettingsSaved] = useState(false);
  const [shortcutSavedPageId, setShortcutSavedPageId] = useState<string | null>(null);

  useEffect(() => {
    if (!settingsSaved) return;
    const timer = window.setTimeout(() => setSettingsSaved(false), 2000);
    return () => window.clearTimeout(timer);
  }, [settingsSaved]);

  useEffect(() => {
    if (!shortcutSavedPageId) return;
    const timer = window.setTimeout(() => setShortcutSavedPageId(null), 2000);
    return () => window.clearTimeout(timer);
  }, [shortcutSavedPageId]);
  const [pluginSettings, setPluginSettings] =
    useState<PluginSettingsPayload | null>(null);
  const [settingsDraft, setSettingsDraft] = useState<Record<string, unknown>>(
    {}
  );
  const [savingSettings, setSavingSettings] = useState(false);
  const [recordingShortcutTarget, setRecordingShortcutTarget] = useState<{
    pluginId: string;
    featureCode?: string | null;
    openMode?: "main" | "window" | null;
    label: string;
  } | null>(null);
  const [savingShortcut, setSavingShortcut] = useState(false);

  const loadAll = useCallback(async (forceRefresh = false) => {
    setLoading(true);
    try {
      const [instList, cat] = await Promise.all([
        invoke<InstalledPluginSummary[]>("list_installed_plugins"),
        invoke<StoreCatalogResponse>("fetch_store_plugins", { forceRefresh }),
      ]);
      setInstalled(instList);
      setCatalog(cat);
    } catch (err) {
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadAll();
  }, [loadAll]);

  useEffect(() => {
    let active = true;
    const unlistenCatalog = listen("lukit://store-catalog-updated", async () => {
      try {
        const cat = await invoke<StoreCatalogResponse>("fetch_store_plugins", {
          forceRefresh: false,
        });
        if (active) {
          setCatalog(cat);
        }
      } catch {
        // 静默忽略后台 SWR 刷新失败
      }
    });
    const unlistenProgress = listen<PluginInstallProgress>(
      "lukit://plugin-install-progress",
      (event) => {
        if (!active || !event.payload?.pluginId) return;
        setInstallProgress((prev) => ({
          ...prev,
          [event.payload.pluginId]: event.payload,
        }));
      }
    );
    const unlistenAutoUpdated = listen<AutoUpdatedPluginInfo[]>(
      "lukit://plugins-auto-updated",
      async (event) => {
        if (!active) return;
        try {
          const instList = await invoke<InstalledPluginSummary[]>(
            "list_installed_plugins"
          );
          if (!active) return;
          setInstalled(instList);
          const items = event.payload ?? [];
          if (items.length > 0) {
          }
        } catch {
          // 静默忽略后台刷新失败
        }
      }
    );
    const unlistenLocalPlugins = listen("lukit://local-plugins-changed", async () => {
      if (!active) return;
      try {
        const instList = await invoke<InstalledPluginSummary[]>(
          "list_installed_plugins"
        );
        if (active) {
          setInstalled(instList);
        }
      } catch {
        // 静默忽略本地开发热重载刷新失败
      }
    });
    return () => {
      active = false;
      unlistenCatalog.then((fn) => fn()).catch(() => {});
      unlistenProgress.then((fn) => fn()).catch(() => {});
      unlistenAutoUpdated.then((fn) => fn()).catch(() => {});
      unlistenLocalPlugins.then((fn) => fn()).catch(() => {});
    };
  }, []);

  // 合并远端商店与本地已安装插件的完整视图模型
  const installedMap = useMemo(() => {
    const map = new Map<string, InstalledPluginSummary>();
    for (const item of installed) {
      map.set(item.id, item);
    }
    return map;
  }, [installed]);

  const discoverModels = useMemo<UnifiedPluginModel[]>(() => {
    return catalog.plugins.map((p) => {
      const local = installedMap.get(p.id);
      const cmds = p.cmds && p.cmds.length > 0 ? p.cmds : local?.cmds ?? [];
      const regexCmds =
        p.regexCmds && p.regexCmds.length > 0
          ? p.regexCmds
          : local?.regexCmds ?? [];
      const installedVersion = local?.version ?? null;
      const latestVersion = p.version || null;
      const isInstalled = Boolean(local) || p.installed;
      const hasUpdate = Boolean(
        isInstalled &&
          installedVersion &&
          latestVersion &&
          isNewerVersion(latestVersion, installedVersion)
      );
      return {
        id: p.id,
        name: p.name,
        version: p.version,
        installedVersion,
        latestVersion,
        hasUpdate,
        description: p.description || "Lukit 扩展插件",
        detailDescription:
          p.detailDescription ||
          local?.detailDescription ||
          p.description ||
          "暂无详细介绍",
        detailPath: p.detailPath ?? null,
        detailUrl: p.detailUrl ?? null,
        iconUrl:
          (isSafeImageUrl(p.iconUrl) ? p.iconUrl : null) ??
          (isSafeImageUrl(local?.iconUrl) ? local?.iconUrl ?? null : null),
        downloads:
          typeof p.downloads === "number" && Number.isFinite(p.downloads)
            ? p.downloads
            : null,
        listedAt: p.listedAt ?? null,
        publishedAt: p.publishedAt ?? null,
        listedTimestamp:
          parseIsoTimestamp(p.listedAt) ?? parseIsoTimestamp(p.publishedAt),
        screenshots: (
          p.screenshots && p.screenshots.length > 0
            ? p.screenshots
            : local?.screenshots ?? []
        ).filter((u) => isSafeImageUrl(u)),
        screenshotThumbs: (p.screenshotThumbs ?? []).filter((u) =>
          isSafeImageUrl(u)
        ),
        highlights:
          p.highlights && p.highlights.length > 0
            ? p.highlights
            : local?.highlights ?? [],
        homepage: p.homepage ?? null,
        author: p.author || "community",
        category: inferCategory(p.category, p.id, p.name, p.description, cmds),
        size: p.size || "轻量化包",
        cmds,
        regexCmds,
        permissions: p.permissions,
        sourceName: p.sourceName,
        downloadUrl: p.downloadUrl,
        sha256: p.sha256,
        installed: Boolean(local) || p.installed,
        enabled: local ? local.enabled : p.enabled,
        defaultFeatureCode: local?.defaultFeatureCode || "default",
        settingsSchema: local?.settingsSchema ?? [],
        hasSidecar: Boolean(local?.hasSidecar),
        windowMode: local?.windowMode ?? null,
        suggestedShortcut: local?.suggestedShortcut ?? null,
        settingsEntry: local?.settingsEntry ?? null,
        boundShortcut: local?.boundShortcut ?? null,
        features:
          local?.features && local.features.length > 0
            ? local.features
            : (p.features ?? []).map((f, idx) => ({
                ...f,
                isMain: f.isMain ?? idx === 0,
                matchPluginName: f.matchPluginName ?? idx === 0,
                cmds: f.cmds ?? [],
                regexCmds: f.regexCmds ?? [],
                over: f.over ?? [],
                fileCmds: f.fileCmds ?? [],
                imageCmd: Boolean(f.imageCmd),
              })),
        pages: local?.pages ?? [],
        remoteEntry: p,
      };
    });
  }, [catalog.plugins, installedMap]);

  const sortedDiscoverModels = useMemo<UnifiedPluginModel[]>(() => {
    return sortStorePlugins(discoverModels, sortMode);
  }, [discoverModels, sortMode]);

  const installedModels = useMemo<UnifiedPluginModel[]>(() => {
    const remoteById = new Map<string, StorePluginView>();
    for (const r of catalog.plugins) {
      remoteById.set(r.id, r);
    }
    return installed.map((item) => {
      const remote = remoteById.get(item.id) ?? null;
      const cmds =
        item.cmds && item.cmds.length > 0 ? item.cmds : remote?.cmds ?? [];
      const regexCmds =
        item.regexCmds && item.regexCmds.length > 0
          ? item.regexCmds
          : remote?.regexCmds ?? [];
      const installedVersion = item.version;
      const latestVersion = remote?.version ?? null;
      const hasUpdate = Boolean(
        latestVersion && isNewerVersion(latestVersion, installedVersion)
      );
      return {
        id: item.id,
        name: item.name,
        version: item.version,
        installedVersion,
        latestVersion,
        hasUpdate,
        description: item.description || item.id,
        detailDescription:
          item.detailDescription ||
          remote?.detailDescription ||
          item.description ||
          "本地已安装插件",
        detailPath: remote?.detailPath ?? null,
        detailUrl: remote?.detailUrl ?? null,
        iconUrl:
          (isSafeImageUrl(item.iconUrl) ? item.iconUrl : null) ??
          (isSafeImageUrl(remote?.iconUrl) ? remote?.iconUrl ?? null : null),
        downloads:
          typeof remote?.downloads === "number" &&
          Number.isFinite(remote.downloads)
            ? remote.downloads
            : null,
        listedAt: remote?.listedAt ?? null,
        publishedAt: remote?.publishedAt ?? null,
        listedTimestamp:
          parseIsoTimestamp(remote?.listedAt) ??
          parseIsoTimestamp(remote?.publishedAt),
        screenshots: (
          item.screenshots && item.screenshots.length > 0
            ? item.screenshots
            : remote?.screenshots ?? []
        ).filter((u) => isSafeImageUrl(u)),
        screenshotThumbs: (remote?.screenshotThumbs ?? []).filter((u) =>
          isSafeImageUrl(u)
        ),
        highlights:
          item.highlights && item.highlights.length > 0
            ? item.highlights
            : remote?.highlights ?? [],
        homepage: remote?.homepage ?? null,
        author: item.author || remote?.author || "taolito",
        category: inferCategory(
          remote?.category,
          item.id,
          item.name,
          item.description,
          cmds
        ),
        size: remote?.size || "本地插件",
        cmds,
        regexCmds,
        permissions: item.permissions,
        sourceName: remote?.sourceName || "本地内置 / 已安装",
        downloadUrl: remote?.downloadUrl || "",
        sha256: remote?.sha256 || "",
        installed: true,
        enabled: item.enabled,
        defaultFeatureCode: item.defaultFeatureCode || "default",
        settingsSchema: item.settingsSchema ?? [],
        hasSidecar: Boolean(item.hasSidecar),
        windowMode: item.windowMode ?? null,
        suggestedShortcut: item.suggestedShortcut ?? null,
        settingsEntry: item.settingsEntry ?? null,
        boundShortcut: item.boundShortcut ?? null,
        features: item.features ?? [],
        pages: item.pages ?? [],
        remoteEntry: remote,
      };
    })
      .map((plugin, index) => ({ plugin, index }))
      .sort((a, b) => {
        const da = a.plugin.downloads ?? -1;
        const db = b.plugin.downloads ?? -1;
        if (db !== da) return db - da;
        return a.index - b.index;
      })
      .map((item) => item.plugin);
  }, [installed, catalog.plugins]);

  // 动态汇总分类：内置 3 分类 + 远端 store.json 中出现的其他扩展分类
  const categories = useMemo(() => {
    const list = [...BUILTIN_CATEGORIES];
    const known = new Set(list.map((c) => c.id));
    for (const p of discoverModels) {
      if (!known.has(p.category)) {
        known.add(p.category);
        list.push({ id: p.category, label: getCategoryLabel(p.category) });
      }
    }
    return list;
  }, [discoverModels]);

  const keyword = filterQuery.trim().toLowerCase();

  const matchesKeyword = useCallback(
    (p: UnifiedPluginModel) => {
      if (!keyword) return true;
      return (
        p.name.toLowerCase().includes(keyword) ||
        p.description.toLowerCase().includes(keyword) ||
        p.detailDescription.toLowerCase().includes(keyword) ||
        p.author.toLowerCase().includes(keyword) ||
        p.id.toLowerCase().includes(keyword) ||
        p.cmds.some((c) => c.toLowerCase().includes(keyword)) ||
        p.regexCmds.some((r) => r.toLowerCase().includes(keyword))
      );
    },
    [keyword]
  );

  const visibleList = useMemo(() => {
    if (activeNav === "installed") {
      return installedModels.filter(matchesKeyword);
    }
    if (activeNav === "all") {
      return sortedDiscoverModels.filter(matchesKeyword);
    }
    return sortedDiscoverModels.filter(
      (p) => p.category === activeNav && matchesKeyword(p)
    );
  }, [activeNav, sortedDiscoverModels, installedModels, matchesKeyword]);

  // 精选推荐完全由插件商店远端单独配置（顶层 featured ID 列表按配置顺序优先，辅以单条目 featured: true），不随排序或下载量自动评选
  const featuredPlugins = useMemo(() => {
    if (activeNav !== "all" || keyword || discoverModels.length === 0) {
      return [];
    }
    const byId = new Map<string, UnifiedPluginModel>();
    for (const model of discoverModels) {
      byId.set(model.id, model);
    }
    const picked: UnifiedPluginModel[] = [];
    const seen = new Set<string>();
    for (const rawId of catalog.featured ?? []) {
      const id = rawId.trim();
      if (!id || seen.has(id)) continue;
      const match = byId.get(id);
      if (match) {
        seen.add(id);
        picked.push(match);
      }
    }
    for (const model of discoverModels) {
      if (model.remoteEntry?.featured && !seen.has(model.id)) {
        seen.add(model.id);
        picked.push(model);
      }
    }
    return picked;
  }, [activeNav, keyword, discoverModels, catalog.featured]);

  const selectedPlugin = useMemo<UnifiedPluginModel | null>(() => {
    if (!selectedPluginId) return null;
    return (
      discoverModels.find((p) => p.id === selectedPluginId) ??
      installedModels.find((p) => p.id === selectedPluginId) ??
      null
    );
  }, [selectedPluginId, discoverModels, installedModels]);

  const selectedDetailVersion =
    selectedPlugin?.latestVersion ?? selectedPlugin?.version ?? null;
  const selectedDetailKey =
    selectedPlugin && selectedDetailVersion
      ? `${selectedPlugin.id}@${selectedDetailVersion}`
      : null;
  const selectedDetail = selectedDetailKey
    ? detailCache[selectedDetailKey] ?? null
    : null;

  useEffect(() => {
    if (!selectedPlugin || !selectedDetailKey || !selectedDetailVersion) {
      setLoadingDetail(false);
      return;
    }
    if (!selectedPlugin.detailPath && !selectedPlugin.detailUrl) {
      setLoadingDetail(false);
      return;
    }
    if (detailCache[selectedDetailKey]) {
      setLoadingDetail(false);
      return;
    }
    let active = true;
    setLoadingDetail(true);
    invoke<StorePluginDetail>("fetch_store_plugin_detail", {
      pluginId: selectedPlugin.id,
      version: selectedDetailVersion,
      detailPath: selectedPlugin.detailPath,
      detailUrl: selectedPlugin.detailUrl,
    })
      .then((detail) => {
        if (!active) return;
        setDetailCache((prev) => ({ ...prev, [selectedDetailKey]: detail }));
      })
      .catch(() => {
        // 降级保留精简清单字段
      })
      .finally(() => {
        if (active) setLoadingDetail(false);
      });
    return () => {
      active = false;
    };
  }, [
    selectedPlugin?.id,
    selectedPlugin?.version,
    selectedPlugin?.detailPath,
    selectedPlugin?.detailUrl,
    selectedDetailKey,
    detailCache,
  ]);

  const effectiveDetailDescription = useMemo(() => {
    if (!selectedPlugin) return "";
    return (
      selectedDetail?.detailDescription?.trim() ||
      selectedPlugin.detailDescription
    );
  }, [selectedPlugin, selectedDetail]);

  const effectiveHighlights = useMemo(() => {
    if (!selectedPlugin) return [];
    if (selectedDetail && selectedDetail.highlights.length > 0) {
      return selectedDetail.highlights;
    }
    return selectedPlugin.highlights;
  }, [selectedPlugin, selectedDetail]);

  const effectiveFeatures = useMemo<InstalledPluginFeatureSummary[]>(() => {
    if (!selectedPlugin) return [];
    if (selectedPlugin.features.length > 0) {
      return selectedPlugin.features;
    }
    if (selectedDetail?.features && selectedDetail.features.length > 0) {
      return selectedDetail.features.map((f, idx) => ({
        ...f,
        isMain: f.isMain ?? idx === 0,
        matchPluginName: f.matchPluginName ?? idx === 0,
        cmds: f.cmds ?? [],
        regexCmds: f.regexCmds ?? [],
        over: f.over ?? [],
        fileCmds: f.fileCmds ?? [],
        imageCmd: Boolean(f.imageCmd),
      }));
    }
    return [];
  }, [selectedPlugin, selectedDetail]);

  const validScreenshotPairs = useMemo(() => {
    if (!selectedPlugin) return [] as Array<{ full: string; thumb: string }>;
    const fullList = (
      selectedDetail && selectedDetail.screenshots.length > 0
        ? selectedDetail.screenshots
        : selectedPlugin.screenshots
    ).filter((u) => isSafeImageUrl(u));
    const thumbList = (
      selectedDetail && selectedDetail.screenshotThumbs.length > 0
        ? selectedDetail.screenshotThumbs
        : selectedPlugin.screenshotThumbs
    ).filter((u) => isSafeImageUrl(u));
    const pairs: Array<{ full: string; thumb: string }> = [];
    for (let i = 0; i < fullList.length; i += 1) {
      const full = fullList[i];
      if (failedScreenshots[full]) continue;
      const rawThumb = thumbList[i];
      const thumb =
        rawThumb && !failedScreenshots[rawThumb] ? rawThumb : full;
      pairs.push({ full, thumb });
    }
    return pairs;
  }, [selectedPlugin, selectedDetail, failedScreenshots]);

  const validScreenshots = useMemo(
    () => validScreenshotPairs.map((item) => item.full),
    [validScreenshotPairs]
  );

  useEffect(() => {
    setCarouselIndex(0);
    setLightboxIndex(null);
  }, [selectedPluginId]);

  const activeCarouselIndex =
    validScreenshotPairs.length > 0
      ? Math.min(carouselIndex, validScreenshotPairs.length - 1)
      : 0;

  useEffect(() => {
    if (lightboxIndex === null || validScreenshots.length === 0) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setLightboxIndex(null);
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        e.stopPropagation();
        setLightboxIndex((prev) =>
          prev === null
            ? null
            : (prev - 1 + validScreenshots.length) % validScreenshots.length
        );
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        e.stopPropagation();
        setLightboxIndex((prev) =>
          prev === null ? null : (prev + 1) % validScreenshots.length
        );
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [lightboxIndex, validScreenshots.length]);

  useEffect(() => {
    if (
      !selectedPlugin ||
      !selectedPlugin.installed ||
      selectedPlugin.settingsSchema.length === 0
    ) {
      setPluginSettings(null);
      setSettingsDraft({});
      return;
    }
    let active = true;
    invoke<PluginSettingsPayload>("get_plugin_settings", {
      pluginId: selectedPlugin.id,
    })
      .then((res) => {
        if (!active) return;
        setPluginSettings(res);
        setSettingsDraft(res.values || {});
      })
      .catch(() => {
        if (!active) return;
        setPluginSettings(null);
      });
    return () => {
      active = false;
    };
  }, [selectedPlugin]);

  const handleSavePluginSettings = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedPlugin || savingSettings) return;
    setSavingSettings(true);
    try {
      const updated = await invoke<PluginSettingsPayload>(
        "save_plugin_settings",
        {
          pluginId: selectedPlugin.id,
          values: settingsDraft,
        }
      );
      setPluginSettings(updated);
      setSettingsDraft(updated.values || {});
      setSettingsSaved(true);
    } catch (err) {
    } finally {
      setSavingSettings(false);
    }
  };


  const handleBindPluginShortcut = useCallback(
    async (
      pluginId: string,
      _displayLabel: string,
      hotkey: string | null,
      featureCode?: string | null,
      openMode?: "main" | "window" | null
    ) => {
      if (savingShortcut) return;
      setSavingShortcut(true);
      try {
        const cleanFeature = featureCode?.trim() || null;
        const cleanMode = openMode ?? null;
        const updatedCfg = await invoke<LukitConfig>("set_plugin_shortcut", {
          pluginId,
          featureCode: cleanFeature,
          openMode: cleanMode,
          hotkey,
        });
        onConfigUpdated?.(updatedCfg);
        const refreshed = await invoke<InstalledPluginSummary[]>(
          "list_installed_plugins"
        );
        setInstalled(refreshed);
        setShortcutSavedPageId(cleanFeature || "main");
      } catch (err) {
      } finally {
        setSavingShortcut(false);
        setRecordingShortcutTarget(null);
      }
    },
    [onConfigUpdated, savingShortcut]
  );

  useEffect(() => {
    if (!recordingShortcutTarget) {
      delete document.body.dataset.recordingHotkey;
      return;
    }
    document.body.dataset.recordingHotkey = "true";
    const target = recordingShortcutTarget;

    const stop = startHotkeyRecordingSession({
      onCancel: () => {
        setRecordingShortcutTarget(null);
      },
      onCapture: (combo) => {
        handleBindPluginShortcut(
          target.pluginId,
          target.label,
          combo,
          target.featureCode,
          target.openMode ?? null
        );
      },
    });

    return () => {
      stop();
      delete document.body.dataset.recordingHotkey;
    };
  }, [recordingShortcutTarget, handleBindPluginShortcut]);

  const handleSelectNav = (nav: StoreNavKey) => {
    setActiveNav(nav);
    setSelectedPluginId(null);
    setConfirmUninstallId(null);
    setConfirmDisableId(null);
    setRecordingShortcutTarget(null);
  };

  const updatablePlugins = useMemo(
    () => discoverModels.filter((p) => p.hasUpdate && Boolean(p.remoteEntry)),
    [discoverModels]
  );

  const installPluginPayload = (remote: StorePluginView) => ({
    id: remote.id,
    name: remote.name,
    version: remote.version,
    description: remote.description,
    author: remote.author,
    downloadUrl: remote.downloadUrl,
    sha256: remote.sha256,
    permissions: remote.permissions,
    category: remote.category ?? null,
    size: remote.size ?? null,
    cmds: remote.cmds ?? [],
    regexCmds: remote.regexCmds ?? [],
    detailDescription: remote.detailDescription ?? null,
    detailPath: remote.detailPath ?? null,
    detailUrl: remote.detailUrl ?? null,
    iconUrl: remote.iconUrl ?? null,
    downloads: remote.downloads ?? null,
    screenshots: remote.screenshots ?? [],
    screenshotThumbs: remote.screenshotThumbs ?? [],
    highlights: remote.highlights ?? [],
    homepage: remote.homepage ?? null,
  });

  const clearPluginInstallState = (pluginId: string) => {
    setInstallingIds((prev) => {
      if (!prev[pluginId]) return prev;
      const next = { ...prev };
      delete next[pluginId];
      return next;
    });
    setInstallProgress((prev) => {
      if (!(pluginId in prev)) return prev;
      const next = { ...prev };
      delete next[pluginId];
      return next;
    });
  };

  const handleInstall = async (
    plugin: UnifiedPluginModel,
    e?: React.MouseEvent
  ) => {
    e?.stopPropagation();
    if (!plugin.remoteEntry || installingIds[plugin.id]) return;
    setActionError(null);
    setInstallingIds((prev) => ({ ...prev, [plugin.id]: true }));
    try {
      await invoke<InstalledPluginSummary>("install_store_plugin", {
        plugin: installPluginPayload(plugin.remoteEntry),
      });
      await loadAll();
    } catch (err) {
      const msg = typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
      setActionError(`安装/更新「${plugin.name}」失败：${msg}`);
    } finally {
      clearPluginInstallState(plugin.id);
    }
  };

  const handleUpdateAll = async () => {
    if (updatingAll) return;
    const targets = updatablePlugins.filter(
      (p) => Boolean(p.remoteEntry) && !installingIds[p.id]
    );
    if (targets.length === 0) return;

    setUpdatingAll(true);
    setActionError(null);
    setUpdateAllProgress({ done: 0, total: targets.length });
    const failures: string[] = [];

    try {
      for (let i = 0; i < targets.length; i += 1) {
        const plugin = targets[i];
        if (!plugin.remoteEntry) continue;
        setInstallingIds((prev) => ({ ...prev, [plugin.id]: true }));
        try {
          await invoke<InstalledPluginSummary>("install_store_plugin", {
            plugin: installPluginPayload(plugin.remoteEntry),
          });
        } catch (err) {
          const msg =
            typeof err === "string"
              ? err
              : err instanceof Error
              ? err.message
              : String(err);
          failures.push(`${plugin.name}（${msg}）`);
        } finally {
          clearPluginInstallState(plugin.id);
          setUpdateAllProgress({ done: i + 1, total: targets.length });
        }
      }
      await loadAll();
      if (failures.length > 0) {
        setActionError(`部分插件更新失败：${failures.join("；")}`);
      }
    } finally {
      setUpdatingAll(false);
      setUpdateAllProgress(null);
    }
  };

  const formatInstallLabel = (pluginId: string, compact = false): string => {
    const prog = installProgress[pluginId];
    if (!prog) return compact ? "安装中..." : "校验安装中...";
    if (prog.phase === "downloading") {
      if (typeof prog.percent === "number") {
        return compact ? `${prog.percent}%` : `下载中 ${prog.percent}%`;
      }
      if (prog.downloaded > 0) {
        const kb = Math.max(1, Math.round(prog.downloaded / 1024));
        return compact ? `${kb}KB` : `下载中 ${kb} KB`;
      }
      return "下载中...";
    }
    if (prog.phase === "verifying") return "校验中...";
    return "安装中...";
  };

  const handleImportLocalPackage = async () => {
    if (importingLocal) return;
    setImportingLocal(true);
    setActionError(null);
    try {
      const res = await invoke<LocalImportResult>("import_local_plugin_package");
      if (res.canceled || !res.plugin) {
        return;
      }
      await loadAll();
      setActiveNav("installed");
      setSelectedPluginId(res.plugin.id);
      setConfirmUninstallId(null);
      setConfirmDisableId(null);
    } catch (err) {
      const msg = typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
      setActionError(`导入本地插件包失败：${msg}`);
    } finally {
      setImportingLocal(false);
    }
  };


  const handleToggleEnabled = async (plugin: UnifiedPluginModel) => {
    if (togglingId === plugin.id) return;
    setTogglingId(plugin.id);
    try {
      const nextEnabled = !plugin.enabled;
      const updated = await invoke<InstalledPluginSummary[]>(
        "toggle_plugin_enabled",
        { pluginId: plugin.id, enabled: nextEnabled }
      );
      setInstalled(updated);
      setConfirmDisableId(null);
    } catch (err) {
    } finally {
      setTogglingId(null);
    }
  };

  const handleConfirmUninstall = async (plugin: UnifiedPluginModel) => {
    if (uninstallingId === plugin.id) return;
    setUninstallingId(plugin.id);
    try {
      const updated = await invoke<InstalledPluginSummary[]>(
        "uninstall_plugin",
        { pluginId: plugin.id }
      );
      setInstalled(updated);
      setConfirmUninstallId(null);
      if (activeNav === "installed") {
        setSelectedPluginId(null);
      }
      await loadAll();
    } catch (err) {
    } finally {
      setUninstallingId(null);
    }
  };

  const resolvePluginIcon = (p: UnifiedPluginModel) =>
    resolveFluentIconKind(`plugin:${p.id}`, "plugin", "plugin");

  return (
    <div className="store-nav-layout">
      {/* 左侧 156px 分类导航栏 */}
      <aside className="store-sidebar" aria-label="插件商店导航">
        <div className="nav-group">
          <div className="nav-group-label">发现</div>
          <button
            type="button"
            className={`nav-item ${activeNav === "all" && !selectedPlugin ? "is-active" : activeNav === "all" ? "is-active" : ""}`}
            onClick={() => handleSelectNav("all")}
          >
            <Compass size={15} />
            <span>全部发现</span>
          </button>
          {categories.map((cat) => (
            <button
              key={cat.id}
              type="button"
              className={`nav-item ${activeNav === cat.id ? "is-active" : ""}`}
              onClick={() => handleSelectNav(cat.id)}
            >
              {renderCategoryIcon(cat.id)}
              <span>{cat.label}</span>
            </button>
          ))}
        </div>

        <div className="store-sidebar-divider" />

        <div className="nav-group">
          <div className="nav-group-label">管理</div>
          <button
            type="button"
            className={`nav-item ${activeNav === "installed" ? "is-active" : ""}`}
            onClick={() => handleSelectNav("installed")}
          >
            <Package size={15} />
            <span className="nav-item-grow">已安装</span>
            <span className="nav-count-badge">{installed.length}</span>
          </button>
        </div>
      </aside>

      {/* 右侧主内容区 */}
      <section className="store-main">
        {actionError && (
          <div
            role="alert"
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 10,
              margin: "0 0 12px 0",
              padding: "8px 12px",
              borderRadius: 8,
              background: "rgba(196, 43, 28, 0.12)",
              border: "1px solid rgba(196, 43, 28, 0.28)",
              color: "#c42b1c",
              fontSize: 12,
              lineHeight: 1.4,
            }}
          >
            <span>{actionError}</span>
            <button
              type="button"
              onClick={() => setActionError(null)}
              style={{
                border: "none",
                background: "transparent",
                color: "inherit",
                cursor: "pointer",
                fontWeight: 600,
                padding: "2px 6px",
              }}
              aria-label="关闭提示"
            >
              ×
            </button>
          </div>
        )}

        {/* 1. 插件详情页 */}
        {selectedPlugin ? (
          <PluginDetailView
            selectedPlugin={selectedPlugin}
            loadingDetail={loadingDetail}
            installingIds={installingIds}
            togglingId={togglingId}
            uninstallingId={uninstallingId}
            confirmUninstallId={confirmUninstallId}
            setConfirmUninstallId={setConfirmUninstallId}
            confirmDisableId={confirmDisableId}
            setConfirmDisableId={setConfirmDisableId}
            setSelectedPluginId={setSelectedPluginId}
            setCarouselIndex={setCarouselIndex}
            setLightboxIndex={setLightboxIndex}
            setFailedScreenshots={setFailedScreenshots}
            pluginSettings={pluginSettings}
            settingsDraft={settingsDraft}
            setSettingsDraft={setSettingsDraft}
            savingSettings={savingSettings}
            settingsSaved={settingsSaved}
            shortcutSavedPageId={shortcutSavedPageId}
            recordingShortcutTarget={recordingShortcutTarget}
            setRecordingShortcutTarget={setRecordingShortcutTarget}
            savingShortcut={savingShortcut}
            effectiveDetailDescription={effectiveDetailDescription}
            effectiveHighlights={effectiveHighlights}
            effectiveFeatures={effectiveFeatures}
            validScreenshotPairs={validScreenshotPairs}
            validScreenshots={validScreenshots}
            activeCarouselIndex={activeCarouselIndex}
            onOpenPlugin={onOpenPlugin}
            onOpenPluginSettings={onOpenPluginSettings}
            handleSavePluginSettings={handleSavePluginSettings}
            handleBindPluginShortcut={handleBindPluginShortcut}
            handleInstall={handleInstall}
            formatInstallLabel={formatInstallLabel}
            handleToggleEnabled={handleToggleEnabled}
            handleConfirmUninstall={handleConfirmUninstall}
            resolvePluginIcon={resolvePluginIcon}
          />
        ) : (
          <PluginListView
            activeNav={activeNav}
            sortMode={sortMode}
            setSortMode={setSortMode}
            keyword={keyword}
            catalog={catalog}
            loading={loading}
            importingLocal={importingLocal}
            installingIds={installingIds}
            updatableCount={updatablePlugins.length}
            updatingAll={updatingAll}
            updateAllProgress={updateAllProgress}
            visibleList={visibleList}
            featuredPlugins={featuredPlugins}
            setSelectedPluginId={setSelectedPluginId}
            setConfirmUninstallId={setConfirmUninstallId}
            loadAll={loadAll}
            handleInstall={handleInstall}
            handleUpdateAll={handleUpdateAll}
            formatInstallLabel={formatInstallLabel}
            handleImportLocalPackage={handleImportLocalPackage}
            resolvePluginIcon={resolvePluginIcon}
          />
        )}
      </section>

      {lightboxIndex !== null && validScreenshots[lightboxIndex] && (
        <div
          className="store-lightbox-overlay"
          role="dialog"
          aria-modal="true"
          onClick={() => setLightboxIndex(null)}
        >
          <div
            className="store-lightbox-content"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="store-lightbox-topbar">
              <span className="store-lightbox-counter">
                {selectedPlugin?.name} · {lightboxIndex + 1} / {validScreenshots.length}
              </span>
              <button
                type="button"
                className="store-lightbox-close"
                onClick={() => setLightboxIndex(null)}
                aria-label="关闭预览"
              >
                <X size={15} />
              </button>
            </div>
            <div className="store-lightbox-stage">
              {validScreenshots.length > 1 && (
                <button
                  type="button"
                  className="store-lightbox-nav is-prev"
                  onClick={() =>
                    setLightboxIndex(
                      (lightboxIndex - 1 + validScreenshots.length) %
                        validScreenshots.length
                    )
                  }
                  aria-label="上一张"
                >
                  <ChevronLeft size={18} />
                </button>
              )}
              <img
                src={validScreenshots[lightboxIndex]}
                alt={`${selectedPlugin?.name ?? "插件"} 预览图 ${lightboxIndex + 1}`}
                className="store-lightbox-img"
              />
              {validScreenshots.length > 1 && (
                <button
                  type="button"
                  className="store-lightbox-nav is-next"
                  onClick={() =>
                    setLightboxIndex((lightboxIndex + 1) % validScreenshots.length)
                  }
                  aria-label="下一张"
                >
                  <ChevronRight size={18} />
                </button>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
