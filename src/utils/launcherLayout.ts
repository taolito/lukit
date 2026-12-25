import type { HostForwardKey } from "../components/PluginHostView";
import type { LukitConfig } from "../types/config";
import type { ClipboardAttachment, PluginSession } from "../types/search";

export type ActiveMode = "search" | "settings" | "store" | "task-manager" | "plugin";

export const GRID_COLUMNS = 7;
export const BAR_HEIGHT = 64;
export const EXPANDED_PLUGIN_HEIGHT = 492;
export const MIN_PLUGIN_CONTENT_HEIGHT = 0;
export const MAX_WINDOW_HEIGHT = 640;
export const MAX_PLUGIN_CONTENT_HEIGHT = MAX_WINDOW_HEIGHT - BAR_HEIGHT;
export const DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS = 180;
export const MAX_VISIBLE_ROWS = 3;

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
  pluginHeights: Record<string, number>
): number {
  if (mode === "plugin" && activePlugin) {
    const key = getPluginSessionKey(activePlugin);
    const customContent = key ? pluginHeights[key] : undefined;
    if (typeof customContent === "number" && Number.isFinite(customContent)) {
      return Math.max(
        BAR_HEIGHT + MIN_PLUGIN_CONTENT_HEIGHT,
        Math.min(MAX_WINDOW_HEIGHT, Math.ceil(BAR_HEIGHT + customContent))
      );
    }
  }
  return EXPANDED_PLUGIN_HEIGHT;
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
 * 按当前内容状态直接算出精确目标高度，单次同步窗口大小，彻底消除缓慢拉长感
 */
export function computeWindowHeight(
  mode: ActiveMode,
  hasQuery: boolean,
  itemCount: number,
  menuOpen: boolean,
  expandedHeight: number = EXPANDED_PLUGIN_HEIGHT
): number {
  if (mode !== "search") {
    return Math.max(expandedHeight, menuOpen ? 216 : 0);
  }
  if (!hasQuery && itemCount === 0) {
    return Math.max(BAR_HEIGHT, menuOpen ? 216 : 0);
  }
  if (hasQuery && itemCount === 0) {
    return BAR_HEIGHT + 92;
  }
  const rows = Math.min(MAX_VISIBLE_ROWS, Math.ceil(itemCount / GRID_COLUMNS));
  const sectionPadding = 26;
  // 760px 宽下 7 列 8px 间距，每格严格 1:1 正方形约为 97px × 97px
  const gridHeight = rows * 97 + Math.max(0, rows - 1) * 8;
  return BAR_HEIGHT + sectionPadding + gridHeight;
}
