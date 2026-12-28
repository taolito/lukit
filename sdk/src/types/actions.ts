import type {
  SelectionReadOptions,
  SelectionReadResult,
} from "./selection";
import type {
  CodecCompressOptions,
  CodecDecompressOptions,
  CodecTransformResult,
  CryptoHashOptions,
  CryptoHashResult,
  CryptoHmacOptions,
  CryptoHmacResult,
} from "./codec_crypto";
import type {
  CaptureRegion,
  ClipboardFileEntry,
  ClipboardHistoryItem,
  ClipboardImageResult,
  DesktopWindowInfo,
  DisplayChangeEvent,
  DisplayInfo,
  DisplayRect,
  DisplaysSnapshot,
  ElementRectInfo,
  InspectElementOptions,
  UiTreeSnapshotOptions,
  UiTreeSnapshotResult,
  FileDialogFilter,
  FullscreenStateInfo,
  ImageEncoding,
  ImageTransferOptions,
  OcrCapabilities,
  OcrEngineId,
  OcrEngineInfo,
  OcrLine,
  OcrRecognizeOptions,
  OcrResult,
  OcrWord,
  PluginAutostartStatus,
  PluginContextMenuItem,
  PluginTrayMenuItem,
  PluginTrayMenuPatch,
  PluginWindowMessageEvent,
  PngCompression,
  PowerEventInfo,
  ScreenCaptureFormat,
  ScreenCaptureOptions,
  ScreenCaptureResult,
  ScreenCaptureTarget,
  SidecarRestartPolicy,
  TaskbarAppearanceInfo,
  TaskbarRectBox,
  TaskbarRectInfo,
  TrayMenuClickEvent,
  WindowBoundsChangeEvent,
  WindowBoundsInfo
} from "./media_screen";
import type {
  AttachmentFileMeta,
  AttachmentReadFileOptions,
  AttachmentReadFileResult,
  AuthorizedDirEntry,
  HttpFetchOptions,
  HttpFetchResult,
  NotificationLevel,
  NotificationSendOptions,
  NotificationSendResult,
  OpenFileDialogOptions,
  OpenFileDialogResult,
  PickDirectoryResult,
  PickSavePathOptions,
  PickSavePathResult,
  SaveFileDialogOptions,
  SaveFileDialogResult,
  SecretMetadata,
  SecretRequestInputOptions,
  SecretRequestInputResult,
  SidecarHostCallReply,
  SidecarHostCallRequest,
  SidecarHostEventMessage,
  SidecarHostEventName,
  SidecarSessionInfo,
  SidecarShutdownMessage,
  SidecarSpawnOptions,
  SidecarStreamEvent,
  SystemPrivilegeStatus,
  ThemeInfo,
  WriteAuthorizedFileOptions,
  WriteAuthorizedFileResult,
  WriteSaveTargetOptions,
  WriteSaveTargetResult
} from "./sidecar_fs";
import type {
  ConfigureHostInputOptions,
  HostClipboardChangedEvent,
  HostEnterEvent,
  HostForwardKey,
  HostInputKeyEvent,
  HostInputMeta,
  HostInputModifiers,
  HostInputSource,
  HostInputSubmitEvent,
  HostLifecycleEvent,
  HostPinnedChangedEvent,
  ObserveAutoHeightOptions,
  OpenPluginWindowOptions,
  PluginPageDeclaration,
  PluginPageShortcutSpec,
  PluginRouteEvent,
  PluginShortcutBinding,
  PluginWindowAnchor,
  PluginWindowInfo,
  PluginWindowMode,
  PluginWindowPerformanceProfile,
  SetHostHeightOptions,
  SetHostInputOptions,
  ShortcutOpenMode,
  SidecarInvokeOptions,
  StandaloneWindowContext
} from "./host_window";

export interface LukitPluginPermissionMap {
  // === P0 基础能力 ===
  "selection.read": { args: SelectionReadOptions | undefined; result: SelectionReadResult };
  "clipboard.read": { args: Record<string, never>; result: { text: string } };
  "clipboard.write": { args: { text: string }; result: { ok: boolean } };
  "clipboard.readImage": {
    args: ImageTransferOptions;
    result: ClipboardImageResult;
  };
  "clipboard.writeImage": {
    args: { frameId?: string; region?: CaptureRegion; base64?: string; dataUrl?: string };
    result: { ok: boolean; width: number; height: number };
  };
  "clipboard.readFiles": {
    args: Record<string, never>;
    result: { files: ClipboardFileEntry[] };
  };
  "clipboard.writeFiles": {
    args: { paths: string[] };
    result: { ok: boolean; count: number };
  };
  "clipboard.writeImageFile": {
    args: {
      frameId?: string;
      region?: CaptureRegion;
      compression?: PngCompression;
      base64?: string;
      dataUrl?: string;
      fileName?: string;
    };
    result: { ok: boolean; path: string; fileName: string; bytesWritten: number };
  };
  "dialog.openFile": {
    args: OpenFileDialogOptions;
    result: OpenFileDialogResult;
  };
  "dialog.saveFile": {
    args: SaveFileDialogOptions;
    result: SaveFileDialogResult;
  };
  "dialog.pickSavePath": {
    args: PickSavePathOptions;
    result: PickSavePathResult;
  };
  "dialog.writeSaveTarget": {
    args: WriteSaveTargetOptions;
    result: WriteSaveTargetResult;
  };
  "shell.openExternal": { args: { url: string }; result: { ok: boolean } };
  "shell.revealInExplorer": { args: { path: string }; result: { ok: boolean } };
  "http.fetch": { args: HttpFetchOptions; result: HttpFetchResult };
  "ui.notify": {
    args: {
      message?: string;
      body?: string;
      title?: string;
      subtitle?: string;
      silent?: boolean;
      tag?: string;
      group?: string;
      level?: NotificationLevel;
      durationMs?: number;
    };
    result: NotificationSendResult;
  };
  "notification.send": {
    args: NotificationSendOptions;
    result: NotificationSendResult;
  };
  "theme.get": { args: Record<string, never>; result: ThemeInfo };

