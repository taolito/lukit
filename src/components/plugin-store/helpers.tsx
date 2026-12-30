import React, { useEffect, useState } from "react";
import {
  Code2,
  Palette,
  Tag,
  Wrench,
} from "lucide-react";
import { FluentIcon, resolveFluentIconKind } from "../FluentIcons";
import type { LukitConfig } from "../../types/config";
import type {
  InstalledPluginFeatureSummary,
  InstalledPluginPageSummary,
  InstalledPluginSummary,
  PluginSettingField,
  PluginWindowSpec,
  StorePluginView,
} from "../../types/store";

export type StoreNavKey = "all" | "installed" | string;
export type StoreSortMode = "recommended" | "newest" | "downloads";

export const STORE_SORT_OPTIONS: Array<{
  id: StoreSortMode;
  label: string;
  title: string;
}> = [
  {
    id: "recommended",
    label: "综合",
    title: "综合排序：结合版本更新时间新鲜度加权与对数平滑下载量，近期更新优先曝光，长期低下载自然降权",
  },
  {
    id: "newest",
    label: "更新时间",
    title: "按插件当前版本更新时间从新到旧排序",
  },
  {
    id: "downloads",
    label: "下载量",
    title: "按累计下载量从高到低排序",
  },
];

export interface AutoUpdatedPluginInfo {
  id: string;
  name: string;
  fromVersion: string;
  toVersion: string;
}

