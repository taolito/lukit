/**
 * Lukit Plugin Host API (P0 + P1 + P2/P3) TypeScript 协议定义
 * 插件通过 window.parent.postMessage({ type: "lukit:invoke", reqId, action, payload }, "*") 调用。
 */

export interface FileDialogFilter {
  name: string;
  extensions: string[];
}

export interface ClipboardImageResult {
  width: number;
  height: number;
  base64: string;
  dataUrl: string;
}

export interface ClipboardFileEntry {
  path: string;
  name: string;
  ext: string;
  isDir: boolean;
  size?: number | null;
}

export type ClipboardHistoryKind = "text" | "image" | "files" | (string & {});

export interface ClipboardHistoryItem {
  id: string;
  kind: ClipboardHistoryKind;
  contentHash: string;
  text?: string | null;
  preview: string;
  files?: ClipboardFileEntry[];
  imageFile?: string | null;
  thumbFile?: string | null;
  width?: number | null;
  height?: number | null;
  sizeBytes: number;
  pinned: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface CaptureRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ScreenCaptureOptions {
  /** 截图前自动隐藏 Lukit 主窗口（默认 true） */
  hideWindow?: boolean;
  /** 截图完成后自动恢复 Lukit 主窗口（默认 true） */
  restoreWindow?: boolean;
  /** 交互式选区截图（macOS 原生支持） */
  interactive?: boolean;
  /** 指定截屏区域 */
  region?: CaptureRegion;
}

export interface OpenFileDialogOptions {
  title?: string;
  filters?: FileDialogFilter[];
  readAs?: "text" | "base64";
}

export interface OpenFileDialogResult {
  canceled: boolean;
  path?: string;
  name?: string;
  size?: number;
  text?: string;
  base64?: string;
}

export interface SaveFileDialogOptions {
  title?: string;
  defaultName?: string;
  filters?: FileDialogFilter[];
  /** 二进制数据（支持纯 Base64 或 data:*;base64, 前缀），由宿主原子写入 */
  base64?: string;
  dataUrl?: string;
  /** 纯文本数据，由宿主原子写入 */
  text?: string;
}

export interface SaveFileDialogResult {
  canceled: boolean;
  path?: string;
  bytesWritten?: number;
}

export interface HttpFetchOptions {
  url: string;
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD";
  headers?: Record<string, string>;
  body?: string | Record<string, unknown>;
  timeoutMs?: number;
  responseType?: "text" | "base64";
}

export interface HttpFetchResult {
  ok: boolean;
  status: number;
  headers: Record<string, string>;
  body: string;
  isBase64: boolean;
}

export interface ThemeInfo {
  theme: "dark" | "light";
  resolvedTheme: "dark" | "light";
  material: "mica" | "acrylic";
  accent: string;
}

export interface SecretMetadata {
  key: string;
  label: string;
  maskedPreview: string;
  updatedAt: number;
}

export interface SecretRequestInputOptions {
  key: string;
  label?: string;
  description?: string;
  placeholder?: string;
}

export interface SecretRequestInputResult {
  saved: boolean;
  canceled: boolean;
  key?: string;
  label?: string;
  maskedPreview?: string;
  updatedAt?: number;
}

export type PluginWindowMode = "fullscreen-overlay" | "floating" | "custom";

export interface OpenPluginWindowOptions {
  /** 独立窗口模式：fullscreen-overlay（全屏透明遮罩）/ floating（悬浮窗）/ custom（自定义几何布局，默认） */
  mode?: PluginWindowMode;
  /** 独立窗口入口 HTML（默认使用 manifest.entry 或 index.html） */
  entry?: string;
  /** 可选窗口后缀名（用于同插件区分多窗口，最多 2 个） */
  label?: string;
  /** 可选功能标识（将注入到独立窗口上下文 lukit.getWindowContext().featureCode） */
  featureCode?: string;
  title?: string;
  width?: number;
  height?: number;
  x?: number;
  y?: number;
  transparent?: boolean;
  /** 是否启用原生窗口阴影（透明无边框窗默认 false，常规不透明窗默认 true） */
  shadow?: boolean;
  alwaysOnTop?: boolean;
  hideOnBlur?: boolean;
  hideMainWindow?: boolean;
  widthPercent?: number;
  heightPercent?: number;
  anchor?:
    | "center"
    | "cursor"
    | "top"
    | "bottom"
    | "left"
    | "right"
    | "top-left"
    | "top-right"
    | "bottom-left"
    | "bottom-right";
  xPercent?: number;
  yPercent?: number;
  offsetX?: number;
  offsetY?: number;
  margin?: number;
  decorations?: boolean;
  resizable?: boolean;
  skipTaskbar?: boolean;
  reusable?: boolean;
}

export type ShortcutOpenMode = "window" | "main";

export interface PluginShortcutBinding {
  targetKey: string;
  featureCode?: string | null;
  openMode?: ShortcutOpenMode | null;
  hotkey: string;
}

export interface PluginWindowInfo {
  label: string;
  mode: string;
  visible: boolean;
  width: number;
  height: number;
  x: number;
  y: number;
}

export interface StandaloneWindowContext {
  standalone: boolean;
  pluginId?: string;
  featureCode?: string;
  label?: string;
  mode?: PluginWindowMode;
}

export interface PluginHostContext {
  standalone: boolean;
  pluginId: string;
  featureCode: string | null;
  name?: string;
  version?: string;
  route?: string | null;
  params?: unknown;
  label?: string;
  mode?: PluginWindowMode | "embedded";
}

export interface SidecarInvokeOptions {
  method: string;
  params?: Record<string, unknown>;
}

export interface LukitPluginPermissionMap {
  // === P0 基础能力 ===
  "clipboard.read": { args: Record<string, never>; result: { text: string } };
  "clipboard.write": { args: { text: string }; result: { ok: boolean } };
  "clipboard.readImage": {
    args: Record<string, never>;
    result: ClipboardImageResult;
  };
  "clipboard.writeImage": {
    args: { base64?: string; dataUrl?: string };
    result: { ok: boolean; width: number; height: number };
  };
  "dialog.openFile": {
    args: OpenFileDialogOptions;
    result: OpenFileDialogResult;
  };
  "dialog.saveFile": {
    args: SaveFileDialogOptions;
    result: SaveFileDialogResult;
  };
  "shell.openExternal": { args: { url: string }; result: { ok: boolean } };
  "shell.revealInExplorer": { args: { path: string }; result: { ok: boolean } };
  "http.fetch": { args: HttpFetchOptions; result: HttpFetchResult };
  "ui.notify": {
    args: { message: string; durationMs?: number };
    result: { ok: boolean };
  };
  "theme.get": { args: Record<string, never>; result: ThemeInfo };
  "context.get": { args: Record<string, never>; result: PluginHostContext };

