export interface FileDialogFilter {
  name: string;
  extensions: string[];
}

/** 统一图片 IPC 编码策略（减少大体积截图/图片的 IPC 冗余传输） */
export type ImageEncoding = "dataUrl" | "base64" | "both" | "frame" | "none";

/** 截屏输出像素格式：png（默认）| raw_rgba（跳过 PNG 压缩，适合 4K/多屏零延迟上屏） */
export type ScreenCaptureFormat = "png" | "raw_rgba";

/** PNG 编码压缩策略：fast（默认，5-10x 更快）| balanced | high */
export type PngCompression = "fast" | "balanced" | "high";

export interface ImageTransferOptions {
  /** 返回编码格式：dataUrl | base64 | both | none（配合 saveToBlob 时默认 none） */
  encoding?: ImageEncoding;
  /** 将原始图片字节直接原子写入插件私有 Blob 存储（需声明 storage.write 权限），跳过大体积 Base64 IPC 往返 */
  saveToBlob?: string;
}

export interface ClipboardImageResult {
  width: number;
  height: number;
  mime?: string;
  sizeBytes?: number;
  base64?: string;
  dataUrl?: string;
  /** 若调用时指定了 saveToBlob，则返回已写入的 Blob 键名与当前总用量 */
  blobKey?: string;
  blobTotalBytes?: number;
}

export interface ClipboardFileEntry {
  path: string;
  name: string;
  ext: string;
  isDir: boolean;
  size?: number | null;
}

