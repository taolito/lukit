import type {
  AttachmentReadFileOptions,
  CodecCompressOptions,
  CodecDecompressOptions,
  CryptoHashOptions,
  CryptoHmacOptions,
  InspectElementOptions,
  LukitPluginPermissionMap,
  OcrRecognizeOptions,
  PluginTrayMenuItem,
  PluginTrayMenuPatch,
  ScreenCaptureOptions,
  SecretRequestInputOptions,
  ShortcutOpenMode,
  UiProbeHitTestOptions,
  UiTreeSnapshotOptions,
  WriteAuthorizedFileOptions,
} from "../types/index";
import type { LukitInvokeFn } from "./standalone.js";

export function createMediaNamespaces(invoke: LukitInvokeFn) {
  return {
    storage: {
      writeBlob: (payload: {
        key: string;
        base64?: string;
        dataUrl?: string;
        text?: string;
      }) => invoke("storage.writeBlob", payload),
      readBlob: (key: string) => invoke("storage.readBlob", { key }),
      deleteBlob: (key: string) => invoke("storage.deleteBlob", { key }),
      listBlobs: () => invoke("storage.listBlobs"),
    },

    screen: {
      listDisplays: () => invoke("screen.listDisplays"),
      getCursor: () => invoke("screen.getCursor"),
      getTaskbarRect: () => invoke("screen.getTaskbarRect"),
      capture: (opts?: ScreenCaptureOptions) => invoke("screen.capture", opts),
      /** 原生零拷贝裁剪内存帧并生成新 frameId/frameUrl */
      cropFrame: (opts: {
        frameId: string;
        x: number;
        y: number;
        width: number;
        height: number;
      }) => invoke("screen.cropFrame", opts),
      releaseFrame: (opts?: { frameId?: string; all?: boolean }) =>
        invoke("screen.releaseFrame", opts ?? { all: true }),
      listWindows: (opts?: { includeMinimized?: boolean }) =>
        invoke("screen.listWindows", opts ?? {}),
      inspectElementAt: (x: number, y: number, opts?: InspectElementOptions) =>
        invoke("screen.inspectElementAt", { x, y, ...(opts ?? {}) }),
      /** 一次性批量抓取全屏或指定视口内的可见窗口与 UI 控件树快照（Windows UIA Batch CacheRequest + Win32 回退） */
      getUiTreeSnapshot: (opts?: UiTreeSnapshotOptions) =>
        invoke("screen.getUiTreeSnapshot", opts ?? {}),
    },

    /** 通用宿主 UI 探测服务（常驻 UIA 线程 latest-wins + 内存空间索引 hit-test，需 screen.capture 权限） */
    uiProbe: {
      inspectAt: (x: number, y: number, opts?: InspectElementOptions) =>
        invoke("ui.inspectAt", { x, y, ...(opts ?? {}) }),
      probeSnapshot: (
        opts?: UiTreeSnapshotOptions & { includeNodes?: boolean }
      ) => invoke("ui.probeSnapshot", opts ?? {}),
      hitTest: (x: number, y: number, opts?: UiProbeHitTestOptions) =>
        invoke("ui.hitTest", { x, y, ...(opts ?? {}) }),
      clearSnapshot: () => invoke("ui.clearSnapshot", {}),
    },

    system: {
      setWallpaper: (
        filePath: string,
        fitMode?: "fill" | "fit" | "stretch" | "tile" | "center"
      ) =>
        invoke(
          "system.setWallpaper",
          fitMode ? { filePath, fitMode } : { filePath }
        ),
      getFullscreenState: () => invoke("system.getFullscreenState"),
      getTaskbarAppearance: () => invoke("system.getTaskbarAppearance"),
      getPrivilegeStatus: () => invoke("system.getPrivilegeStatus"),
    },

    tray: {
      setMenu: (items: PluginTrayMenuItem[]) =>
        invoke("tray.setMenu", { items }),
      updateMenuItem: (patch: PluginTrayMenuPatch | PluginTrayMenuPatch[]) =>
        invoke(
          "tray.updateMenuItem",
          Array.isArray(patch) ? { items: patch } : patch
        ),
      clearMenu: () => invoke("tray.clearMenu"),
    },

    autostart: {
      getStatus: () => invoke("autostart.getStatus"),
      openSettings: () => invoke("autostart.openSettings"),
    },

    attachment: {
      listFiles: () => invoke("attachment.listFiles"),
      stat: (opts?: { path?: string; index?: number }) =>
        invoke("attachment.stat", opts),
      readFile: (opts?: AttachmentReadFileOptions) =>
        invoke("attachment.readFile", opts),
    },

    secrets: {
      requestInput: (opts: SecretRequestInputOptions) =>
        invoke("secrets.requestInput", opts),
      list: () => invoke("secrets.list"),
      delete: (key: string) => invoke("secrets.delete", { key }),
      get: (key: string) => invoke("secrets.get", { key }),
    },

    ocr: {
      getCapabilities: () => invoke("ocr.getCapabilities"),
      recognize: (opts: OcrRecognizeOptions) => invoke("ocr.recognize", opts),
    },

    mouse: {
      sendWheel: (opts: {
        x?: number;
        y?: number;
        deltaY: number;
        deltaX?: number;
      }) => invoke("input.sendWheel", opts),
    },

    fs: {
      read: () => invoke("fs.read"),
      write: (data: Record<string, unknown>) => invoke("fs.write", { data }),
      pickDirectory: (title?: string) =>
        invoke("fs.pickDirectory", title ? { title } : {}),
      listAuthorizedDirs: () => invoke("fs.listAuthorizedDirs"),
      revokeDirectory: (dirId: string) =>
        invoke("fs.revokeDirectory", { dirId }),
      writeAuthorizedFile: (opts: WriteAuthorizedFileOptions) =>
        invoke("fs.writeAuthorizedFile", opts),
      grantSiblingScope: (filePath: string, thumbWidth?: number) =>
        invoke(
          "fs.grantSiblingScope",
          thumbWidth ? { filePath, thumbWidth } : { filePath }
        ),
      listDir: (opts: LukitPluginPermissionMap["fs.listDir"]["args"]) =>
        invoke("fs.listDir", opts),
      watchDir: (dirPath: string, extensions?: string[]) =>
        invoke(
          "fs.watchDir",
          extensions ? { dirPath, extensions } : { dirPath }
        ),
      unwatchDir: (dirPath?: string) =>
        invoke("fs.unwatchDir", dirPath ? { dirPath } : {}),
      trashFile: (filePath: string) => invoke("fs.trashFile", { filePath }),
      renameFile: (filePath: string, newName: string) =>
        invoke("fs.renameFile", { filePath, newName }),
      copyFile: (srcPath: string, destPath: string, overwrite?: boolean) =>
        invoke("fs.copyFile", { srcPath, destPath, overwrite }),
      moveFile: (srcPath: string, destPath: string, overwrite?: boolean) =>
        invoke("fs.moveFile", { srcPath, destPath, overwrite }),
    },

    media: {
      getUrls: (filePath: string, thumbWidth?: number) =>
        invoke(
          "media.getUrls",
          thumbWidth ? { filePath, thumbWidth } : { filePath }
        ),
    },

    image: {
      getMetadata: (filePath: string) =>
        invoke("image.getMetadata", { filePath }),
      save: (opts: LukitPluginPermissionMap["image.save"]["args"]) =>
        invoke("image.save", opts),
    },

    fileAssociations: {
      getStatus: () => invoke("fileAssociations.getStatus", {}),
      register: (extensions?: string[]) =>
        invoke("fileAssociations.register", extensions ? { extensions } : {}),
      unregister: () => invoke("fileAssociations.unregister", {}),
      openDefaultApps: () => invoke("fileAssociations.openDefaultApps", {}),
    },

    sync: {
      read: () => invoke("sync.read"),
      write: (data: Record<string, unknown>, secretFields?: string[]) =>
        invoke("sync.write", { data, secretFields }),
      delete: () => invoke("sync.delete"),
      quota: () => invoke("sync.quota"),
    },

    shortcuts: {
      list: () => invoke("shortcuts.list"),
      bind: (opts: {
        shortcut: string;
        featureCode?: string;
        pageId?: string;
        openMode?: ShortcutOpenMode;
      }) => invoke("shortcuts.bind", opts),
      unbind: (opts?: {
        featureCode?: string;
        pageId?: string;
        openMode?: ShortcutOpenMode;
        target?: string;
      }) => invoke("shortcuts.unbind", opts ?? {}),
    },

    crypto: {
      encrypt: (plaintext: string) => invoke("crypto.encrypt", { plaintext }),
      decrypt: (ciphertext: string) =>
        invoke("crypto.decrypt", { ciphertext }),
      /** 跨平台无状态哈希/校验和（md5 / sha1 / sha256 / sha384 / sha512 / crc32），不依赖浏览器 Secure Context */
      hash: (opts: CryptoHashOptions) => invoke("crypto.hash", opts),
      /** 跨平台无状态 HMAC（md5 / sha1 / sha256 / sha384 / sha512），支持 hex / base64 / base64url 输出 */
      hmac: (opts: CryptoHmacOptions) => invoke("crypto.hmac", opts),
    },

    codec: {
      /** 跨平台通用压缩（gzip / deflate / deflate-raw），不依赖 WebView CompressionStream */
      compress: (opts: CodecCompressOptions) => invoke("codec.compress", opts),
      /** 跨平台通用解压（gzip / deflate / deflate-raw，带 Zip Bomb 体积保护） */
      decompress: (opts: CodecDecompressOptions) =>
        invoke("codec.decompress", opts),
    },
  };
}
