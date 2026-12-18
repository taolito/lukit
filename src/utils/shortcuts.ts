import type { PluginWindowSpec } from "../types/store";

export type ShortcutOpenMode = "window" | "main" | null;

export interface ParsedPluginShortcutTarget {
  targetKey: string;
  pluginId: string;
  featureCode: string | null;
  openMode: ShortcutOpenMode;
  hotkey: string;
}

/**
 * 将浏览器 KeyboardEvent 转换为 Lukit 规范化的全局快捷键字符串（如 "Ctrl+Shift+V"）。
 * 非 F1-F12 功能键要求至少带一个修饰键，避免劫持正常打字输入。
 */
export function formatKeyEventToHotkey(e: KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) {
    return null;
  }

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

  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Super");

  let keyPart: string | null = null;
  if (code === "Space" || e.key === " ") {
    keyPart = "Space";
  } else if (/^Key[A-Z]$/.test(code)) {
    keyPart = code.slice(3).toUpperCase();
  } else if (/^Digit[0-9]$/.test(code)) {
    keyPart = code.slice(5);
  } else if (/^F([1-9]|1[0-2])$/.test(code)) {
    keyPart = code;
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
  if (mods.length === 0 && !/^F([1-9]|1[0-2])$/.test(keyPart)) {
    return null;
  }

  return [...mods, keyPart].join("+");
}

/**
 * 解析插件快捷键存储键："<plugin_id>[:<feature_code>][@window|@main]"
 */
export function parsePluginShortcutTarget(
  targetKey: string,
  hotkey: string
): ParsedPluginShortcutTarget {
  let base = targetKey;
  let openMode: ShortcutOpenMode = null;
  const atIdx = targetKey.lastIndexOf("@");
  if (atIdx > 0) {
    const suffix = targetKey.slice(atIdx + 1).trim().toLowerCase();
    if (suffix === "window" || suffix === "standalone") {
      openMode = "window";
      base = targetKey.slice(0, atIdx);
    } else if (
      suffix === "main" ||
      suffix === "inline" ||
      suffix === "launcher"
    ) {
      openMode = "main";
      base = targetKey.slice(0, atIdx);
    }
  }
  const colonIdx = base.indexOf(":");
  if (colonIdx > 0) {
    const pluginId = base.slice(0, colonIdx);
    const featureCode = base.slice(colonIdx + 1).trim() || null;
    return { targetKey, pluginId, featureCode, openMode, hotkey };
  }
  return { targetKey, pluginId: base, featureCode: null, openMode, hotkey };
}

export function formatOpenModeBadge(mode: ShortcutOpenMode): string {
  if (mode === "window") return "独立窗口";
  if (mode === "main") return "主页面";
  return "默认";
}

export function formatWindowModeLabel(spec: PluginWindowSpec | null): string {
  if (!spec) return "主搜索框停靠模式";
  if (spec.mode === "fullscreen-overlay")
    return "全屏透明遮罩 (fullscreen-overlay)";
  if (spec.mode === "bottom-dock") return "底部横条停靠 (bottom-dock)";
  if (spec.mode === "floating") return "独立悬浮窗口 (floating)";
  const sizeParts: string[] = [];
  if (spec.widthPercent) sizeParts.push(`${spec.widthPercent}%宽`);
  else if (spec.width) sizeParts.push(`${spec.width}px宽`);
  if (spec.heightPercent) sizeParts.push(`${spec.heightPercent}%高`);
  else if (spec.height) sizeParts.push(`${spec.height}px高`);
  const posPart = spec.anchor ? ` · ${spec.anchor}` : "";
  return sizeParts.length > 0 || posPart
    ? `自定义独立窗 (${sizeParts.join("×")}${posPart})`
    : "自定义独立窗口 (custom)";
}