export interface ClipboardHistoryItem {
  id: string;
  kind: "text" | "image" | "files";
  contentHash: string;
  text?: string | null;
  preview: string;
  imageFile?: string | null;
  thumbFile?: string | null;
  width?: number | null;
  height?: number | null;
  files?: ClipboardFileEntry[];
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

export interface DisplayRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DisplayInfo {
  id: string;
  name?: string | null;
  isPrimary: boolean;
  isCursor: boolean;
  bounds: DisplayRect;
  workArea: DisplayRect;
  scaleFactor: number;
}

export interface DisplaysSnapshot {
  cursor: { x: number; y: number } | null;
  cursorDisplayId: string | null;
  virtualBounds: DisplayRect;
  displays: DisplayInfo[];
}

export type ScreenCaptureTarget = "cursor" | "primary" | "virtual" | "display";

export interface ScreenCaptureOptions extends ImageTransferOptions {
  /** 截图前自动隐藏 Lukit 主窗口（默认 true；若主窗口原本已隐藏则 0ms 跳过等待） */
  hideWindow?: boolean;
  /** 截图完成后自动恢复 Lukit 主窗口（默认 true，仅在截图前确实可见时恢复） */
  restoreWindow?: boolean;
  /** 隐藏主窗口后等待桌面合成器刷新的最小余量（毫秒，默认 40，范围 0..1000） */
  hideDelayMs?: number;
  /** PNG 编码压缩策略：fast（默认，适合 4K/多屏实时截图）| balanced | high */
  compression?: PngCompression;
  /** 交互式选区截图（macOS 原生支持） */
  interactive?: boolean;
  /** 截屏目标策略：cursor（默认，光标所在屏）| primary | virtual（全虚拟桌面）| display */
  target?: ScreenCaptureTarget;
  /** 指定目标显示器 ID（来自 screen.listDisplays） */
  displayId?: string;
  /** 指定截屏区域（虚拟桌面物理像素坐标，支持负坐标副屏） */
  region?: CaptureRegion;
  /** 像素格式：png（默认）| raw_rgba（跳过 PNG 编码，默认走 encoding: "frame" 零拷贝通道） */
  format?: ScreenCaptureFormat;
}

export interface WindowBoundsInfo {
  label: string;
  visible: boolean;
  scaleFactor: number;
  x: number;
  y: number;
  width: number;
  height: number;
  physicalX: number;
  physicalY: number;
  physicalWidth: number;
  physicalHeight: number;
}

export interface WindowBoundsChangeEvent extends WindowBoundsInfo {
  reason: "moved" | "resized";
}

export interface FullscreenStateInfo {
  fullscreen: boolean;
  state: string;
  supported: boolean;
}

export interface TaskbarAppearanceInfo {
  supported: boolean;
  taskbarTheme: "dark" | "light" | string;
  appsTheme: "dark" | "light" | string;
  transparencyEnabled: boolean;
  accentOnTaskbar: boolean;
  accentColor: string | null;
}

export interface DisplayChangeEvent {
  reason: "display-change" | "dpi-change" | "setting-change" | string;
}

export interface PowerEventInfo {
  event: "suspend" | "resume" | "power-status-change" | string;
}

export type SidecarRestartPolicy = "never" | "on-failure";

export interface TaskbarRectBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface TaskbarRectInfo {
  supported: boolean;
  found: boolean;
  edge: "bottom" | "top" | "left" | "right" | string;
  autoHide: boolean;
  scaleFactor: number;
  bounds: TaskbarRectBox | null;
  physicalBounds: TaskbarRectBox | null;
  trayNotifyBounds: TaskbarRectBox | null;
  physicalTrayNotifyBounds: TaskbarRectBox | null;
  suggestedOverlayBounds: TaskbarRectBox | null;
}

export interface PluginTrayMenuItem {
  id: string;
  label?: string;
  enabled?: boolean;
  checked?: boolean;
  separator?: boolean;
  /** 嵌套子菜单（最多支持 3 级，每级最多 16 项） */
  submenu?: PluginTrayMenuItem[];
}

export interface PluginTrayMenuPatch {
  id: string;
  label?: string;
  enabled?: boolean;
  checked?: boolean;
}

export interface PluginContextMenuItem extends PluginTrayMenuItem {}

export interface TrayMenuClickEvent {
  pluginId: string | null;
  itemId: string;
}

export interface PluginAutostartStatus {
  declared: boolean;
  allowed: boolean;
  enabled: boolean;
  mode: string | null;
  pageId: string | null;
  delayMs: number;
}

export interface ScreenCaptureResult extends ClipboardImageResult {
  target?: "cursor" | "primary" | "virtual" | "display" | "region";
  displayId?: string | null;
  scaleFactor?: number;
  bounds?: DisplayRect;
  displays?: DisplayInfo[];
  format?: ScreenCaptureFormat;
  /** encoding: "frame" 时返回的进程内零拷贝帧 ID */
  frameId?: string;
  /** encoding: "frame" 时可直接 fetch() 或 <img src> 读取的本地协议 URL */
  frameUrl?: string;
  /** 当前内存帧缓存总字节数 */
  frameTotalBytes?: number;
}

export interface DesktopWindowInfo {
  hwnd: string;
  title: string;
  processName: string;
  bounds: DisplayRect;
  zIndex: number;
  isMinimized: boolean;
}

export interface ElementRectInfo {
  hwnd: string;
  title: string;
  className: string;
  processName: string;
  bounds: DisplayRect;
  windowBounds: DisplayRect;
  /** 探测来源："uia"（Windows UI Automation）或 "win32"（HWND 子控件回退） */
  source?: "uia" | "win32" | string;
}

export interface PluginWindowMessageEvent {
  pluginId: string | null;
  from: string | null;
  target: string | null;
  payload: unknown;
}

export interface OcrWord {
  text: string;
  bounds: DisplayRect;
}

export interface OcrLine {
  text: string;
  bounds: DisplayRect;
  words: OcrWord[];
}

export interface OcrRecognizeOptions {
  /** 来自 screen.capture({ encoding: "frame" }) 的零拷贝帧 ID（推荐） */
  frameId?: string;
  /** 来自插件私有 Blob 存储的键名（需同时声明 storage.read） */
  blobKey?: string;
  base64?: string;
  dataUrl?: string;
  /** 可选 BCP-47 语言标签（如 "zh-Hans-CN"、"en-US"、"ja"），默认使用系统语言列表 */
  lang?: string;
}

export interface OcrResult {
  text: string;
  language: string;
  textAngle: number | null;
  width: number;
  height: number;
  lines: OcrLine[];
}

