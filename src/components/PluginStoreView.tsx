import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowLeft,
  Check,
  Code2,
  Compass,
  Download,
  ExternalLink,
  AppWindow,
  FolderUp,
  Globe,
  Keyboard,
  Package,
  Palette,
  Plus,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  Tag,
  Trash2,
  Wrench,
} from "lucide-react";
import { FluentIcon, resolveFluentIconKind } from "./FluentIcons";
import type { LukitConfig } from "../types/config";
import type {
  InstalledPluginFeatureSummary,
  InstalledPluginSummary,
  PluginWindowSpec,
  PluginSettingField,
  PluginSettingsPayload,
  StoreCatalogResponse,
  StorePluginView,
  StoreSource,
} from "../types/store";

type StoreNavKey = "all" | "installed" | "sources" | string;

interface UnifiedPluginModel {
  id: string;
  name: string;
  version: string;
  description: string;
  detailDescription: string;
  author: string;
  category: string;
  size: string;
  cmds: string[];
  regexCmds: string[];
  permissions: string[];
  sourceName: string;
  sourceUrl: string;
  downloadUrl: string;
  sha256: string;
  installed: boolean;
  enabled: boolean;
  defaultFeatureCode: string;
  settingsSchema: PluginSettingField[];
  hasSidecar: boolean;
  windowMode: PluginWindowSpec | null;
  suggestedShortcut: string | null;
  boundShortcut: string | null;
  features: InstalledPluginFeatureSummary[];
  remoteEntry: StorePluginView | null;
}

interface LocalImportResult {
  canceled: boolean;
  upgraded: boolean;
  plugin: InstalledPluginSummary | null;
}

interface PluginStoreViewProps {
  filterQuery: string;
  onOpenPlugin: (pluginId: string, featureCode?: string) => void;
  onConfigUpdated?: (next: LukitConfig) => void;
}

const BUILTIN_CATEGORIES: Array<{
  id: string;
  label: string;
}> = [
  { id: "dev", label: "开发效率" },
  { id: "productivity", label: "效率工具" },
  { id: "design", label: "视觉设计" },
];

const CATEGORY_LABELS: Record<string, string> = {
  dev: "开发效率",
  productivity: "效率工具",
  design: "视觉设计",
};

const PERMISSION_DESCRIPTIONS: Record<
  string,
  { title: string; desc: string }
> = {
  "clipboard.read": {
    title: "读取剪贴板",
    desc: "读取当前系统剪贴板中的文本内容",
  },
  "clipboard.write": {
    title: "写入剪贴板",
    desc: "将处理结果或文本一键复制到系统剪贴板",
  },
  "clipboard.readImage": {
    title: "读取剪贴板图片",
    desc: "获取当前系统剪贴板中的 PNG 图片数据",
  },
  "clipboard.writeImage": {
    title: "写入剪贴板图片",
    desc: "将生成的二维码或处理后的图片复制到系统剪贴板",
  },
  "dialog.openFile": {
    title: "打开文件对话框",
    desc: "弹出系统文件选择器并读取用户显式选中的文件",
  },
  "dialog.saveFile": {
    title: "保存文件对话框",
    desc: "弹出系统保存对话框并将数据安全写入用户选定路径",
  },
  "shell.openExternal": {
    title: "打开外部链接",
    desc: "使用默认浏览器或应用打开 http/https/mailto 链接",
  },
  "shell.revealInExplorer": {
    title: "定位本地文件",
    desc: "在系统文件管理器中打开并高亮指定文件",
  },
  "window.create": {
    title: "打开独立插件窗口",
    desc: "创建底部横条（bottom-dock）或悬浮工具窗（floating）等独立窗口（最多 2 个）",
  },
  "window.overlay": {
    title: "全屏透明覆盖层",
    desc: "创建覆盖当前显示器的无边框透明置顶遮罩（用于截图选区、屏幕取色等，Esc 强制退出）",
  },
  "window.hideAndPaste": {
    title: "隐藏并自动粘贴",
    desc: "隐藏主窗口或独立插件窗口并向此前焦点应用模拟发送粘贴快捷键",
  },
  "clipboardHistory.read": {
    title: "读取剪贴板历史",
    desc: "查询、搜索和读取宿主后台记录的剪贴板历史文本与图片",
  },
  "clipboardHistory.write": {
    title: "管理剪贴板历史",
    desc: "置顶、删除或清空本地剪贴板历史条目",
  },
  "storage.read": {
    title: "读取私有二进制存储",
    desc: "读取插件沙箱 blobs 目录下的本地图片或二进制缓存",
  },
  "storage.write": {
    title: "写入私有二进制存储",
    desc: "在插件沙箱 blobs 目录下保存或清理本地二进制缓存（限 50 MB）",
  },
  "screen.capture": {
    title: "屏幕截图",
    desc: "截取当前屏幕或指定区域图像用于扫码、识别或标注",
  },
  "secrets.use": {
    title: "使用托管凭证占位符",
    desc: "在 http.fetch 中使用 {{secret:key}} 占位符，由宿主自动注入且不暴露明文",
  },
  "secrets.manage": {
    title: "请求宿主录入/删除凭证",
    desc: "唤起宿主原生加密录入框保存凭证至本地保险库",
  },
  "secrets.read": {
    title: "读取托管凭证明文（高权限）",
    desc: "允许该插件直接读取其名下在宿主保险库中托管的明文凭证",
  },
  "sidecar.exec": {
    title: "运行原生 Sidecar 扩展",
    desc: "通过受控 JSON-RPC 2.0 协议调用插件自带的 bin/ 本地可执行程序",
  },
  "fs.read": {
    title: "读取私有数据",
    desc: "读取该插件沙箱目录内的本地 data.json 配置",
  },
  "fs.write": {
    title: "写入私有数据",
    desc: "保存该插件沙箱目录内的本地 data.json 配置",
  },
  "sync.read": {
    title: "读取云同步配置",
    desc: "读取参与 WebDAV 跨设备同步的插件配置",
  },
  "sync.write": {
    title: "写入云同步配置",
    desc: "写入受容量上限约束的 WebDAV 可同步配置",
  },
  crypto: {
    title: "隐私字段加解密",
    desc: "通过宿主 AES-256-GCM 统一入口自动加解密敏感信息",
  },
  "shell.exec": {
    title: "执行系统命令",
    desc: "在受控权限网关下调用指定的本机命令行程序",
  },
};

