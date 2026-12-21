import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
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
  if (code === "Space" || e.key === " " || e.keyCode === 32) {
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

export interface HotkeyRecordingHandlers {
  onCapture: (combo: string) => void;
  onCancel: () => void;
  onInvalid?: () => void;
}

/**
 * 启动一次快捷键录制会话：
 * 1. 通知 Rust 暂停已注册的全局快捷键，并在 Windows 启用底层按键轮询（绕过中文输入法拦截 Ctrl+Space）。
 * 2. 同时监听 DOM keydown、IME 吞键后的 Space keyup 兜底以及原生 lukit://hotkey-recorded 事件。
 * 3. 单次会话内严格去重，确保每个组合键仅触发一次回调。
 */
export function startHotkeyRecordingSession(
  handlers: HotkeyRecordingHandlers
): () => void {
  let disposed = false;
  let settled = false;

  const triggerCancel = () => {
    if (disposed || settled) return;
    settled = true;
    handlers.onCancel();
  };

  const triggerCapture = (combo: string) => {
    if (disposed || settled) return;
    settled = true;
    handlers.onCapture(combo);
  };

  invoke("start_hotkey_recording").catch(() => {});

  const onKeyDown = (e: KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape" || e.code === "Escape") {
      triggerCancel();
      return;
    }
    const combo = formatKeyEventToHotkey(e);
    if (!combo) {
      handlers.onInvalid?.();
      return;
    }
    triggerCapture(combo);
  };

  // 部分输入法在 Ctrl+Space 时吞掉 keydown 但仍会派发 Space keyup，这里做兜底捕获
  const onKeyUp = (e: KeyboardEvent) => {
    if (disposed || settled) return;
    const isSpace = e.code === "Space" || e.key === " " || e.keyCode === 32;
    if (!isSpace) return;
    if (!(e.ctrlKey || e.altKey || e.shiftKey || e.metaKey)) return;
    e.preventDefault();
    e.stopPropagation();
    const combo = formatKeyEventToHotkey(e);
    if (combo) {
      triggerCapture(combo);
    }
  };

  window.addEventListener("keydown", onKeyDown, true);
  window.addEventListener("keyup", onKeyUp, true);

  const unlistenPromise = listen<string>("lukit://hotkey-recorded", (event) => {
    const payload = (event.payload || "").trim();
    if (!payload) return;
    if (payload === "Escape") {
      triggerCancel();
      return;
    }
    triggerCapture(payload);
  });

  return () => {
    disposed = true;
    window.removeEventListener("keydown", onKeyDown, true);
    window.removeEventListener("keyup", onKeyUp, true);
    unlistenPromise.then((fn) => fn()).catch(() => {});
    invoke("stop_hotkey_recording").catch(() => {});
  };
}