  // === P1 启动器高频与后台能力 ===
  "window.open": { args: OpenPluginWindowOptions; result: PluginWindowInfo };
  "window.close": { args: { label?: string }; result: { ok: boolean; closed: number } };
  "window.setBounds": {
    args: { label?: string; x?: number; y?: number; width?: number; height?: number };
    result: PluginWindowInfo;
  };
  "window.list": { args: Record<string, never>; result: { items: PluginWindowInfo[] } };
  "shortcuts.list": {
    args: Record<string, never>;
    result: { items: PluginShortcutBinding[] };
  };
  "shortcuts.bind": {
    args: { hotkey: string; featureCode?: string; openMode?: ShortcutOpenMode };
    result: {
      ok: boolean;
      targetKey: string;
      featureCode?: string | null;
      openMode?: ShortcutOpenMode | null;
      hotkey: string;
    };
  };
  "shortcuts.unbind": {
    args: { featureCode?: string; openMode?: ShortcutOpenMode; targetKey?: string };
    result: { ok: boolean; targetKey: string };
  };
  "window.hide": { args: Record<string, never>; result: { ok: boolean } };
  "window.hideAndPaste": {
    args: { text?: string; base64?: string; dataUrl?: string; delayMs?: number };
    result: { ok: boolean };
  };
  "clipboard.readFiles": {
    args: Record<string, never>;
    result: { files: ClipboardFileEntry[] };
  };
  "clipboard.writeFiles": {
    args: { paths: string[] };
    result: { ok: boolean; count: number };
  };
  "clipboardHistory.list": {
    args: { limit?: number; offset?: number; kind?: ClipboardHistoryKind };
    result: { items: ClipboardHistoryItem[]; total: number };
  };
  "clipboardHistory.search": {
    args: { query: string; limit?: number };
    result: { items: ClipboardHistoryItem[] };
  };
  "clipboardHistory.getImage": {
    args: { id: string; full?: boolean };
    result: {
      id: string;
      width: number;
      height: number;
      base64: string;
      dataUrl: string;
    };
  };
  "clipboardHistory.pin": {
    args: { id: string; pinned: boolean };
    result: { item: ClipboardHistoryItem };
  };
  "clipboardHistory.delete": {
    args: { id: string };
    result: { ok: boolean };
  };
  "clipboardHistory.clear": {
    args: { includePinned?: boolean };
    result: { removed: number };
  };
  "clipboardHistory.copy": {
    args: { id: string };
    result: { ok: boolean; kind: ClipboardHistoryKind };
  };
  "clipboardHistory.paste": {
    args: { id: string; keepOpen?: boolean; pasteWhileOpen?: boolean; delayMs?: number };
    result: { ok: boolean; keepOpen?: boolean; pasted?: boolean };
  };
  "storage.writeBlob": {
    args: { key: string; base64?: string; dataUrl?: string; text?: string };
    result: { ok: boolean; key: string; sizeBytes: number; totalBytes: number };
  };
  "storage.readBlob": {
    args: { key: string };
    result: {
      exists: boolean;
      key?: string;
      sizeBytes?: number;
      base64?: string;
    };
  };
  "storage.deleteBlob": {
    args: { key: string };
    result: { ok: boolean; deleted: boolean };
  };
  "storage.listBlobs": {
    args: Record<string, never>;
    result: {
      items: Array<{ key: string; sizeBytes: number }>;
      totalBytes: number;
      maxTotalBytes: number;
    };
  };
  "screen.capture": {
    args: ScreenCaptureOptions;
    result: ClipboardImageResult;
  };