function inferCategory(
  rawCategory: string | undefined,
  id: string,
  name: string,
  desc: string,
  cmds: string[]
): string {
  const trimmed = rawCategory?.trim().toLowerCase();
  if (trimmed) return trimmed;
  const hay = `${id} ${name} ${desc} ${cmds.join(" ")}`.toLowerCase();
  if (
    hay.includes("json") ||
    hay.includes("code") ||
    hay.includes("dev") ||
    hay.includes("regex") ||
    hay.includes("api") ||
    hay.includes("git") ||
    hay.includes("base64") ||
    hay.includes("uuid") ||
    hay.includes("hash")
  ) {
    return "dev";
  }
  if (
    hay.includes("color") ||
    hay.includes("design") ||
    hay.includes("svg") ||
    hay.includes("icon") ||
    hay.includes("image") ||
    hay.includes("取色") ||
    hay.includes("设计")
  ) {
    return "design";
  }
  return "productivity";
}

function getCategoryLabel(cat: string): string {
  return CATEGORY_LABELS[cat] || cat;
}

function renderCategoryIcon(cat: string) {
  if (cat === "dev") return <Code2 size={15} />;
  if (cat === "productivity") return <Wrench size={15} />;
  if (cat === "design") return <Palette size={15} />;
  return <Tag size={15} />;
}

function isDefaultSource(source: StoreSource): boolean {
  return (
    source.id === "lukit-official" ||
    source.url.includes("taolito/lukit-store")
  );
}

function formatShaPreview(sha: string): string {
  if (!sha) return "本地内置插件";
  if (sha.length <= 20) return sha;
  return `${sha.slice(0, 12)}…${sha.slice(-8)}`;
}


function formatWindowModeLabel(spec: PluginWindowSpec | null): string {
  if (!spec) return "主搜索框停靠模式";
  if (spec.mode === "fullscreen-overlay") return "全屏透明遮罩 (fullscreen-overlay)";
  if (spec.mode === "bottom-dock") return "底部横条停靠 (bottom-dock)";
  return "独立悬浮窗口 (floating)";
}

function formatKeyEventToHotkey(e: KeyboardEvent): string | null {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");

  const code = e.code;
  if (
    code === "ControlLeft" ||
    code === "ControlRight" ||
    code === "AltLeft" ||
    code === "AltRight" ||
    code === "ShiftLeft" ||
    code === "ShiftRight" ||
    code === "MetaLeft" ||
    code === "MetaRight"
  ) {
    return null;
  }

  let keyPart: string | null = null;
  if (code.startsWith("Key") && code.length === 4) {
    keyPart = code.slice(3).toUpperCase();
  } else if (code.startsWith("Digit") && code.length === 6) {
    keyPart = code.slice(5);
  } else if (/^F([1-9]|1[0-2])$/.test(code)) {
    keyPart = code;
  } else if (code === "Space") {
    keyPart = "Space";
  } else if (code === "Tab" || code === "Enter" || code === "Backspace") {
    keyPart = code;
  } else if (code === "Backquote") {
    keyPart = "`";
  } else if (code === "Minus") {
    keyPart = "-";
  } else if (code === "Equal") {
    keyPart = "=";
  } else if (code === "BracketLeft") {
    keyPart = "[";
  } else if (code === "BracketRight") {
    keyPart = "]";
  } else if (code === "Semicolon") {
    keyPart = ";";
  } else if (code === "Quote") {
    keyPart = "'";
  } else if (code === "Comma") {
    keyPart = ",";
  } else if (code === "Period") {
    keyPart = ".";
  } else if (code === "Slash") {
    keyPart = "/";
  }

  if (!keyPart) return null;
  // 非 F1-F12 功能键要求至少带一个修饰键，避免劫持正常打字
  if (mods.length === 0 && !/^F([1-9]|1[0-2])$/.test(keyPart)) {
    return null;
  }
  return [...mods, keyPart].join("+");
}

