import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowLeft,
  ArrowUpCircle,
  Check,
  ChevronLeft,
  ChevronRight,
  Code2,
  Image as ImageIcon,
  X,
  ZoomIn,
  Compass,
  Download,
  ExternalLink,
  AppWindow,
  FolderUp,
  Keyboard,
  Package,
  Palette,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Tag,
  Wrench,
} from "lucide-react";
import { FluentIcon, resolveFluentIconKind } from "./FluentIcons";
import type { LukitConfig } from "../types/config";
import {
  formatKeyEventToHotkey,
  formatWindowModeLabel,
} from "../utils/shortcuts";
import type {
  InstalledPluginFeatureSummary,
  InstalledPluginSummary,
  PluginWindowSpec,
  PluginSettingField,
  PluginInstallProgress,
  PluginSettingsPayload,
  StoreCatalogResponse,
  StorePluginDetail,
  StorePluginView,
} from "../types/store";

type StoreNavKey = "all" | "installed" | string;

interface AutoUpdatedPluginInfo {
  id: string;
  name: string;
  fromVersion: string;
  toVersion: string;
}

function parseSemverCore(raw: string): { nums: number[]; isPrerelease: boolean } {
  const cleaned = raw.trim().replace(/^[vV]/, "").split("+")[0] ?? "";
  const dashIdx = cleaned.indexOf("-");
  const core = dashIdx >= 0 ? cleaned.slice(0, dashIdx) : cleaned;
  const isPrerelease = dashIdx >= 0 && cleaned.slice(dashIdx + 1).trim().length > 0;
  const nums = core.split(".").map((part) => {
    const m = /^(\d+)/.exec(part);
    return m ? Number(m[1]) : 0;
  });
  return { nums, isPrerelease };
}

function isNewerVersion(remote?: string | null, local?: string | null): boolean {
  const r = (remote ?? "").trim();
  const l = (local ?? "").trim();
  if (!r || !l) return false;
  const rv = parseSemverCore(r);
  const lv = parseSemverCore(l);
  const maxLen = Math.max(rv.nums.length, lv.nums.length);
  for (let i = 0; i < maxLen; i += 1) {
    const a = rv.nums[i] ?? 0;
    const b = lv.nums[i] ?? 0;
    if (a !== b) return a > b;
  }
  return !rv.isPrerelease && lv.isPrerelease;
}