  // === P2/P3 宿主隔离凭证与 Sidecar 原生协议 ===
  "secrets.requestInput": {
    args: SecretRequestInputOptions;
    result: SecretRequestInputResult;
  };
  "secrets.list": {
    args: Record<string, never>;
    result: { items: SecretMetadata[] };
  };
  "secrets.delete": {
    args: { key: string };
    result: { ok: boolean; deleted: boolean };
  };
  "secrets.get": {
    args: { key: string };
    result: { exists: boolean; value: string | null };
  };
  "sidecar.invoke": {
    args: SidecarInvokeOptions;
    result: unknown;
  };

  // === 配置、同步与加密 ===
  "fs.read": { args: Record<string, never>; result: Record<string, unknown> };
  "fs.write": {
    args: { data: Record<string, unknown> };
    result: { ok: boolean };
  };
  "sync.read": {
    args: Record<string, never>;
    result: Record<string, unknown>;
  };
  "sync.write": {
    args: { data: Record<string, unknown>; secretFields?: string[] };
    result: {
      ok: boolean;
      sizeBytes: number;
      maxBytes: number;
      encrypted: boolean;
    };
  };
  "sync.delete": { args: Record<string, never>; result: { ok: boolean } };
  "sync.quota": {
    args: Record<string, never>;
    result: { usedBytes: number; maxBytes: number };
  };
  "crypto.encrypt": {
    args: { plaintext: string };
    result: { ciphertext: string };
  };
  "crypto.decrypt": {
    args: { ciphertext: string };
    result: { plaintext: string };
  };
  "shell.exec": {
    args: { command: string; args?: string[] };
    result: { status: number | null; stdout: string; stderr: string };
  };
}