  // === P1 启动器高频与后台能力 ===
  "window.open": { args: OpenPluginWindowOptions; result: PluginWindowInfo };
  "window.prewarm": { args: OpenPluginWindowOptions; result: PluginWindowInfo };
  "window.close": { args: { label?: string }; result: { ok: boolean; closed: number } };
  "window.setBounds": {
    args: {
      label?: string;
      x?: number;
      y?: number;
      width?: number;
      height?: number;
      /** 坐标与尺寸单位：默认 "logical"（逻辑像素），传 "physical" 直接使用物理屏幕像素（适配异构 DPI 多屏贴图） */
      unit?: "logical" | "physical";
    };
    result: PluginWindowInfo;
  };
  "window.getBounds": {
    args: { label?: string };
    result: WindowBoundsInfo;
  };
  "window.setIgnoreCursorEvents": {
    args: { label?: string; ignore: boolean };
    result: { ok: boolean; ignore: boolean };
  };
  "window.startDragging": {
    args: { label?: string };
    result: { ok: boolean };
  };
  "window.setAlwaysOnTop": {
    args: { label?: string; alwaysOnTop: boolean; aboveTaskbar?: boolean };
    result: { ok: boolean; alwaysOnTop: boolean; aboveTaskbar?: boolean };
  };
  "window.showContextMenu": {
    args: {
      items: PluginContextMenuItem[];
      label?: string;
      x?: number;
      y?: number;
    };
    result: { selectedId: string | null };
  };
  "window.setExcludeFromCapture": {
    args: { label?: string; exclude: boolean };
    result: { ok: boolean; exclude: boolean; applied: boolean };
  };
  "window.setOpacity": {
    args: { label?: string; opacity: number };
    result: { ok: boolean; opacity: number };
  };
  "window.postMessage": {
    args: { targetLabel: string; payload?: unknown; from?: string };
    result: { ok: boolean; targetLabel: string };
  };
  "window.list": { args: Record<string, never>; result: { items: PluginWindowInfo[] } };
  "window.hide": {
    args: { label?: string; target?: "main" | "plugin" };
    result: { ok: boolean; target?: "main" | "plugin"; label?: string | null };
  };
  "window.hideAndPaste": {
    args: {
      text?: string;
      frameId?: string;
      region?: CaptureRegion;
      base64?: string;
      dataUrl?: string;
      delayMs?: number;
      keepOpen?: boolean;
    };
    result: { ok: boolean };
  };
  "shortcuts.list": {
    args: Record<string, never>;
    result: { items: PluginShortcutBinding[] };
  };
  "shortcuts.bind": {
    args: {
      shortcut: string;
      featureCode?: string;
      openMode?: ShortcutOpenMode;
    };
    result: {
      ok: boolean;
      target: string;
      shortcut: string;
      featureCode?: string | null;
      openMode?: ShortcutOpenMode | null;
    };
  };
  "shortcuts.unbind": {
    args: {
      featureCode?: string;
      openMode?: ShortcutOpenMode;
      target?: string;
    };
    result: { ok: boolean; target: string };
  };
  "clipboardHistory.list": {
    args: { limit?: number; offset?: number; kind?: "text" | "image" | "files" };
    result: { items: ClipboardHistoryItem[]; total: number };
  };
  "clipboardHistory.search": {
    args: { query: string; limit?: number };
    result: { items: ClipboardHistoryItem[] };
  };
  "clipboardHistory.getImage": {
    args: { id: string; full?: boolean; fileIndex?: number } & ImageTransferOptions;
    result: ClipboardImageResult & { id: string };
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
    result: { ok: boolean; item?: ClipboardHistoryItem };
  };
  "clipboardHistory.paste": {
    args: { id: string };
    result: { ok: boolean };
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
  "screen.listDisplays": {
    args: Record<string, never>;
    result: DisplaysSnapshot;
  };
  "screen.getTaskbarRect": {
    args: Record<string, never>;
    result: TaskbarRectInfo;
  };
  "system.getFullscreenState": {
    args: Record<string, never>;
    result: FullscreenStateInfo;
  };
  "system.getTaskbarAppearance": {
    args: Record<string, never>;
    result: TaskbarAppearanceInfo;
  };
  "system.getPrivilegeStatus": {
    args: Record<string, never>;
    result: SystemPrivilegeStatus;
  };
  "tray.setMenu": {
    args: { items: PluginTrayMenuItem[] };
    result: { ok: boolean; count: number };
  };
  "tray.updateMenuItem": {
    args: PluginTrayMenuPatch | { items: PluginTrayMenuPatch[] };
    result: { ok: boolean; updated: number; changed: boolean };
  };
  "tray.clearMenu": {
    args: Record<string, never>;
    result: { ok: boolean };
  };
  "autostart.getStatus": {
    args: Record<string, never>;
    result: PluginAutostartStatus;
  };
  "autostart.openSettings": {
    args: Record<string, never>;
    result: { ok: boolean };
  };
  "screen.capture": {
    args: ScreenCaptureOptions;
    result: ScreenCaptureResult;
  };
  "screen.getCursor": {
    args: Record<string, never>;
    result: { cursor: { x: number; y: number } | null; cursorDisplayId: string | null };
  };
  "screen.cropFrame": {
    args: { frameId: string; x: number; y: number; width: number; height: number };
    result: {
      frameId: string;
      frameUrl: string;
      width: number;
      height: number;
      format: "raw_rgba";
      mime: string;
      sizeBytes: number;
      frameTotalBytes: number;
    };
  };
  "screen.releaseFrame": {
    args: { frameId?: string; all?: boolean };
    result: { ok: boolean; released: number };
  };
  "screen.listWindows": {
    args: { includeMinimized?: boolean };
    result: { windows: DesktopWindowInfo[] };
  };
  "screen.inspectElementAt": {
    args: { x: number; y: number } & InspectElementOptions;
    result: { element: ElementRectInfo | null };
  };
  "screen.getUiTreeSnapshot": {
    args: UiTreeSnapshotOptions;
    result: UiTreeSnapshotResult;
  };
  "attachment.listFiles": {
    args: Record<string, never>;
    result: { files: AttachmentFileMeta[]; count: number };
  };
  "attachment.stat": {
    args: { path?: string; index?: number };
    result: AttachmentFileMeta;
  };
  "attachment.readFile": {
    args: AttachmentReadFileOptions;
    result: AttachmentReadFileResult;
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
  "sidecar.spawn": {
    args: SidecarSpawnOptions;
    result: SidecarSessionInfo;
  };
  "sidecar.ensure": {
    args: SidecarSpawnOptions;
    result: SidecarSessionInfo;
  };
  "sidecar.send": {
    args: { sessionId: string; data?: string; json?: unknown };
    result: { ok: boolean; sessionId: string };
  };
  "sidecar.kill": {
    args: { sessionId?: string };
    result: { ok: boolean; killed: number };
  };
  "sidecar.list": {
    args: Record<string, never>;
    result: { items: SidecarSessionInfo[] };
  };
  "ocr.getCapabilities": {
    args: Record<string, never>;
    result: OcrCapabilities;
  };
  "ocr.recognize": {
    args: OcrRecognizeOptions;
    result: OcrResult;
  };
  "input.sendWheel": {
    args: { x?: number; y?: number; deltaY: number; deltaX?: number };
    result: { ok: boolean; deltaY: number; deltaX: number };
  };
  "fs.pickDirectory": {
    args: { title?: string };
    result: PickDirectoryResult;
  };
  "fs.listAuthorizedDirs": {
    args: Record<string, never>;
    result: { items: AuthorizedDirEntry[] };
  };
  "fs.revokeDirectory": {
    args: { dirId: string };
    result: { ok: boolean; revoked: boolean };
  };
  "fs.writeAuthorizedFile": {
    args: WriteAuthorizedFileOptions;
    result: WriteAuthorizedFileResult;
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
  "crypto.hash": {
    args: CryptoHashOptions;
    result: CryptoHashResult;
  };
  "crypto.hmac": {
    args: CryptoHmacOptions;
    result: CryptoHmacResult;
  };
  "codec.compress": {
    args: CodecCompressOptions;
    result: CodecTransformResult;
  };
  "codec.decompress": {
    args: CodecDecompressOptions;
    result: CodecTransformResult;
  };
  "shell.exec": {
    args: { command: string; args?: string[] };
    result: { status: number | null; stdout: string; stderr: string };
  };
}

export type LukitAction = keyof LukitPluginPermissionMap;

export interface LukitClientOptions {
  /** 单次调用默认超时（毫秒，0 表示不超时；默认 30000，交互类弹窗不建议设过短） */
  defaultTimeoutMs?: number;
  /** 是否自动监听 Escape 键并通知宿主返回搜索列表（默认 true） */
  bindEscapeKey?: boolean;
}