interface UnifiedPluginModel {
  id: string;
  name: string;
  version: string;
  installedVersion: string | null;
  latestVersion: string | null;
  hasUpdate: boolean;
  description: string;
  detailDescription: string;
  detailPath: string | null;
  detailUrl: string | null;
  iconUrl: string | null;
  downloads: number | null;
  screenshots: string[];
  screenshotThumbs: string[];
  highlights: string[];
  homepage: string | null;
  author: string;
  category: string;
  size: string;
  cmds: string[];
  regexCmds: string[];
  permissions: string[];
  sourceName: string;
  downloadUrl: string;
  sha256: string;
  installed: boolean;
  enabled: boolean;
  defaultFeatureCode: string;
  settingsSchema: PluginSettingField[];
  hasSidecar: boolean;
  windowMode: PluginWindowSpec | null;
  suggestedShortcut: string | null;
  settingsEntry: string | null;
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
  onOpenPluginSettings?: (pluginId: string) => void;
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
    desc: "创建自定义工具窗（custom）或悬浮窗（floating）等独立窗口（最多 2 个）",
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

function formatShaPreview(sha: string): string {
  if (!sha) return "本地内置插件";
  if (sha.length <= 20) return sha;
  return `${sha.slice(0, 12)}…${sha.slice(-8)}`;
}


function isSafeImageUrl(raw?: string | null): raw is string {
  if (!raw) return false;
  const trimmed = raw.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  return (
    lower.startsWith("https://") ||
    lower.startsWith("http://plugin.localhost/") ||
    lower.startsWith("plugin://") ||
    lower.startsWith("http://storemedia.localhost/") ||
    lower.startsWith("storemedia://") ||
    lower.startsWith("data:image/")
  );
}

function formatDownloads(count: number): string {
  if (!Number.isFinite(count) || count < 0) return "0";
  if (count >= 10000) {
    return `${(count / 10000).toFixed(1).replace(/\.0$/, "")}万`;
  }
  return count.toLocaleString("zh-CN");
}

function renderInlineRichText(text: string): React.ReactNode[] {
  const parts: React.ReactNode[] = [];
  const tokenRe = /\*\*([^*]+)\*\*|`([^`]+)`/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null;
  let key = 0;
  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > lastIdx) {
      parts.push(text.slice(lastIdx, match.index));
    }
    if (match[1] !== undefined) {
      parts.push(<strong key={`b-${key++}`}>{match[1]}</strong>);
    } else if (match[2] !== undefined) {
      parts.push(
        <code key={`c-${key++}`} className="store-inline-code">
          {match[2]}
        </code>
      );
    }
    lastIdx = match.index + match[0].length;
  }
  if (lastIdx < text.length) {
    parts.push(text.slice(lastIdx));
  }
  return parts;
}

function renderRichDescription(raw: string): React.ReactNode {
  const lines = raw.replace(/\r\n/g, "\n").split("\n");
  const blocks: React.ReactNode[] = [];
  let listType: "ul" | "ol" | null = null;
  let listItems: React.ReactNode[] = [];
  let paraLines: string[] = [];
  let blockKey = 0;

  const flushList = () => {
    if (!listType || listItems.length === 0) return;
    if (listType === "ul") {
      blocks.push(
        <ul key={`ul-${blockKey++}`} className="store-rich-list">
          {listItems}
        </ul>
      );
    } else {
      blocks.push(
        <ol key={`ol-${blockKey++}`} className="store-rich-list is-ordered">
          {listItems}
        </ol>
      );
    }
    listType = null;
    listItems = [];
  };

  const flushPara = () => {
    if (paraLines.length === 0) return;
    blocks.push(
      <p key={`p-${blockKey++}`} className="store-detail-body-text">
        {paraLines.map((ln, idx) => (
          <React.Fragment key={idx}>
            {idx > 0 && <br />}
            {renderInlineRichText(ln)}
          </React.Fragment>
        ))}
      </p>
    );
    paraLines = [];
  };

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) {
      flushPara();
      flushList();
      continue;
    }
    const headingMatch = line.match(/^#{1,3}\s+(.+)$/);
    if (headingMatch) {
      flushPara();
      flushList();
      blocks.push(
        <div key={`h-${blockKey++}`} className="store-rich-heading">
          {renderInlineRichText(headingMatch[1])}
        </div>
      );
      continue;
    }
    const ulMatch = line.match(/^[-*•]\s+(.+)$/);
    if (ulMatch) {
      flushPara();
      if (listType !== "ul") {
        flushList();
        listType = "ul";
      }
      listItems.push(
        <li key={`li-${listItems.length}`}>{renderInlineRichText(ulMatch[1])}</li>
      );
      continue;
    }
    const olMatch = line.match(/^\d+[.)]\s+(.+)$/);
    if (olMatch) {
      flushPara();
      if (listType !== "ol") {
        flushList();
        listType = "ol";
      }
      listItems.push(
        <li key={`li-${listItems.length}`}>{renderInlineRichText(olMatch[1])}</li>
      );
      continue;
    }
    flushList();
    paraLines.push(line);
  }
  flushPara();
  flushList();

  return <div className="store-rich-desc">{blocks}</div>;
}

const PluginIconView: React.FC<{
  iconUrl: string | null;
  name: string;
  fallbackKind: ReturnType<typeof resolveFluentIconKind>;
  size: number;
}> = ({ iconUrl, name, fallbackKind, size }) => {
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    setFailed(false);
  }, [iconUrl]);

  if (isSafeImageUrl(iconUrl) && !failed) {
    return (
      <img
        src={iconUrl}
        alt={name}
        className="store-plugin-img-icon"
        style={{ width: size, height: size }}
        loading="lazy"
        onError={() => setFailed(true)}
      />
    );
  }
  return <FluentIcon kind={fallbackKind} size={size} />;
};

export const PluginStoreView: React.FC<PluginStoreViewProps> = ({
  filterQuery,
  onOpenPlugin,
  onOpenPluginSettings,
  onConfigUpdated,
}) => {
  const [activeNav, setActiveNav] = useState<StoreNavKey>("all");
  const [selectedPluginId, setSelectedPluginId] = useState<string | null>(null);
  const [confirmUninstallId, setConfirmUninstallId] = useState<string | null>(
    null
  );
  const [confirmDisableId, setConfirmDisableId] = useState<string | null>(null);
  const [importingLocal, setImportingLocal] = useState(false);
  const [carouselIndex, setCarouselIndex] = useState<number>(0);
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [failedScreenshots, setFailedScreenshots] = useState<Record<string, boolean>>({});

  const [catalog, setCatalog] = useState<StoreCatalogResponse>({
    plugins: [],
    errors: [],
  });
  const [installed, setInstalled] = useState<InstalledPluginSummary[]>([]);
  const [loading, setLoading] = useState(false);
  const [installingId, setInstallingId] = useState<string | null>(null);
  const [installProgress, setInstallProgress] = useState<
    Record<string, PluginInstallProgress>
  >({});
  const [detailCache, setDetailCache] = useState<
    Record<string, StorePluginDetail>
  >({});
  const [loadingDetail, setLoadingDetail] = useState(false);
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [uninstallingId, setUninstallingId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), 3500);
    return () => window.clearTimeout(timer);
  }, [notice]);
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
      setNotice(`加载插件商店失败：${String(err)}`);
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
            const summary = items
              .map((u) => `${u.name} (v${u.fromVersion} → v${u.toVersion})`)
              .join("、");
            setNotice(`已自动更新插件：${summary}`);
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
        const baseKey = cleanFeature
          ? `${pluginId}:${cleanFeature}`
          : pluginId;
        const storageKey = cleanMode ? `${baseKey}@${cleanMode}` : baseKey;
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
        recordingShortcutTarget.featureCode,
        recordingShortcutTarget.openMode ?? null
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
    setRecordingShortcutTarget(null);
  };

  const handleInstall = async (
    plugin: UnifiedPluginModel,
    e?: React.MouseEvent
  ) => {
    e?.stopPropagation();
    if (!plugin.remoteEntry || installingId === plugin.id) return;
    const isUpdate = plugin.installed && plugin.hasUpdate;
    setInstallingId(plugin.id);
    setNotice(
      isUpdate
        ? `正在下载并更新 ${plugin.name} 至 v${plugin.remoteEntry.version}...`
        : `正在下载并校验 ${plugin.name} 的 SHA-256...`
    );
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
          detailPath: plugin.remoteEntry.detailPath ?? null,
          detailUrl: plugin.remoteEntry.detailUrl ?? null,
          iconUrl: plugin.remoteEntry.iconUrl ?? null,
          downloads: plugin.remoteEntry.downloads ?? null,
          screenshots: plugin.remoteEntry.screenshots ?? [],
          screenshotThumbs: plugin.remoteEntry.screenshotThumbs ?? [],
          highlights: plugin.remoteEntry.highlights ?? [],
          homepage: plugin.remoteEntry.homepage ?? null,
        },
      });
      setNotice(
        isUpdate
          ? `已更新 ${plugin.name} 至 v${plugin.remoteEntry.version}`
          : `已通过 SHA-256 校验并安装 ${plugin.name}`
      );
      await loadAll();
    } catch (err) {
      setNotice(`${isUpdate ? "更新" : "安装"}失败：${String(err)}`);
    } finally {
      setInstallingId(null);
      setInstallProgress((prev) => {
        if (!(plugin.id in prev)) return prev;
        const next = { ...prev };
        delete next[plugin.id];
        return next;
      });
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
                  <PluginIconView
                    iconUrl={selectedPlugin.iconUrl}
                    name={selectedPlugin.name}
                    fallbackKind={resolvePluginIcon(selectedPlugin)}
                    size={48}
                  />
                </div>
                <div className="store-detail-meta">
                  <div className="store-detail-title-row">
                    <h3>{selectedPlugin.name}</h3>
                    <span className="store-pill">
                      v{selectedPlugin.installed && selectedPlugin.installedVersion
                        ? selectedPlugin.installedVersion
                        : selectedPlugin.version}
                    </span>
                    {selectedPlugin.installed &&
                      selectedPlugin.hasUpdate &&
                      selectedPlugin.latestVersion && (
                        <span className="store-pill is-update">
                          可更新至 v{selectedPlugin.latestVersion}
                        </span>
                      )}
                  </div>
                  <div className="store-detail-sub">
                    <span>@{selectedPlugin.author}</span>
                    <span>·</span>
                    <span>{selectedPlugin.size}</span>
                    {selectedPlugin.downloads !== null && (
                      <>
                        <span>·</span>
                        <span className="store-downloads-inline">
                          <Download size={11} />
                          <span>{formatDownloads(selectedPlugin.downloads)} 次下载</span>
                        </span>
                      </>
                    )}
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
                        ? formatInstallLabel(selectedPlugin.id, false)
                        : "获取并安装"}
                    </span>
                  </button>
                ) : (
                  <>
                    {selectedPlugin.hasUpdate && selectedPlugin.remoteEntry && (
                      <button
                        type="button"
                        className="fluent-btn primary"
                        disabled={installingId === selectedPlugin.id}
                        onClick={() => handleInstall(selectedPlugin)}
                      >
                        <ArrowUpCircle size={13} />
                        <span>
                          {installingId === selectedPlugin.id
                            ? formatInstallLabel(selectedPlugin.id, false)
                            : selectedPlugin.latestVersion
                            ? `更新至 v${selectedPlugin.latestVersion}`
                            : "更新"}
                        </span>
                      </button>
                    )}
                    <button
                      type="button"
                      className={
                        selectedPlugin.hasUpdate && selectedPlugin.remoteEntry
                          ? "fluent-btn"
                          : "fluent-btn primary"
                      }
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
                    {selectedPlugin.settingsEntry && onOpenPluginSettings && (
                      <button
                        type="button"
                        className="fluent-btn"
                        disabled={!selectedPlugin.enabled}
                        title={
                          selectedPlugin.enabled
                            ? "打开该插件提供的独立设置页面"
                            : "请先启用该插件"
                        }
                        onClick={() => onOpenPluginSettings(selectedPlugin.id)}
                      >
                        <SlidersHorizontal size={13} />
                        <span>插件设置</span>
                      </button>
                    )}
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

            {validScreenshots.length > 0 && (
              <div className="fluent-card store-detail-card store-preview-card">
                <div className="store-preview-head">
                  <div className="store-detail-card-title" style={{ marginBottom: 0 }}>
                    <ImageIcon size={13} />
                    <span>功能预览</span>
                  </div>
                  <span className="store-preview-count">
                    {activeCarouselIndex + 1} / {validScreenshots.length} · 点击放大
                  </span>
                </div>
                <div className="store-carousel">
                  {validScreenshots.length > 1 && (
                    <button
                      type="button"
                      className="store-carousel-nav prev"
                      aria-label="上一张预览图"
                      onClick={() =>
                        setCarouselIndex(
                          (activeCarouselIndex - 1 + validScreenshots.length) %
                            validScreenshots.length
                        )
                      }
                    >
                      <ChevronLeft size={16} />
                    </button>
                  )}
                  <button
                    type="button"
                    className="store-carousel-stage"
                    onClick={() => setLightboxIndex(activeCarouselIndex)}
                    title={`点击查看大图 (${activeCarouselIndex + 1}/${validScreenshots.length})`}
                  >
                    <img
                      key={validScreenshotPairs[activeCarouselIndex]?.thumb}
                      src={validScreenshotPairs[activeCarouselIndex]?.thumb}
                      alt={`${selectedPlugin.name} 预览图 ${activeCarouselIndex + 1}`}
                      loading="lazy"
                      decoding="async"
                      onError={() => {
                        const pair = validScreenshotPairs[activeCarouselIndex];
                        if (pair?.thumb) {
                          setFailedScreenshots((prev) => ({
                            ...prev,
                            [pair.thumb]: true,
                          }));
                        }
                      }}
                    />
                    <span className="store-screenshot-zoom">
                      <ZoomIn size={13} />
                    </span>
                  </button>
                  {validScreenshots.length > 1 && (
                    <button
                      type="button"
                      className="store-carousel-nav next"
                      aria-label="下一张预览图"
                      onClick={() =>
                        setCarouselIndex(
                          (activeCarouselIndex + 1) % validScreenshots.length
                        )
                      }
                    >
                      <ChevronRight size={16} />
                    </button>
                  )}
                </div>
                {validScreenshots.length > 1 && (
                  <div className="store-carousel-dots" role="tablist" aria-label="预览图切换">
                    {validScreenshots.map((url, idx) => (
                      <button
                        key={`${url}-${idx}`}
                        type="button"
                        role="tab"
                        aria-selected={idx === activeCarouselIndex}
                        aria-label={`切换到第 ${idx + 1} 张预览图`}
                        className={`store-carousel-dot${idx === activeCarouselIndex ? " active" : ""}`}
                        onClick={() => setCarouselIndex(idx)}
                      />
                    ))}
                  </div>
                )}
              </div>
            )}

            <div className="store-detail-columns">
              {/* 左栏：核心亮点 + 功能介绍 + 触发指令 */}
              <div className="fluent-card store-detail-card">
                {effectiveHighlights.length > 0 && (
                  <div className="store-highlights-block">
                    <div className="store-detail-card-title">核心亮点</div>
                    <ul className="store-highlights-list">
                      {effectiveHighlights.map((hl, idx) => (
                        <li key={idx}>
                          <Check size={12} className="store-highlight-check" />
                          <span>{renderInlineRichText(hl)}</span>
                        </li>
                      ))}
                    </ul>
                  </div>
                )}
                <div className="store-detail-card-title">
                  功能介绍
                  {loadingDetail && (
                    <span
                      style={{
                        marginLeft: 8,
                        fontSize: 11,
                        fontWeight: 400,
                        color: "var(--text-tertiary)",
                      }}
                    >
                      加载完整详情中...
                    </span>
                  )}
                </div>
                {renderRichDescription(effectiveDetailDescription)}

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
                      {selectedPlugin.windowMode?.mode === "fullscreen-overlay"
                        ? "按下热键后将直接呼出全屏覆盖层窗口。"
                        : "按下热键后将直接唤起 Lukit 主界面并进入该插件视图。"}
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
                                openMode:
                                  selectedPlugin.windowMode?.mode ===
                                  "fullscreen-overlay"
                                    ? "window"
                                    : "main",
                                label: `${selectedPlugin.name}（主界面）`,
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
                              `${selectedPlugin.name}（主界面）`,
                              selectedPlugin.suggestedShortcut,
                              null,
                              selectedPlugin.windowMode?.mode ===
                                "fullscreen-overlay"
                                ? "window"
                                : "main"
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
                            `${selectedPlugin.name}（主界面）`,
                            null,
                            null,
                            selectedPlugin.windowMode?.mode ===
                              "fullscreen-overlay"
                              ? "window"
                              : "main"
                          )
                        }
                      >
                        清除
                      </button>
                    )}
                  </div>
                </div>

                {/* 独立窗口页面快捷键（仅对具备独立窗口的功能展示，纯主界面插件不重复显示） */}
                {(() => {
                  const standaloneFeatures =
                    selectedPlugin.windowMode?.mode === "fullscreen-overlay"
                      ? []
                      : selectedPlugin.features.filter((f) => Boolean(f.windowMode));
                  if (standaloneFeatures.length === 0) return null;
                  return (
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
                      独立窗口热键（直接弹出对应独立窗口页面）
                    </div>
                    {standaloneFeatures.map((feat) => {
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
                                        openMode: feat.windowMode
                                          ? "window"
                                          : "main",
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
                                      feat.code,
                                      feat.windowMode ? "window" : "main"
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
                                    feat.code,
                                    feat.windowMode ? "window" : "main"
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
                  );
                })()}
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
                    <PluginIconView
                      iconUrl={featuredPlugin.iconUrl}
                      name={featuredPlugin.name}
                      fallbackKind={resolvePluginIcon(featuredPlugin)}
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
                      {featuredPlugin.downloads !== null && (
                        <span className="store-pill store-downloads-pill">
                          <Download size={10} />
                          <span>{formatDownloads(featuredPlugin.downloads)}</span>
                        </span>
                      )}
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
                        <PluginIconView
                          iconUrl={p.iconUrl}
                          name={p.name}
                          fallbackKind={resolvePluginIcon(p)}
                          size={36}
                        />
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
                        <span>@{p.author} · {getCategoryLabel(p.category)}</span>
                        {p.downloads !== null && (
                          <span className="store-grid-downloads" title={`累计下载 ${p.downloads} 次`}>
                            <Download size={10} />
                            <span>{formatDownloads(p.downloads)}</span>
                          </span>
                        )}
                      </span>
                      {p.installed && p.hasUpdate && p.remoteEntry ? (
                        <button
                          type="button"
                          className="store-quick-btn is-update"
                          disabled={installingId === p.id}
                          title={
                            p.latestVersion
                              ? `点击更新至 v${p.latestVersion}`
                              : "点击更新插件"
                          }
                          onClick={(e) => handleInstall(p, e)}
                        >
                          <ArrowUpCircle size={11} />
                          <span>
                            {installingId === p.id
                              ? formatInstallLabel(p.id, true)
                              : "有更新"}
                          </span>
                        </button>
                      ) : p.installed ? (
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
                          {installingId === p.id
                            ? formatInstallLabel(p.id, true)
                            : "获取"}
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
