import type { HostForwardKey } from "../components/PluginHostView";
import type { LukitConfig } from "../types/config";
import type { ClipboardAttachment, PluginSession } from "../types/search";

export type ActiveMode = "search" | "settings" | "store" | "task-manager" | "plugin";

export interface MainWindowMetrics {
  width: number;
  maxHeight: number;
  defaultExpandedHeight: number;
}

export const GRID_COLUMNS = 8;
export const BAR_HEIGHT = 64;
export const EXPANDED_PLUGIN_HEIGHT = 520;
export const MIN_PLUGIN_CONTENT_HEIGHT = 0;
export const MAX_WINDOW_HEIGHT = 640;
export const MAX_PLUGIN_CONTENT_HEIGHT = MAX_WINDOW_HEIGHT - BAR_HEIGHT;
export const DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS = 180;
export const MAX_VISIBLE_ROWS = 3;
export const MENU_FLYOUT_MIN_HEIGHT = 260;

export const DEFAULT_WINDOW_METRICS: MainWindowMetrics = {
  width: 820,
  maxHeight: MAX_WINDOW_HEIGHT,
  defaultExpandedHeight: EXPANDED_PLUGIN_HEIGHT,
};

/**
 * 与 CSS `repeat(auto-fill, minmax(92px, 1fr))`（左右内边距 15px×2，列间距 8px）保持一致的网格列数计算
 */
export function computeGridColumns(windowWidth: number): number {
  const safeWidth =
    typeof windowWidth === "number" && Number.isFinite(windowWidth) && windowWidth > 0
      ? windowWidth
      : DEFAULT_WINDOW_METRICS.width;
  const innerWidth = Math.max(300, safeWidth - 30);
  return Math.max(4, Math.min(14, Math.floor((innerWidth + 8) / (92 + 8))));
}

export interface PluginInputConfig {
  debounceMs: number;
  emitDuringComposition: boolean;
  forwardKeys: HostForwardKey[];
}

export const DEFAULT_PLUGIN_INPUT_CONFIG: PluginInputConfig = {
  debounceMs: DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS,
  emitDuringComposition: false,
  forwardKeys: [],
};

export function toSearchAttachmentContext(att: ClipboardAttachment | null) {
  if (!att || att.kind === "text") return null;
  if (att.kind === "image") return { kind: "image" as const };
  return { kind: "files" as const, files: att.files };
}

export function sameForwardKeys(
  a: readonly HostForwardKey[],
  b: readonly HostForwardKey[]
): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function getPluginSessionKey(session: PluginSession | null): string | null {
  return session ? `${session.pluginId}::${session.entryUrl}` : null;
}

export function computeExpandedHeight(
  mode: ActiveMode,
  activePlugin: PluginSession | null,
  pluginHeights: Record<string, number>,
  metrics: MainWindowMetrics = DEFAULT_WINDOW_METRICS
): number {
  const maxWinH = metrics.maxHeight;
  if (mode === "plugin" && activePlugin) {
    const key = getPluginSessionKey(activePlugin);
    const customContent = key ? pluginHeights[key] : undefined;
    if (typeof customContent === "number" && Number.isFinite(customContent)) {
      return Math.max(
        BAR_HEIGHT + MIN_PLUGIN_CONTENT_HEIGHT,
        Math.min(maxWinH, Math.ceil(BAR_HEIGHT + customContent))
      );
    }
  }
  return Math.min(maxWinH, metrics.defaultExpandedHeight);
}

export function resolveThemeMode(theme: LukitConfig["theme"]): "dark" | "light" {
  if (theme === "light") return "light";
  if (theme === "dark") return "dark";
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

export function applyAppearanceToRoot(cfg: LukitConfig): "dark" | "light" {
  const root = document.documentElement;
  const resolved = resolveThemeMode(cfg.theme);
  root.setAttribute("data-resolved-theme", resolved);
  root.setAttribute("data-material", cfg.material || "mica");
  return resolved;
}

/**
 * 按当前内容状态与屏幕自适应尺寸直接算出精确目标高度，单次同步窗口大小，彻底消除缓慢拉长感
 */
export function computeWindowHeight(
  mode: ActiveMode,
  hasQuery: boolean,
  itemCount: number,
  menuOpen: boolean,
  expandedHeight: number = EXPANDED_PLUGIN_HEIGHT,
  metrics: MainWindowMetrics = DEFAULT_WINDOW_METRICS
): number {
  const menuFloor = menuOpen ? MENU_FLYOUT_MIN_HEIGHT : 0;
  if (mode !== "search") {
    return Math.min(metrics.maxHeight, Math.max(expandedHeight, menuFloor));
  }
  if (!hasQuery && itemCount === 0) {
    return Math.min(metrics.maxHeight, Math.max(BAR_HEIGHT, menuFloor));
  }
  if (hasQuery && itemCount === 0) {
    return Math.min(metrics.maxHeight, Math.max(BAR_HEIGHT + 92, menuFloor));
  }
  const cols = computeGridColumns(metrics.width);
  const innerWidth = Math.max(300, metrics.width - 30);
  const tileSize = Math.max(92, Math.floor((innerWidth - Math.max(0, cols - 1) * 8) / cols));
  const rows = Math.min(MAX_VISIBLE_ROWS, Math.ceil(itemCount / cols));
  const sectionPadding = 26;
  const gridHeight = rows * tileSize + Math.max(0, rows - 1) * 8;
  return Math.min(metrics.maxHeight, Math.max(BAR_HEIGHT + sectionPadding + gridHeight, menuFloor));
}
