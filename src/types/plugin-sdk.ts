/**
 * Lukit Plugin Host API (P0) TypeScript 协议定义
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

export interface LukitPluginPermissionMap {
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