export function parseSemverCore(raw: string): { nums: number[]; isPrerelease: boolean } {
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

export function isNewerVersion(remote?: string | null, local?: string | null): boolean {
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

export interface UnifiedPluginModel {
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
  listedAt: string | null;
  publishedAt: string | null;
  updatedAt: string | null;
  updatedTimestamp: number | null;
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
  pages: InstalledPluginPageSummary[];
  remoteEntry: StorePluginView | null;
}

export interface LocalImportResult {
  canceled: boolean;
  upgraded: boolean;
  plugin: InstalledPluginSummary | null;
}

export interface PluginStoreViewProps {
  filterQuery: string;
  /** 主窗口是否可见；隐藏时暂停轮播等定时器 */
  active?: boolean;
  onOpenPlugin: (pluginId: string, featureCode?: string) => void;
  onOpenPluginSettings?: (pluginId: string) => void;
  onConfigUpdated?: (next: LukitConfig) => void;
}

export const BUILTIN_CATEGORIES: Array<{
  id: string;
  label: string;
}> = [
  { id: "dev", label: "开发效率" },
  { id: "productivity", label: "效率工具" },
  { id: "design", label: "视觉设计" },
];

export const CATEGORY_LABELS: Record<string, string> = {
  dev: "开发效率",
  productivity: "效率工具",
  design: "视觉设计",
};

export const PERMISSION_DESCRIPTIONS: Record<
  string,
  { title: string; desc: string }
> = {
  "selection.read": {
    title: "读取当前选中文本",
    desc: "读取当前前台应用中所选中的文本内容（优先通过系统无障碍接口无感读取，必要时受控回退并自动恢复剪贴板）",
  },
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
  "tray.menu": {
    title: "托盘快捷子菜单",
    desc: "在 Lukit 系统托盘右键菜单中挂载该插件的专属快捷子菜单（最多 16 项）",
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
  "ocr.read": {
    title: "本地离线 OCR 文字识别",
    desc: "调用操作系统内置离线 OCR 引擎识别截图或图像中的文字与词级坐标（不上传云端）",
  },
  "input.simulate": {
    title: "模拟受控滚轮输入（高权限）",
    desc: "在长截图等场景下向指定光标位置发送受控鼠标滚轮事件以自动滚动页面",
  },
  "notification.send": {
    title: "发送系统通知",
    desc: "通过操作系统通知中心向桌面推送原生系统通知",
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
  "shell.open": {
    title: "打开系统文件操作框",
    desc: "调用系统文件属性窗口或“打开方式”对话框（仅限用户已授权的文件）",
  },
  "fs.trash": {
    title: "移至回收站",
    desc: "将用户已授权目录内的指定文件安全移入操作系统回收站",
  },
  "attachment.read": {
    title: "读取会话附件与媒体",
    desc: "读取当前通过主搜索框或拖放传递给插件的文件与图片",
  },
  "media.read": {
    title: "读取授权媒体文件",
    desc: "通过受控令牌访问用户显式打开或拖入的本地图片/媒体文件",
  },
  "search.inline": {
    title: "搜索行内即时预览",
    desc: "在主搜索框结果中直接提供 0-WebView 快捷预览与一键复制条目",
  },
  "runtime.invoke": {
    title: "调用宿主本地运行时",
    desc: "按需调用宿主统一托管的离线 AI / 多媒体本地运行时（空闲自动退出）",
  },
  "system.wallpaper": {
    title: "设置桌面壁纸",
    desc: "将用户已授权的本地图片设置为系统桌面壁纸",
  },
  "system.fileAssociation": {
    title: "注册系统文件关联",
    desc: "在用户级注册表中将插件注册为特定扩展名的可选打开方式",
  },
  "system.settings": {
    title: "调整系统集成设置",
    desc: "读写受控的系统桌面壁纸或文件关联集成设置",
  },
};

export function describePermission(perm: string): { title: string; desc: string } {
  const exact = PERMISSION_DESCRIPTIONS[perm];
  if (exact) return exact;
  if (perm.startsWith("shell.exec:")) {
    const bin = perm.slice("shell.exec:".length).trim();
    return {
      title: `执行指定命令（${bin || "受限"}）`,
      desc: `仅允许在受控权限网关下调用系统 PATH 中的 ${bin || "指定"} 命令（禁止路径穿越）`,
    };
  }
  if (perm.startsWith("runtime.")) {
    const cap = perm.slice("runtime.".length).trim();
    return {
      title: `本地共享运行时（${cap || "通用"}）`,
      desc: `按需调用宿主托管的 ${cap || "指定"} 离线本地运行时能力（空闲自动回收）`,
    };
  }
  return {
    title: perm,
    desc: "自定义插件声明权限",
  };
}

export function inferCategory(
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

export function getCategoryLabel(cat: string): string {
  return CATEGORY_LABELS[cat] || cat;
}

export function renderCategoryIcon(cat: string) {
  if (cat === "dev") return <Code2 size={15} />;
  if (cat === "productivity") return <Wrench size={15} />;
  if (cat === "design") return <Palette size={15} />;
  return <Tag size={15} />;
}

export function formatShaPreview(sha: string): string {
  if (!sha) return "本地内置插件";
  if (sha.length <= 20) return sha;
  return `${sha.slice(0, 12)}…${sha.slice(-8)}`;
}


export function isSafeImageUrl(raw?: string | null): raw is string {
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

export function formatDownloads(count: number): string {
  if (!Number.isFinite(count) || count < 0) return "0";
  if (count >= 10000) {
    return `${(count / 10000).toFixed(1).replace(/\.0$/, "")}万`;
  }
  return count.toLocaleString("zh-CN");
}

const MS_PER_DAY = 86_400_000;
const COMPOSITE_FRESHNESS_HALF_LIFE_DAYS = 7;
const COMPOSITE_MIN_COLD_START_BOOST = 4.0;
const COMPOSITE_MAX_COLD_START_BOOST = 6.5;

export function parseIsoTimestamp(raw?: string | null): number | null {
  if (!raw || typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const ms = Date.parse(trimmed);
  return Number.isFinite(ms) ? ms : null;
}

/** 格式化当前版本更新时间为完整可读时间戳（YYYY-MM-DD HH:mm），用于详情页与悬停提示 */
export function formatStoreUpdateTimeFull(raw?: string | null): string | null {
  const ms = parseIsoTimestamp(raw);
  if (ms === null) return null;
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 格式化当前版本更新时间为紧凑展示文案（卡片与横幅用），兼顾可读性与紧凑空间 */
export function formatStoreUpdateTime(
  raw?: string | null,
  nowMs: number = Date.now()
): string | null {
  const ms = parseIsoTimestamp(raw);
  if (ms === null) return null;
  const diffMs = nowMs - ms;
  if (diffMs >= 0) {
    const mins = Math.floor(diffMs / 60_000);
    if (mins < 2) return "刚刚";
    if (mins < 60) return `${mins} 分钟前`;
    const hours = Math.floor(diffMs / 3_600_000);
    if (hours < 24) return `${hours} 小时前`;
    const days = Math.floor(diffMs / MS_PER_DAY);
    if (days < 14) return `${days} 天前`;
  }
  const d = new Date(ms);
  const now = new Date(nowMs);
  const pad = (n: number) => String(n).padStart(2, "0");
  if (d.getFullYear() === now.getFullYear()) {
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  }
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export function resolveColdStartBoost(plugins: UnifiedPluginModel[]): number {
  const logDownloads = plugins
    .map((p) => (p.downloads !== null && p.downloads > 0 ? Math.log1p(p.downloads) : 0))
    .sort((a, b) => a - b);
  if (logDownloads.length === 0) {
    return COMPOSITE_MIN_COLD_START_BOOST;
  }
  const p75Idx = Math.min(
    logDownloads.length - 1,
    Math.floor((logDownloads.length - 1) * 0.75)
  );
  const adaptive = logDownloads[p75Idx] * 0.85;
  return Math.max(
    COMPOSITE_MIN_COLD_START_BOOST,
    Math.min(COMPOSITE_MAX_COLD_START_BOOST, adaptive)
  );
}

/**
 * 业内应用商店/插件市场通用的「对数热度 + 指数半衰期新鲜度加权」综合评分模型：
 *   score = ln(1 + downloads) + coldStartBoost * 0.5^(ageDays / halfLifeDays)
 * - 近期更新插件（ageDays ≈ 0）获得新鲜度曝光加权，优先展示在前列；
 * - 随着时间推移（半衰期 7 天），新鲜度加权指数衰减：若一段时间后下载量仍很少，综合分显著回落；
 * - 优质高下载插件通过 ln(1 + downloads) 保持长期稳定排位，不会被老龄化彻底淹没。
 */
export function computeCompositeStoreScore(
  plugin: UnifiedPluginModel,
  nowMs: number,
  coldStartBoost: number
): number {
  const dl = plugin.downloads !== null && plugin.downloads > 0 ? plugin.downloads : 0;
  const popularity = Math.log1p(dl);
  if (plugin.updatedTimestamp === null) {
    return popularity;
  }
  const ageDays = Math.max(0, (nowMs - plugin.updatedTimestamp) / MS_PER_DAY);
  const freshness =
    coldStartBoost * Math.pow(0.5, ageDays / COMPOSITE_FRESHNESS_HALF_LIFE_DAYS);
  return popularity + freshness;
}

export function sortStorePlugins(
  plugins: UnifiedPluginModel[],
  mode: StoreSortMode,
  nowMs: number = Date.now()
): UnifiedPluginModel[] {
  const indexed = plugins.map((plugin, index) => ({ plugin, index }));

  if (mode === "downloads") {
    return indexed
      .sort((a, b) => {
        const da = a.plugin.downloads ?? -1;
        const db = b.plugin.downloads ?? -1;
        if (db !== da) return db - da;
        const ta = a.plugin.updatedTimestamp ?? -1;
        const tb = b.plugin.updatedTimestamp ?? -1;
        if (tb !== ta) return tb - ta;
        return a.index - b.index;
      })
      .map((item) => item.plugin);
  }

  if (mode === "newest") {
    return indexed
      .sort((a, b) => {
        const ta = a.plugin.updatedTimestamp ?? -1;
        const tb = b.plugin.updatedTimestamp ?? -1;
        if (tb !== ta) return tb - ta;
        const da = a.plugin.downloads ?? -1;
        const db = b.plugin.downloads ?? -1;
        if (db !== da) return db - da;
        return a.index - b.index;
      })
      .map((item) => item.plugin);
  }

  const coldStartBoost = resolveColdStartBoost(plugins);
  return indexed
    .map((item) => ({
      ...item,
      score: computeCompositeStoreScore(item.plugin, nowMs, coldStartBoost),
    }))
    .sort((a, b) => {
      if (Math.abs(b.score - a.score) > 1e-9) {
        return b.score - a.score;
      }
      const ta = a.plugin.updatedTimestamp ?? -1;
      const tb = b.plugin.updatedTimestamp ?? -1;
      if (tb !== ta) return tb - ta;
      const da = a.plugin.downloads ?? -1;
      const db = b.plugin.downloads ?? -1;
      if (db !== da) return db - da;
      return a.index - b.index;
    })
    .map((item) => item.plugin);
}

export function renderInlineRichText(text: string): React.ReactNode[] {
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

export function renderRichDescription(raw: string): React.ReactNode {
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

export const PluginIconView: React.FC<{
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
        decoding="async"
        onError={() => setFailed(true)}
      />
    );
  }
  return <FluentIcon kind={fallbackKind} size={size} />;
};