export const PluginStoreView: React.FC<PluginStoreViewProps> = ({
  filterQuery,
  onOpenPlugin,
  onConfigUpdated,
}) => {
  const [activeNav, setActiveNav] = useState<StoreNavKey>("all");
  const [selectedPluginId, setSelectedPluginId] = useState<string | null>(null);
  const [confirmUninstallId, setConfirmUninstallId] = useState<string | null>(
    null
  );
  const [confirmDisableId, setConfirmDisableId] = useState<string | null>(null);
  const [confirmDisableSourceId, setConfirmDisableSourceId] = useState<
    string | null
  >(null);
  const [confirmRemoveSourceId, setConfirmRemoveSourceId] = useState<
    string | null
  >(null);
  const [importingLocal, setImportingLocal] = useState(false);

  const [catalog, setCatalog] = useState<StoreCatalogResponse>({
    plugins: [],
    errors: [],
  });
  const [installed, setInstalled] = useState<InstalledPluginSummary[]>([]);
  const [sources, setSources] = useState<StoreSource[]>([]);
  const [loading, setLoading] = useState(false);
  const [installingId, setInstallingId] = useState<string | null>(null);
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [uninstallingId, setUninstallingId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [newSourceName, setNewSourceName] = useState("");
  const [newSourceUrl, setNewSourceUrl] = useState("");
  const [pluginSettings, setPluginSettings] =
    useState<PluginSettingsPayload | null>(null);
  const [settingsDraft, setSettingsDraft] = useState<Record<string, unknown>>(
    {}
  );
  const [savingSettings, setSavingSettings] = useState(false);
  const [recordingShortcutTarget, setRecordingShortcutTarget] = useState<{
    pluginId: string;
    featureCode?: string | null;
    label: string;
  } | null>(null);
  const [savingShortcut, setSavingShortcut] = useState(false);

  const loadAll = useCallback(async (forceRefresh = false) => {
    setLoading(true);
    try {
      const [srcList, instList, cat] = await Promise.all([
        invoke<StoreSource[]>("get_stores"),
        invoke<InstalledPluginSummary[]>("list_installed_plugins"),
        invoke<StoreCatalogResponse>("fetch_store_plugins", { forceRefresh }),
      ]);
      setSources(srcList);
      setInstalled(instList);
      setCatalog(cat);
    } catch (err) {
      setNotice(`加载插件商店失败：${String(err)}`);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadAll();
  }, [loadAll]);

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
      return {
        id: p.id,
        name: p.name,
        version: p.version,
        description: p.description || "Lukit 扩展插件",
        detailDescription:
          p.detailDescription || p.description || "暂无详细介绍",
        author: p.author || "community",
        category: inferCategory(p.category, p.id, p.name, p.description, cmds),
        size: p.size || "轻量化包",
        cmds,
        regexCmds,
        permissions: p.permissions,
        sourceName: p.sourceName,
        sourceUrl: p.sourceUrl,
        downloadUrl: p.downloadUrl,
        sha256: p.sha256,
        installed: Boolean(local) || p.installed,
        enabled: local ? local.enabled : p.enabled,
        defaultFeatureCode: local?.defaultFeatureCode || "default",
        settingsSchema: local?.settingsSchema ?? [],
        hasSidecar: Boolean(local?.hasSidecar),
        windowMode: local?.windowMode ?? null,
        suggestedShortcut: local?.suggestedShortcut ?? null,
        boundShortcut: local?.boundShortcut ?? null,
        features: local?.features ?? [],
        remoteEntry: p,
      };
    });
  }, [catalog.plugins, installedMap]);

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
      return {
        id: item.id,
        name: item.name,
        version: item.version,
        description: item.description || item.id,
        detailDescription:
          remote?.detailDescription || item.description || "本地已安装插件",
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
        sourceUrl: remote?.sourceUrl || "",
        downloadUrl: remote?.downloadUrl || "",
        sha256: remote?.sha256 || "",
        installed: true,
        enabled: item.enabled,
        defaultFeatureCode: item.defaultFeatureCode || "default",
        settingsSchema: item.settingsSchema ?? [],
        hasSidecar: Boolean(item.hasSidecar),
        windowMode: item.windowMode ?? null,
        suggestedShortcut: item.suggestedShortcut ?? null,
        boundShortcut: item.boundShortcut ?? null,
        features: item.features ?? [],
        remoteEntry: remote,
      };
    });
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
      return discoverModels.filter(matchesKeyword);
    }
    return discoverModels.filter(
      (p) => p.category === activeNav && matchesKeyword(p)
    );
  }, [activeNav, discoverModels, installedModels, matchesKeyword]);

  const featuredPlugin = useMemo(() => {
    if (activeNav !== "all" || keyword || discoverModels.length === 0) {
      return null;
    }
    return discoverModels[0];
  }, [activeNav, keyword, discoverModels]);

  const selectedPlugin = useMemo<UnifiedPluginModel | null>(() => {
    if (!selectedPluginId) return null;
    return (
      discoverModels.find((p) => p.id === selectedPluginId) ??
      installedModels.find((p) => p.id === selectedPluginId) ??
      null
    );
  }, [selectedPluginId, discoverModels, installedModels]);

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
      setNotice(`已保存「${selectedPlugin.name}」的插件配置`);
    } catch (err) {
      setNotice(`保存插件配置失败：${String(err)}`);
    } finally {
      setSavingSettings(false);
    }
  };


  const handleBindPluginShortcut = useCallback(
    async (
      pluginId: string,
      displayLabel: string,
      hotkey: string | null,
      featureCode?: string | null
    ) => {
      if (savingShortcut) return;
      setSavingShortcut(true);
      try {
        const cleanFeature = featureCode?.trim() || null;
        const updatedCfg = await invoke<LukitConfig>("set_plugin_shortcut", {
          pluginId,
          featureCode: cleanFeature,
          hotkey,
        });
        onConfigUpdated?.(updatedCfg);
        const refreshed = await invoke<InstalledPluginSummary[]>(
          "list_installed_plugins"
        );
        setInstalled(refreshed);
        const storageKey = cleanFeature
          ? `${pluginId}:${cleanFeature}`
          : pluginId;
        setNotice(
          hotkey
            ? `已为「${displayLabel}」绑定全局快捷键 ${updatedCfg.pluginShortcuts?.[storageKey] || hotkey}`
            : `已清除「${displayLabel}」的全局快捷键`
        );
      } catch (err) {
        setNotice(`设置插件快捷键失败：${String(err)}`);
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

    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingShortcutTarget(null);
        return;
      }
      const combo = formatKeyEventToHotkey(e);
      if (!combo) return;
      handleBindPluginShortcut(
        recordingShortcutTarget.pluginId,
        recordingShortcutTarget.label,
        combo,
        recordingShortcutTarget.featureCode
      );
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      delete document.body.dataset.recordingHotkey;
    };
  }, [recordingShortcutTarget, handleBindPluginShortcut]);

  const handleSelectNav = (nav: StoreNavKey) => {
    setActiveNav(nav);
    setSelectedPluginId(null);
    setConfirmUninstallId(null);
    setConfirmDisableId(null);
    setConfirmDisableSourceId(null);
    setConfirmRemoveSourceId(null);
    setRecordingShortcutTarget(null);
  };

  const handleInstall = async (
    plugin: UnifiedPluginModel,
    e?: React.MouseEvent
  ) => {
    e?.stopPropagation();
    if (!plugin.remoteEntry || installingId === plugin.id) return;
    setInstallingId(plugin.id);
    setNotice(`正在下载并校验 ${plugin.name} 的 SHA-256...`);
    try {
      await invoke<InstalledPluginSummary>("install_store_plugin", {
        plugin: {
          id: plugin.remoteEntry.id,
          name: plugin.remoteEntry.name,
          version: plugin.remoteEntry.version,
          description: plugin.remoteEntry.description,
          author: plugin.remoteEntry.author,
          downloadUrl: plugin.remoteEntry.downloadUrl,
          sha256: plugin.remoteEntry.sha256,
          permissions: plugin.remoteEntry.permissions,
          category: plugin.remoteEntry.category ?? null,
          size: plugin.remoteEntry.size ?? null,
          cmds: plugin.remoteEntry.cmds ?? [],
          regexCmds: plugin.remoteEntry.regexCmds ?? [],
          detailDescription: plugin.remoteEntry.detailDescription ?? null,
        },
      });
      setNotice(`已通过 SHA-256 校验并安装 ${plugin.name}`);
      await loadAll();
    } catch (err) {
      setNotice(`安装失败：${String(err)}`);
    } finally {
      setInstallingId(null);
    }
  };

  const handleImportLocalPackage = async () => {
    if (importingLocal) return;
    setImportingLocal(true);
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
      setNotice(
        res.upgraded
          ? `已覆盖升级本地插件「${res.plugin.name}」v${res.plugin.version}（已保留本地数据）`
          : `已导入并启用本地插件「${res.plugin.name}」v${res.plugin.version}`
      );
    } catch (err) {
      setNotice(`导入本地插件包失败：${String(err)}`);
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
      setNotice(nextEnabled ? `已启用 ${plugin.name}` : `已禁用 ${plugin.name}`);
    } catch (err) {
      setNotice(`切换状态失败：${String(err)}`);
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
      setNotice(`已卸载 ${plugin.name}`);
      if (activeNav === "installed") {
        setSelectedPluginId(null);
      }
      await loadAll();
    } catch (err) {
      setNotice(`卸载失败：${String(err)}`);
    } finally {
      setUninstallingId(null);
    }
  };

  const handleAddSource = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newSourceUrl.trim()) return;
    try {
      const updated = await invoke<StoreSource[]>("add_store", {
        name: newSourceName,
        url: newSourceUrl,
      });
      setSources(updated);
      setNewSourceName("");
      setNewSourceUrl("");
      setNotice("已添加商店源，正在刷新清单...");
      await loadAll();
    } catch (err) {
      setNotice(`添加源失败：${String(err)}`);
    }
  };

  const handleToggleSource = async (id: string, enabled: boolean) => {
    try {
      const updated = await invoke<StoreSource[]>("toggle_store", {
        id,
        enabled,
      });
      setSources(updated);
      setConfirmDisableSourceId(null);
      await loadAll();
    } catch (err) {
      setNotice(`更新源失败：${String(err)}`);
    }
  };

  const handleRemoveSource = async (id: string) => {
    try {
      const updated = await invoke<StoreSource[]>("remove_store", { id });
      setSources(updated);
      setConfirmRemoveSourceId(null);
      setNotice("已移除自定义商店源");
      await loadAll();
    } catch (err) {
      setNotice(`移除源失败：${String(err)}`);
    }
  };

  const resolvePluginIcon = (p: UnifiedPluginModel) =>
    resolveFluentIconKind(
      `plugin:${p.id}`,
      p.id.includes("calculator") ? "calculator" : "plugin",
      "plugin"
    );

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
          <button
            type="button"
            className={`nav-item ${activeNav === "sources" ? "is-active" : ""}`}
            onClick={() => handleSelectNav("sources")}
          >
            <Globe size={15} />
            <span>商店源管理</span>
          </button>
        </div>
      </aside>

      {/* 右侧主内容区 */}
      <section className="store-main">
        {notice && <div className="store-notice">{notice}</div>}

        {/* 1. 插件详情页 */}
        {selectedPlugin ? (
          <div className="store-detail-view">
            <div className="store-detail-topbar">
              <button
                type="button"
                className="fluent-btn"
                onClick={() => {
                  setSelectedPluginId(null);
                  setConfirmUninstallId(null);
                  setConfirmDisableId(null);
                }}
              >
                <ArrowLeft size={13} />
                <span>返回列表</span>
              </button>

              <div className="store-detail-badges">
                <span className="store-pill">
                  {getCategoryLabel(selectedPlugin.category)}
                </span>
                <span className="store-verified-badge">
                  <ShieldCheck size={12} />
                  <span>SHA-256 已校验</span>
                </span>
              </div>
            </div>

            <div className="fluent-card store-detail-hero">
              <div className="store-detail-hero-left">
                <div className="store-detail-icon">
                  <FluentIcon
                    kind={resolvePluginIcon(selectedPlugin)}
                    size={48}
                  />
                </div>
                <div className="store-detail-meta">
                  <div className="store-detail-title-row">
                    <h3>{selectedPlugin.name}</h3>
                    <span className="store-pill">v{selectedPlugin.version}</span>
                  </div>
                  <div className="store-detail-sub">
                    @{selectedPlugin.author} · {selectedPlugin.size}
                  </div>
                </div>
              </div>

              <div className="store-detail-actions">
                {!selectedPlugin.installed ? (
                  <button
                    type="button"
                    className="fluent-btn primary"
                    disabled={installingId === selectedPlugin.id}
                    onClick={() => handleInstall(selectedPlugin)}
                  >
                    <Download size={13} />
                    <span>
                      {installingId === selectedPlugin.id
                        ? "校验安装中..."
                        : "获取并安装"}
                    </span>
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      className="fluent-btn primary"
                      disabled={!selectedPlugin.enabled}
                      title={
                        selectedPlugin.enabled
                          ? "打开并停靠至顶部输入框"
                          : "请先启用该插件"
                      }
                      onClick={() =>
                        onOpenPlugin(
                          selectedPlugin.id,
                          selectedPlugin.defaultFeatureCode
                        )
                      }
                    >
                      <ExternalLink size={13} />
                      <span>打开</span>
                    </button>
                    {selectedPlugin.enabled &&
                    confirmDisableId === selectedPlugin.id ? (
                      <div className="uninstall-confirm-group">
                        <button
                          type="button"
                          className="fluent-btn warn-solid"
                          disabled={togglingId === selectedPlugin.id}
                          onClick={() => handleToggleEnabled(selectedPlugin)}
                        >
                          {togglingId === selectedPlugin.id
                            ? "禁用中..."
                            : "确认禁用"}
                        </button>
                        <button
                          type="button"
                          className="fluent-btn"
                          onClick={() => setConfirmDisableId(null)}
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        className="fluent-btn"
                        disabled={togglingId === selectedPlugin.id}
                        onClick={() => {
                          if (selectedPlugin.enabled) {
                            setConfirmUninstallId(null);
                            setConfirmDisableId(selectedPlugin.id);
                          } else {
                            handleToggleEnabled(selectedPlugin);
                          }
                        }}
                      >
                        <span>
                          {selectedPlugin.enabled ? "禁用" : "启用插件"}
                        </span>
                      </button>
                    )}

                    {confirmUninstallId === selectedPlugin.id ? (
                      <div className="uninstall-confirm-group">
                        <button
                          type="button"
                          className="fluent-btn danger-solid"
                          disabled={uninstallingId === selectedPlugin.id}
                          onClick={() => handleConfirmUninstall(selectedPlugin)}
                        >
                          {uninstallingId === selectedPlugin.id
                            ? "卸载中..."
                            : "确认卸载"}
                        </button>
                        <button
                          type="button"
                          className="fluent-btn"
                          onClick={() => setConfirmUninstallId(null)}
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <button
                        type="button"
                        className="text-danger-btn"
                        onClick={() => { setConfirmDisableId(null); setConfirmUninstallId(selectedPlugin.id); }}
                      >
                        卸载
                      </button>
                    )}
                  </>
                )}
              </div>
            </div>

            <div className="store-detail-columns">
              {/* 左栏：简介 + 触发指令 */}
              <div className="fluent-card store-detail-card">
                <div className="store-detail-card-title">插件简介</div>
                <p className="store-detail-body-text">
                  {selectedPlugin.detailDescription}
                </p>

                <div
                  className="store-detail-card-title"
                  style={{ marginTop: 14 }}
                >
                  触发指令
                </div>
                {selectedPlugin.cmds.length === 0 &&
                selectedPlugin.regexCmds.length === 0 ? (
                  <div className="store-muted-hint">
                    通过插件名称「{selectedPlugin.name}」搜索即可呼出
                  </div>
                ) : (
                  <div className="store-trigger-list">
                    {selectedPlugin.cmds.map((cmd) => (
                      <span key={cmd} className="kbd-chip">
                        {cmd}
                      </span>
                    ))}
                    {selectedPlugin.regexCmds.map((rx, idx) => (
                      <span
                        key={`rx-${idx}`}
                        className="regex-chip"
                        title={`正则自动匹配：${rx}`}
                      >
                        /{rx}/
                      </span>
                    ))}
                  </div>
                )}
              </div>

              {/* 右栏：沙箱权限声明 + 来源与哈希 */}
              <div className="fluent-card store-detail-card">
                <div className="store-detail-card-title">沙箱权限声明</div>
                {selectedPlugin.permissions.length === 0 ? (
                  <div className="store-muted-hint">
                    无需敏感系统权限，运行在纯静态沙箱内
                  </div>
                ) : (
                  <ul className="store-perm-list">
                    {selectedPlugin.permissions.map((perm) => {
                      const info =
                        PERMISSION_DESCRIPTIONS[perm] ||
                        (perm.startsWith("http.fetch:")
                          ? {
                              title: `网络请求 (${perm.slice("http.fetch:".length)})`,
                              desc: "通过宿主代理向该白名单域名发起 HTTP/HTTPS 请求",
                            }
                          : {
                              title: perm,
                              desc: "自定义插件声明权限",
                            });
                      return (
                        <li key={perm} className="store-perm-item">
                          <ShieldCheck size={13} className="store-perm-icon" />
                          <div>
                            <div className="store-perm-name">{info.title}</div>
                            <div className="store-perm-desc">{info.desc}</div>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                )}

                <div className="store-detail-source-footer">
                  <div className="store-source-line">
                    <span>来源仓库</span>
                    <strong>{selectedPlugin.sourceName}</strong>
                  </div>
                  <div className="store-source-line">
                    <span>SHA-256</span>
                    <code title={selectedPlugin.sha256}>
                      {formatShaPreview(selectedPlugin.sha256)}
                    </code>
                  </div>
                </div>
              </div>
            </div>

            {selectedPlugin.installed && (
              <div className="fluent-card store-settings-card">
                <div className="store-pane-header">
                  <div
                    className="store-detail-card-title"
                    style={{ display: "flex", alignItems: "center", gap: 6 }}
                  >
                    <Keyboard size={14} />
                    <span>全局快捷键与独立窗口</span>
                  </div>
                  <span
                    className="store-pill"
                    style={{ display: "inline-flex", alignItems: "center", gap: 4 }}
                  >
                    <AppWindow size={11} />
                    {formatWindowModeLabel(selectedPlugin.windowMode)}
                  </span>
                </div>

                {/* 插件默认入口全局快捷键 */}
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 12,
                    flexWrap: "wrap",
                  }}
                >
                  <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
                    <div style={{ fontSize: 12.5, color: "var(--text-primary)" }}>
                      默认入口热键：
                      {selectedPlugin.boundShortcut ? (
                        <span
                          className="kbd-chip"
                          style={{ marginLeft: 6, fontWeight: 600 }}
                        >
                          {selectedPlugin.boundShortcut}
                        </span>
                      ) : (
                        <span
                          style={{ marginLeft: 6, color: "var(--text-tertiary)" }}
                        >
                          未绑定（可随时录制全局组合键）
                        </span>
                      )}
                    </div>
                    <div className="store-perm-desc">
                      {selectedPlugin.windowMode
                        ? "按下热键后将直接弹出/收起该插件的独立窗口，无需先呼出主搜索框。"
                        : "按下热键后将直接唤起 Lukit 并进入该插件视图。"}
                    </div>
                  </div>
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 8,
                      flexWrap: "wrap",
                    }}
                  >
                    <button
                      type="button"
                      className={
                        recordingShortcutTarget?.pluginId === selectedPlugin.id &&
                        !recordingShortcutTarget?.featureCode
                          ? "fluent-btn primary"
                          : "fluent-btn"
                      }
                      disabled={savingShortcut || !selectedPlugin.enabled}
                      onClick={() =>
                        setRecordingShortcutTarget((prev) =>
                          prev?.pluginId === selectedPlugin.id && !prev.featureCode
                            ? null
                            : {
                                pluginId: selectedPlugin.id,
                                featureCode: null,
                                label: selectedPlugin.name,
                              }
                        )
                      }
                    >
                      {recordingShortcutTarget?.pluginId === selectedPlugin.id &&
                      !recordingShortcutTarget?.featureCode
                        ? "请按下组合键（Esc 取消）..."
                        : selectedPlugin.boundShortcut
                        ? "重新录制"
                        : "录制快捷键"}
                    </button>
                    {selectedPlugin.suggestedShortcut &&
                      selectedPlugin.suggestedShortcut !==
                        selectedPlugin.boundShortcut && (
                        <button
                          type="button"
                          className="fluent-btn"
                          disabled={savingShortcut || !selectedPlugin.enabled}
                          onClick={() =>
                            handleBindPluginShortcut(
                              selectedPlugin.id,
                              selectedPlugin.name,
                              selectedPlugin.suggestedShortcut,
                              null
                            )
                          }
                        >
                          采用推荐 ({selectedPlugin.suggestedShortcut})
                        </button>
                      )}
                    {selectedPlugin.boundShortcut && (
                      <button
                        type="button"
                        className="text-danger-btn"
                        disabled={savingShortcut}
                        onClick={() =>
                          handleBindPluginShortcut(
                            selectedPlugin.id,
                            selectedPlugin.name,
                            null,
                            null
                          )
                        }
                      >
                        清除
                      </button>
                    )}
                  </div>
                </div>

                {/* 功能级独立快捷键列表（支持为插件的每个具体功能单独绑定热键，如屏幕下方剪贴板条） */}
                {selectedPlugin.features.length > 0 && (
                  <div
                    style={{
                      marginTop: 12,
                      paddingTop: 10,
                      borderTop: "1px solid var(--stroke-divider)",
                      display: "flex",
                      flexDirection: "column",
                      gap: 8,
                    }}
                  >
                    <div
                      style={{
                        fontSize: 11.5,
                        fontWeight: 600,
                        color: "var(--text-secondary)",
                      }}
                    >
                      按功能单独绑定全局快捷键（直达具体功能）
                    </div>
                    {selectedPlugin.features.map((feat) => {
                      const isRec =
                        recordingShortcutTarget?.pluginId === selectedPlugin.id &&
                        recordingShortcutTarget?.featureCode === feat.code;
                      const featLabel = `${selectedPlugin.name} · ${feat.explain}`;
                      return (
                        <div
                          key={feat.code}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 10,
                            flexWrap: "wrap",
                            padding: "8px 10px",
                            borderRadius: 9,
                            background: "var(--layer-sub)",
                            border: "1px solid var(--stroke-soft)",
                          }}
                        >
                          <div
                            style={{
                              display: "flex",
                              flexDirection: "column",
                              gap: 3,
                            }}
                          >
                            <div
                              style={{
                                display: "flex",
                                alignItems: "center",
                                gap: 6,
                                flexWrap: "wrap",
                                fontSize: 12.5,
                                color: "var(--text-primary)",
                              }}
                            >
                              <span style={{ fontWeight: 500 }}>{feat.explain}</span>
                              <code
                                style={{
                                  fontSize: 11,
                                  color: "var(--text-tertiary)",
                                }}
                              >
                                {feat.code}
                              </code>
                              {feat.windowMode && (
                                <span className="store-pill">
                                  {formatWindowModeLabel(feat.windowMode)}
                                </span>
                              )}
                            </div>
                            <div style={{ fontSize: 11.5, color: "var(--text-tertiary)" }}>
                              热键：
                              {feat.boundShortcut ? (
                                <span
                                  className="kbd-chip"
                                  style={{ marginLeft: 4, fontWeight: 600 }}
                                >
                                  {feat.boundShortcut}
                                </span>
                              ) : (
                                <span style={{ marginLeft: 4 }}>未绑定</span>
                              )}
                            </div>
                          </div>

                          <div
                            style={{
                              display: "flex",
                              alignItems: "center",
                              gap: 6,
                              flexWrap: "wrap",
                            }}
                          >
                            <button
                              type="button"
                              className={
                                isRec ? "fluent-btn primary" : "fluent-btn"
                              }
                              disabled={savingShortcut || !selectedPlugin.enabled}
                              onClick={() =>
                                setRecordingShortcutTarget((prev) =>
                                  prev?.pluginId === selectedPlugin.id &&
                                  prev.featureCode === feat.code
                                    ? null
                                    : {
                                        pluginId: selectedPlugin.id,
                                        featureCode: feat.code,
                                        label: featLabel,
                                      }
                                )
                              }
                            >
                              {isRec
                                ? "请按下组合键（Esc 取消）..."
                                : feat.boundShortcut
                                ? "重新录制"
                                : "录制快捷键"}
                            </button>
                            {feat.suggestedShortcut &&
                              feat.suggestedShortcut !== feat.boundShortcut && (
                                <button
                                  type="button"
                                  className="fluent-btn"
                                  disabled={
                                    savingShortcut || !selectedPlugin.enabled
                                  }
                                  onClick={() =>
                                    handleBindPluginShortcut(
                                      selectedPlugin.id,
                                      featLabel,
                                      feat.suggestedShortcut ?? null,
                                      feat.code
                                    )
                                  }
                                >
                                  采用推荐 ({feat.suggestedShortcut})
                                </button>
                              )}
                            {feat.boundShortcut && (
                              <button
                                type="button"
                                className="text-danger-btn"
                                disabled={savingShortcut}
                                onClick={() =>
                                  handleBindPluginShortcut(
                                    selectedPlugin.id,
                                    featLabel,
                                    null,
                                    feat.code
                                  )
                                }
                              >
                                清除
                              </button>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            )}

            {pluginSettings && pluginSettings.schema.length > 0 && (
              <form
                className="fluent-card store-settings-card"
                onSubmit={handleSavePluginSettings}
              >
                <div className="store-pane-header">
                  <div className="store-detail-card-title">
                    插件配置（声明式表单）
                  </div>
                  <button
                    type="submit"
                    className="fluent-btn primary"
                    disabled={savingSettings}
                  >
                    {savingSettings ? "保存中..." : "保存配置"}
                  </button>
                </div>
                <div className="store-settings-list">
                  {pluginSettings.schema.map((field) => {
                    const masked = pluginSettings.secretPreviews?.[field.key];
                    const curVal = settingsDraft[field.key];
                    return (
                      <label key={field.key} className="store-settings-field">
                        <div className="store-settings-label-row">
                          <span className="store-settings-label">
                            {field.label}
                          </span>
                          {field.secret && (
                            <span className="store-pill">
                              {masked ? `已加密托管：${masked}` : "宿主加密托管"}
                            </span>
                          )}
                          {field.sync && !field.secret && (
                            <span className="store-pill">参与云同步</span>
                          )}
                        </div>
                        {field.description && (
                          <span className="store-perm-desc">
                            {field.description}
                          </span>
                        )}
                        {field.type === "boolean" ? (
                          <input
                            type="checkbox"
                            checked={Boolean(curVal)}
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]: e.target.checked,
                              }))
                            }
                          />
                        ) : field.type === "select" && field.options?.length ? (
                          <select
                            className="fluent-input"
                            value={String(curVal ?? "")}
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]: e.target.value,
                              }))
                            }
                          >
                            {field.options.map((opt) => (
                              <option key={opt.value} value={opt.value}>
                                {opt.label}
                              </option>
                            ))}
                          </select>
                        ) : (
                          <input
                            type={
                              field.secret || field.type === "password"
                                ? "password"
                                : field.type === "number"
                                ? "number"
                                : "text"
                            }
                            className="fluent-input"
                            placeholder={
                              field.secret && masked
                                ? "留空保持现有托管凭证，输入新值将覆盖"
                                : field.placeholder || ""
                            }
                            value={
                              curVal === undefined || curVal === null
                                ? ""
                                : String(curVal)
                            }
                            onChange={(e) =>
                              setSettingsDraft((prev) => ({
                                ...prev,
                                [field.key]:
                                  field.type === "number"
                                    ? Number(e.target.value)
                                    : e.target.value,
                              }))
                            }
                          />
                        )}
                      </label>
                    );
                  })}
                </div>
              </form>
            )}
          </div>
        ) : activeNav === "sources" ? (
          /* 2. 去中心化商店源管理 */
          <div className="store-sources-view">
            <div className="store-pane-header">
              <div>
                <div className="settings-pane-title" style={{ marginBottom: 2 }}>
                  商店源管理
                </div>
                <div className="store-pane-sub">
                  管理自定义静态 JSON 仓库源（内置官方源默认启用，不支持查看与修改）
                </div>
              </div>
              <button
                type="button"
                className="fluent-btn"
                onClick={() => loadAll(true)}
                disabled={loading}
              >
                <RefreshCw size={13} className={loading ? "spin" : ""} />
                <span>{loading ? "刷新中..." : "刷新清单"}</span>
              </button>
            </div>

            <div className="store-sources-list">
              {sources.filter((s) => !isDefaultSource(s)).length === 0 ? (
                <div className="fluent-card store-source-card">
                  <div className="store-source-info">
                    <div className="store-source-title-row">
                      <Globe size={14} />
                      <span className="store-source-name">暂无自定义商店源</span>
                    </div>
                    <div className="store-pane-sub">
                      内置官方商店源已默认启用；你可以在下方添加第三方自定义 JSON 源。
                    </div>
                  </div>
                </div>
              ) : (
                sources
                  .filter((s) => !isDefaultSource(s))
                  .map((s) => (
                    <div key={s.id} className="fluent-card store-source-card">
                      <div className="store-source-info">
                        <div className="store-source-title-row">
                          <Globe size={14} />
                          <span className="store-source-name">{s.name}</span>
                        </div>
                        <div className="mono-url">{s.url}</div>
                      </div>
                      <div className="store-actions">
                        {s.enabled && confirmDisableSourceId === s.id ? (
                          <div className="uninstall-confirm-group">
                            <button
                              type="button"
                              className="fluent-btn warn-solid"
                              onClick={() => handleToggleSource(s.id, false)}
                            >
                              确认停用
                            </button>
                            <button
                              type="button"
                              className="fluent-btn"
                              onClick={() => setConfirmDisableSourceId(null)}
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            className={`fluent-btn ${s.enabled ? "primary" : ""}`}
                            onClick={() => {
                              if (s.enabled) {
                                setConfirmRemoveSourceId(null);
                                setConfirmDisableSourceId(s.id);
                              } else {
                                handleToggleSource(s.id, true);
                              }
                            }}
                          >
                            {s.enabled ? "已启用" : "已停用"}
                          </button>
                        )}
                        {confirmRemoveSourceId === s.id ? (
                          <div className="uninstall-confirm-group">
                            <button
                              type="button"
                              className="fluent-btn danger-solid"
                              onClick={() => handleRemoveSource(s.id)}
                            >
                              确认移除
                            </button>
                            <button
                              type="button"
                              className="fluent-btn"
                              onClick={() => setConfirmRemoveSourceId(null)}
                            >
                              取消
                            </button>
                          </div>
                        ) : (
                          <button
                            type="button"
                            className="fluent-btn danger"
                            title="移除该自定义源"
                            onClick={() => {
                              setConfirmDisableSourceId(null);
                              setConfirmRemoveSourceId(s.id);
                            }}
                          >
                            <Trash2 size={13} />
                          </button>
                        )}
                      </div>
                    </div>
                  ))
              )}
            </div>

            <form className="fluent-card store-add-form" onSubmit={handleAddSource}>
              <div className="store-detail-card-title" style={{ marginBottom: 8 }}>
                添加去中心化商店源
              </div>
              <div className="store-add-inputs">
                <input
                  type="text"
                  className="fluent-input store-add-name"
                  placeholder="源名称（可选）"
                  value={newSourceName}
                  onChange={(e) => setNewSourceName(e.target.value)}
                />
                <input
                  type="url"
                  className="fluent-input store-add-url"
                  placeholder="https://example.com/store.json"
                  value={newSourceUrl}
                  onChange={(e) => setNewSourceUrl(e.target.value)}
                  required
                />
                <button type="submit" className="fluent-btn primary">
                  <Plus size={13} />
                  <span>添加源</span>
                </button>
              </div>
            </form>
          </div>
        ) : (
          /* 3. 插件列表页（发现分类 / 已安装） */
          <div className="store-list-view">
            <div className="store-pane-header">
              <div className="settings-pane-title" style={{ marginBottom: 0 }}>
                {activeNav === "all"
                  ? "全部发现"
                  : activeNav === "installed"
                  ? "已安装插件"
                  : getCategoryLabel(activeNav)}
              </div>
              <div className="store-header-actions">
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={handleImportLocalPackage}
                  disabled={importingLocal}
                  title="从本地选择 .zip 插件包直接导入安装"
                >
                  <FolderUp size={12} />
                  <span>{importingLocal ? "导入中..." : "导入本地包"}</span>
                </button>
                <button
                  type="button"
                  className="fluent-btn"
                  onClick={() => loadAll(true)}
                  disabled={loading}
                  title="重新拉取远程商店清单"
                >
                  <RefreshCw size={12} className={loading ? "spin" : ""} />
                  <span>刷新</span>
                </button>
              </div>
            </div>

            {catalog.errors.length > 0 && activeNav !== "installed" && (
              <div className="store-warn">
                {catalog.errors.map((e, i) => (
                  <div key={i}>
                    源「{e.sourceName}」拉取异常：{e.error}
                  </div>
                ))}
              </div>
            )}

            {/* 精选推荐横幅卡片（仅在「全部发现」且无搜索词时展示） */}
            {featuredPlugin && (
              <div
                className="store-featured-banner"
                onClick={() => setSelectedPluginId(featuredPlugin.id)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter") setSelectedPluginId(featuredPlugin.id);
                }}
              >
                <div className="store-featured-left">
                  <div className="store-featured-icon">
                    <FluentIcon
                      kind={resolvePluginIcon(featuredPlugin)}
                      size={36}
                    />
                  </div>
                  <div className="store-featured-info">
                    <div className="store-featured-kicker">
                      <Sparkles size={11} />
                      <span>精选推荐</span>
                    </div>
                    <div className="store-featured-title">
                      {featuredPlugin.name}
                      <span className="store-pill">
                        v{featuredPlugin.version}
                      </span>
                    </div>
                    <div className="store-featured-desc">
                      {featuredPlugin.description}
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className="fluent-btn primary"
                  onClick={(e) => {
                    e.stopPropagation();
                    setSelectedPluginId(featuredPlugin.id);
                  }}
                >
                  查看详情
                </button>
              </div>
            )}

            {visibleList.length === 0 ? (
              <div className="empty-state">
                <span>
                  {keyword
                    ? "未找到匹配的插件"
                    : activeNav === "installed"
                    ? "尚未安装任何插件"
                    : loading
                    ? "正在拉取商店清单..."
                    : "该分类下暂无插件"}
                </span>
              </div>
            ) : (
              <div className="store-card-grid">
                {visibleList.map((p) => (
                  <div
                    key={p.id}
                    className="store-grid-card"
                    role="button"
                    tabIndex={0}
                    onClick={() => {
                      setConfirmUninstallId(null);
                      setSelectedPluginId(p.id);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        setConfirmUninstallId(null);
                        setSelectedPluginId(p.id);
                      }
                    }}
                  >
                    <div className="store-grid-card-top">
                      <div className="store-grid-icon">
                        <FluentIcon kind={resolvePluginIcon(p)} size={36} />
                      </div>
                      <div className="store-grid-head">
                        <div className="store-grid-title-row">
                          <span className="store-grid-name">{p.name}</span>
                          <span className="store-version-tag">v{p.version}</span>
                        </div>
                        <div className="store-grid-desc">{p.description}</div>
                      </div>
                    </div>

                    <div className="store-grid-footer">
                      <span className="store-grid-meta">
                        @{p.author} · {getCategoryLabel(p.category)}
                      </span>
                      {p.installed ? (
                        <button
                          type="button"
                          className="store-quick-btn is-installed"
                          onClick={(e) => {
                            e.stopPropagation();
                            setSelectedPluginId(p.id);
                          }}
                        >
                          <Check size={11} />
                          <span>{p.enabled ? "已安装" : "已禁用"}</span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="store-quick-btn is-primary"
                          disabled={installingId === p.id}
                          onClick={(e) => handleInstall(p, e)}
                        >
                          {installingId === p.id ? "安装中..." : "获取"}
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
};
