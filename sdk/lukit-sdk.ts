/**
 * @taolito/lukit-plugin-sdk — Lukit 沙箱插件客户端 SDK（TypeScript）
 *
 * 零外部依赖，封装与 Lukit 宿主（PluginHostView + Rust 权限网关）之间的
 * postMessage 通信协议，完整覆盖 P0 / P1 / P2-P3 全部宿主能力。
 */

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

export interface AuthorizedDirEntry {
  dirId: string;
  path: string;
  name: string;
  createdAt: number;
}

export interface PickDirectoryResult {
  canceled: boolean;
  dirId?: string;
  path?: string;
  name?: string;
  createdAt?: number;
}

export interface WriteAuthorizedFileOptions {
  dirId: string;
  fileName: string;
  /** 直接将零拷贝截屏帧编码/落盘（推荐） */
  frameId?: string;
  base64?: string;
  dataUrl?: string;
  text?: string;
  /** 同名文件是否覆盖（默认 false，自动追加 _1/_2 后缀防覆盖） */
  overwrite?: boolean;
}

export interface WriteAuthorizedFileResult {
  ok: boolean;
  path: string;
  fileName: string;
  bytesWritten: number;
}

/** Sidecar 可订阅的宿主系统事件名称（v0.2.21+） */
export type SidecarHostEventName =
  | "*"
  | "theme-changed"
  | "power-event"
  | "display-changed"
  | "fullscreen-changed"
  | "tray-menu-click";

/** 宿主通过 stdin 向订阅事件的长驻 Sidecar 推送的标准 JSON-Line 帧 */
export interface SidecarHostEventMessage {
  protocolVersion: 2;
  type: "lukit:host-event";
  event: Exclude<SidecarHostEventName, "*">;
  payload: Record<string, unknown>;
}

/** 宿主在优雅退出 Sidecar 前通过 stdin 发送的退出通知帧（随后关闭 stdin 触发 EOF） */
export interface SidecarShutdownMessage {
  protocolVersion: 2;
  type: "lukit:shutdown";
  reason: string;
}

/** Sidecar 在无头（0-WebView）或常驻态通过 stdout 主动调用宿主能力的反向控制帧 */
export interface SidecarHostCallRequest {
  type: "lukit:host-call";
  requestId?: string | number;
  /** 支持 "host.openPlugin" | "host.openSettings" 以及大多数已授权的标准网关 action（如 "notification.send"、"tray.setMenu"） */
  action: string;
  payload?: Record<string, unknown>;
}

/** 宿主对 Sidecar `lukit:host-call` 通过 stdin 回写的标准响应帧 */
export interface SidecarHostCallReply {
  protocolVersion: 2;
  type: "lukit:host-reply";
  requestId?: string | number | null;
  action: string;
  ok: boolean;
  result?: unknown;
  error?: string;
}

/** 宿主进程权限状态（v0.2.21+） */
export interface SystemPrivilegeStatus {
  /** 当前 Lukit 宿主进程是否以管理员 / root 权限运行 */
  elevated: boolean;
  /** 当前操作系统："windows" | "macos" | "linux" 等 */
  platform: string;
  /** 当前权限下是否具备读取底层硬件传感器（如 Windows CPU 核心温度/风扇）的常规条件 */
  canReadHardwareSensors: boolean;
}

export interface SidecarSpawnOptions {
  args?: string[];
  env?: Record<string, string>;
  /** 异常退出时的重启策略："never"（默认）| "on-failure"（指数退避 + 5 分钟 3 次熔断） */
  restartPolicy?: SidecarRestartPolicy;
  /** 运行时额外订阅的宿主系统事件列表（与 manifest.sidecar.events 合并） */
  events?: SidecarHostEventName[];
}

export interface SidecarSessionInfo {
  sessionId: string;
  pid: number;
  startedAtMs: number;
  restartPolicy?: SidecarRestartPolicy;
  restartCount?: number;
  /** 为 true 表示本次调用幂等复用了已存在的活跃会话（singleton 或 sidecar.ensure） */
  reused?: boolean;
}

export interface SidecarStreamEvent {
  pluginId: string | null;
  sessionId: string;
  event: "stdout" | "stderr" | "exit" | "restarting" | "restarted";
  data?: string;
  json?: unknown;
  code?: number | null;
  attempt?: number;
  delayMs?: number;
  pid?: number;
  restartCount?: number;
  circuitBroken?: boolean;
}

export interface AttachmentFileMeta {
  index: number;
  path: string;
  name: string;
  ext: string;
  mime: string;
  size: number;
  isDir: boolean;
  modifiedAtMs: number;
}

export interface AttachmentReadFileOptions {
  /** 指定附件文件路径（必须在当前会话白名单内） */
  path?: string;
  /** 指定附件索引（默认 0） */
  index?: number;
  /** 返回格式：base64（默认）| dataUrl | text */
  readAs?: "base64" | "dataUrl" | "text";
  /** 单次最大读取字节数（默认 20MB，硬上限 50MB） */
  maxBytes?: number;
  /** 可选字节偏移量（用于分片读取） */
  offset?: number;
  /** 可选读取长度（用于分片读取） */
  length?: number;
}

export interface AttachmentReadFileResult extends AttachmentFileMeta {
  offset: number;
  bytesRead: number;
  eof: boolean;
  base64?: string;
  dataUrl?: string;
  text?: string;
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
  /** 零拷贝截屏帧 ID（来自 screen.capture encoding:"frame"，若为 raw_rgba 宿主将自动编码为 PNG 写入） */
  frameId?: string;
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

export type NotificationLevel = "info" | "success" | "warning" | "error";

export interface NotificationSendOptions {
  /** 通知正文（必填，最长 500 字符） */
  body: string;
  /** 通知标题（可选，默认使用当前插件名称） */
  title?: string;
  /** 副标题或来源说明（可选，Windows 显示为 attribution，macOS 显示为 subtitle） */
  subtitle?: string;
  /** 是否静音推送（默认 false） */
  silent?: boolean;
  /** 去重/替换标签（可选，ASCII 字母数字与 -_，最长 16 字符；同插件同 tag 在通知中心覆盖更新） */
  tag?: string;
  /** 分组标识（可选，默认插件 ID） */
  group?: string;
  /** 语义级别：info（默认）| success | warning | error */
  level?: NotificationLevel;
}

export interface NotificationSendResult {
  ok: boolean;
  channel: "os";
  tag?: string | null;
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

export type PluginWindowMode =
  | "fullscreen-overlay"
  | "floating"
  | "custom";

/** 独立窗口运行时性能与内存档位（v0.2.20+）：balanced（默认，显示时 Normal / 隐藏空闲降级 Low）、high（fullscreen-overlay 自动默认，常驻 Normal）、low-memory（常驻 Low，适合轻量常驻挂件） */
export type PluginWindowPerformanceProfile =
  | "balanced"
  | "high"
  | "low-memory";

export type PluginWindowAnchor =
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

export interface PluginPageShortcutSpec {
  /** 是否允许用户在宿主中为该页面绑定全局快捷键（默认 true） */
  allow?: boolean;
  /** 推荐快捷键（例如 "Alt+Shift+V"） */
  suggested?: string;
}

export interface PluginPageDeclaration {
  /** 页面唯一标识（用于快捷键绑定 <pluginId>:<pageId> 与 window.open({ pageId })） */
  id: string;
  /** 页面展示名称 */
  title: string;
  /** 页面承载类型："main"（宿主主界面内嵌）| "window"（独立窗口） */
  kind: "main" | "window";
  /** 是否为默认入口页 */
  default?: boolean;
  /** 可选独立 HTML 入口（覆盖 manifest.entry） */
  entry?: string;
  /** 主界面子页面/Tab 路由标识（如 "/favorites"） */
  route?: string;
  /** 跳转该页面时透传给插件的参数对象 */
  params?: Record<string, unknown>;
  /** 独立窗口规格（kind === "window" 时必填，且需声明 window.create 权限） */
  windowMode?: OpenPluginWindowOptions;
  /** 快捷键绑定策略 */
  shortcut?: PluginPageShortcutSpec;
}

export interface PluginRouteEvent {
  route: string;
  params: Record<string, unknown>;
  pageId?: string;
  enterSeq: number;
}

export interface SetHostInputOptions {
  /** 设置或清空后是否聚焦宿主顶部输入框 */
  focus?: boolean;
  /** 设置后是否全选宿主输入框中的文本 */
  select?: boolean;
  /** 为 true 时抑制宿主将同一值通过 lukit:input 再次回推给当前插件 */
  silent?: boolean;
}

export type HostForwardKey =
  | "ArrowUp"
  | "ArrowDown"
  | "Tab"
  | "PageUp"
  | "PageDown";

export const LUKIT_PROTOCOL_VERSION = 2 as const;

export type HostInputSource =
  | "enter"
  | "user"
  | "attachment-seed"
  | "submit-flush"
  | "host-reset";

export interface HostInputMeta {
  rev: number;
  source: HostInputSource;
  enterSeq: number;
  featureCode: string | null;
  pluginId: string | null;
}

export interface HostEnterEvent {
  protocolVersion: number;
  enterSeq: number;
  pluginId: string;
  featureCode: string;
  name: string;
  version: string;
  route: string | null;
  params: unknown;
  attachment: unknown;
  attachmentSeq: number | null;
  input: {
    value: string;
    rev: number;
    source: HostInputSource;
  };
  theme: ThemeInfo;
  visible: boolean;
  pinned: boolean;
  standalone: boolean;
}

export interface HostLifecycleEvent {
  state: "shown" | "hidden";
  reason: string;
  pinned: boolean;
  enterSeq: number;
  featureCode: string | null;
  pluginId: string | null;
}

export interface HostPinnedChangedEvent {
  pinned: boolean;
  enterSeq: number;
  pluginId: string | null;
}

export interface HostClipboardChangedEvent {
  id: string | null;
  kind: string | null;
  updatedAt: number;
}

export interface HostInputModifiers {
  ctrl: boolean;
  meta: boolean;
  shift: boolean;
  alt: boolean;
}

export interface HostInputSubmitEvent {
  /** 提交时宿主顶部输入框的实时文本 */
  value: string;
  /** 单调递增提交序号 */
  seq: number;
  /** 宿主当前输入框版本号 */
  inputRev: number;
  /** 当前会话进入序号 */
  enterSeq: number;
  /** 提交时的修饰键状态 */
  modifiers: HostInputModifiers;
  featureCode: string | null;
  pluginId: string | null;
  timestamp: number;
}

export interface HostInputKeyEvent {
  /** 命中的转发按键名 */
  key: HostForwardKey | string;
  /** 物理按键 code（如 ArrowDown、Tab） */
  code: string;
  /** 按键发生时宿主顶部输入框的实时文本 */
  value: string;
  /** 宿主当前输入框版本号 */
  inputRev: number;
  /** 当前会话进入序号 */
  enterSeq: number;
  /** 按键发生时的修饰键状态 */
  modifiers: HostInputModifiers;
  /** 是否为长按自动重复事件 */
  repeat: boolean;
  featureCode: string | null;
  pluginId: string | null;
  timestamp: number;
}

export interface ConfigureHostInputOptions {
  /** 宿主推送输入前的防抖时长（毫秒，0 表示实时无防抖，范围 0..2000，null 恢复宿主默认 180ms） */
  debounceMs?: number | null;
  /** 是否在输入法（IME）组合过程中提前推送中间态（默认 false，null 恢复默认） */
  emitDuringComposition?: boolean | null;
  /** 额外向插件转发的顶部搜索框按键白名单（默认 []，null 恢复默认） */
  forwardKeys?: HostForwardKey[] | null;
}

export interface SetHostHeightOptions {
  /** "content"（默认，高度为插件内容区逻辑像素）或 "window"（含顶部搜索栏的总窗口高度） */
  mode?: "content" | "window";
}

export interface ObserveAutoHeightOptions {
  /** 最小内容区高度（逻辑像素，宿主仍会按安全边界兜底） */
  minHeight?: number;
  /** 最大内容区高度（逻辑像素，宿主仍会按安全边界兜底） */
  maxHeight?: number;
  /** 额外底部留白（逻辑像素，默认 0） */
  padding?: number;
}

export interface OpenPluginWindowOptions {
  /** 必须在 manifest.json pages 中声明的独立窗口页面 ID */
  pageId?: string;
  /** 独立窗口模式：fullscreen-overlay / floating / custom（默认） */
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
  /** 占据屏幕工作区宽度的百分比（5..=100，优先于 width） */
  widthPercent?: number;
  /** 占据屏幕工作区高度的百分比（5..=100，优先于 height） */
  heightPercent?: number;
  /** 相对屏幕工作区的九宫格锚点或鼠标位置（cursor） */
  anchor?: PluginWindowAnchor;
  x?: number;
  y?: number;
  /** 相对可用水平空间的百分比位置（0=贴左，50=居中，100=贴右） */
  xPercent?: number;
  /** 相对可用垂直空间的百分比位置（0=贴顶，50=居中，100=贴底） */
  yPercent?: number;
  /** 水平微调偏移（逻辑像素） */
  offsetX?: number;
  /** 垂直微调偏移（逻辑像素） */
  offsetY?: number;
  /** 贴边锚点距离屏幕边缘的内边距（逻辑像素，0..=200） */
  margin?: number;
  transparent?: boolean;
  alwaysOnTop?: boolean;
  /** 是否启用任务栏之上置顶保活（防 Win+D 或点击任务栏时被系统任务栏盖住） */
  aboveTaskbar?: boolean;
  hideOnBlur?: boolean;
  hideMainWindow?: boolean;
  decorations?: boolean;
  resizable?: boolean;
  skipTaskbar?: boolean;
  reusable?: boolean;
  /** 目标显示器策略：cursor（默认）| primary | virtual（全虚拟桌面）| 具体 displayId */
  display?: "cursor" | "primary" | "virtual" | string;
  /** display 的别名，指定目标显示器 ID */
  displayId?: string;
  /** 动态多实例标识（拥有 window.overlay 权限时可同 pageId 多开最多 16 个独立窗口，如多图贴图） */
  instanceId?: string;
  /** 打开/唤起窗口时是否抢占系统焦点（默认 true；false 时无焦点弹出） */
  focus?: boolean;
  /** 是否将该窗口从系统截屏/录屏中排除（需 window.overlay 权限，Windows WDA_EXCLUDEFROMCAPTURE） */
  excludeFromCapture?: boolean;
  /** 是否启用鼠标穿透（需 window.overlay 权限） */
  ignoreCursorEvents?: boolean;
  /** 窗口整体不透明度（0.05..=1.0） */
  opacity?: number;
  /** 独立窗口性能与内存档位（v0.2.20+；省略时 fullscreen-overlay 默认 "high"，其余默认 "balanced"） */
  performanceProfile?: PluginWindowPerformanceProfile;
}

export type ShortcutOpenMode = "window" | "main";

export interface PluginShortcutBinding {
  target: string;
  pluginId: string;
  featureCode?: string | null;
  openMode?: ShortcutOpenMode | null;
  shortcut: string;
}

export interface PluginWindowInfo {
  label: string;
  mode: string;
  visible: boolean;
  width: number;
  height: number;
  x: number;
  y: number;
  scaleFactor?: number;
}

export interface StandaloneWindowContext {
  standalone: boolean;
  pluginId?: string;
  featureCode?: string;
  label?: string;
  mode?: PluginWindowMode;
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
    args: ImageTransferOptions;
    result: ClipboardImageResult;
  };
  "clipboard.writeImage": {
    args: { frameId?: string; base64?: string; dataUrl?: string };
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
    args: { frameId?: string; base64?: string; dataUrl?: string; fileName?: string };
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
    args: { x: number; y: number };
    result: { element: ElementRectInfo | null };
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

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (reason?: unknown) => void;
  timer?: ReturnType<typeof setTimeout>;
}

/**
 * 创建强类型的 Lukit 插件客户端实例。
 */
export function createLukitClient(options: LukitClientOptions = {}) {
  const defaultTimeoutMs = options.defaultTimeoutMs ?? 30_000;
  const bindEscapeKey = options.bindEscapeKey ?? true;

  let seq = 1;
  let clientOpSeq = 1;
  let lastAppliedInputRev = 0;
  let lastEnterEvent: HostEnterEvent | null = null;
  const pending = new Map<number, PendingCall>();
  const enterListeners = new Set<(event: HostEnterEvent) => void>();
  const inputListeners = new Set<(value: string, meta: HostInputMeta) => void>();
  const inputSubmitListeners = new Set<(event: HostInputSubmitEvent) => void>();
  const inputKeyDownListeners = new Set<(event: HostInputKeyEvent) => void>();
  const themeListeners = new Set<(theme: ThemeInfo) => void>();
  const routeListeners = new Set<(event: PluginRouteEvent) => void>();
  const lifecycleListeners = new Set<(event: HostLifecycleEvent) => void>();
  const pinnedListeners = new Set<(event: HostPinnedChangedEvent) => void>();
  const clipboardChangedListeners = new Set<(event: HostClipboardChangedEvent) => void>();
  const windowMessageListeners = new Set<(event: PluginWindowMessageEvent) => void>();
  const sidecarEventListeners = new Set<(event: SidecarStreamEvent) => void>();
  const windowBoundsListeners = new Set<(event: WindowBoundsChangeEvent) => void>();
  const fullscreenListeners = new Set<(event: FullscreenStateInfo) => void>();
  const trayMenuClickListeners = new Set<(event: TrayMenuClickEvent) => void>();
  const displayChangeListeners = new Set<(event: DisplayChangeEvent) => void>();
  const powerEventListeners = new Set<(event: PowerEventInfo) => void>();

  const postToHost = (payload: Record<string, unknown>) => {
    window.parent.postMessage(
      { protocolVersion: LUKIT_PROTOCOL_VERSION, ...payload },
      "*"
    );
  };

  const onMessage = (event: MessageEvent) => {
    if (
      typeof window !== "undefined" &&
      window.parent !== window &&
      event.source !== window.parent
    ) {
      return;
    }
    const msg = event.data;
    if (!msg || typeof msg !== "object") return;

    if (msg.type === "lukit:response" && typeof msg.reqId === "number") {
      const entry = pending.get(msg.reqId);
      if (!entry) return;
      pending.delete(msg.reqId);
      if (entry.timer) clearTimeout(entry.timer);
      if (msg.ok) {
        entry.resolve(msg.data);
      } else {
        entry.reject(new Error(String(msg.error ?? "Lukit host call failed")));
      }
      return;
    }

    if (msg.type === "lukit:enter") {
      const inputObj =
        msg.input && typeof msg.input === "object"
          ? (msg.input as Record<string, unknown>)
          : {};
      const inputRev = typeof inputObj.rev === "number" ? inputObj.rev : 0;
      if (inputRev > lastAppliedInputRev) {
        lastAppliedInputRev = inputRev;
      }
      const themeObj =
        msg.theme && typeof msg.theme === "object"
          ? (msg.theme as Record<string, unknown>)
          : {};
      const enterEvent: HostEnterEvent = {
        protocolVersion:
          typeof msg.protocolVersion === "number"
            ? msg.protocolVersion
            : LUKIT_PROTOCOL_VERSION,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : "",
        featureCode: typeof msg.featureCode === "string" ? msg.featureCode : "",
        name: typeof msg.name === "string" ? msg.name : "",
        version: typeof msg.version === "string" ? msg.version : "",
        route: typeof msg.route === "string" ? msg.route : null,
        params: msg.params ?? null,
        attachment: msg.attachment ?? null,
        attachmentSeq:
          typeof msg.attachmentSeq === "number" ? msg.attachmentSeq : null,
        input: {
          value: typeof inputObj.value === "string" ? inputObj.value : "",
          rev: inputRev,
          source:
            typeof inputObj.source === "string"
              ? (inputObj.source as HostInputSource)
              : "enter",
        },
        theme: {
          theme: themeObj.theme === "light" ? "light" : "dark",
          resolvedTheme: themeObj.resolvedTheme === "light" ? "light" : "dark",
          material: themeObj.material === "acrylic" ? "acrylic" : "mica",
          accent:
            typeof themeObj.accent === "string" ? themeObj.accent : "#68c6f8",
        },
        visible: Boolean(msg.visible),
        pinned: Boolean(msg.pinned),
        standalone: Boolean(msg.standalone),
      };
      lastEnterEvent = enterEvent;
      enterListeners.forEach((fn) => fn(enterEvent));
      return;
    }

    if (msg.type === "lukit:input" && typeof msg.value === "string") {
      const rev = typeof msg.rev === "number" ? msg.rev : 0;
      if (rev > 0 && rev <= lastAppliedInputRev) {
        return;
      }
      if (rev > lastAppliedInputRev) {
        lastAppliedInputRev = rev;
      }
      const meta: HostInputMeta = {
        rev,
        source:
          typeof msg.source === "string"
            ? (msg.source as HostInputSource)
            : "user",
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      inputListeners.forEach((fn) => fn(msg.value, meta));
      return;
    }

    if (msg.type === "lukit:input-submit") {
      const value = typeof msg.value === "string" ? msg.value : "";
      const rawMods =
        msg.modifiers && typeof msg.modifiers === "object"
          ? (msg.modifiers as Record<string, unknown>)
          : {};
      const submitEvent: HostInputSubmitEvent = {
        value,
        seq: typeof msg.seq === "number" ? msg.seq : 0,
        inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        modifiers: {
          ctrl: Boolean(rawMods.ctrl),
          meta: Boolean(rawMods.meta),
          shift: Boolean(rawMods.shift),
          alt: Boolean(rawMods.alt),
        },
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        timestamp:
          typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
      };
      inputSubmitListeners.forEach((fn) => fn(submitEvent));
      return;
    }

    if (msg.type === "lukit:window-message") {
      const wmEvent: PluginWindowMessageEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        from: typeof msg.from === "string" ? msg.from : null,
        target: typeof msg.target === "string" ? msg.target : null,
        payload: msg.payload,
      };
      windowMessageListeners.forEach((fn) => fn(wmEvent));
      return;
    }

    if (msg.type === "lukit:sidecar-event") {
      const scEvent: SidecarStreamEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        sessionId: typeof msg.sessionId === "string" ? msg.sessionId : "",
        event:
          msg.event === "stderr" ||
          msg.event === "exit" ||
          msg.event === "restarting" ||
          msg.event === "restarted"
            ? msg.event
            : "stdout",
        data: typeof msg.data === "string" ? msg.data : undefined,
        json: msg.json,
        code: typeof msg.code === "number" ? msg.code : null,
        attempt: typeof msg.attempt === "number" ? msg.attempt : undefined,
        delayMs: typeof msg.delayMs === "number" ? msg.delayMs : undefined,
        pid: typeof msg.pid === "number" ? msg.pid : undefined,
        restartCount: typeof msg.restartCount === "number" ? msg.restartCount : undefined,
        circuitBroken: typeof msg.circuitBroken === "boolean" ? msg.circuitBroken : undefined,
      };
      sidecarEventListeners.forEach((fn) => fn(scEvent));
      return;
    }

    if (msg.type === "lukit:window-bounds") {
      const boundsEvent: WindowBoundsChangeEvent = {
        label: typeof msg.label === "string" ? msg.label : "",
        visible: Boolean(msg.visible),
        scaleFactor: typeof msg.scaleFactor === "number" ? msg.scaleFactor : 1,
        x: typeof msg.x === "number" ? msg.x : 0,
        y: typeof msg.y === "number" ? msg.y : 0,
        width: typeof msg.width === "number" ? msg.width : 0,
        height: typeof msg.height === "number" ? msg.height : 0,
        physicalX: typeof msg.physicalX === "number" ? msg.physicalX : 0,
        physicalY: typeof msg.physicalY === "number" ? msg.physicalY : 0,
        physicalWidth: typeof msg.physicalWidth === "number" ? msg.physicalWidth : 0,
        physicalHeight: typeof msg.physicalHeight === "number" ? msg.physicalHeight : 0,
        reason: msg.reason === "resized" ? "resized" : "moved",
      };
      windowBoundsListeners.forEach((fn) => fn(boundsEvent));
      return;
    }

    if (msg.type === "lukit:fullscreen-changed") {
      const fsEvent: FullscreenStateInfo = {
        fullscreen: Boolean(msg.fullscreen),
        state: typeof msg.state === "string" ? msg.state : "unknown",
        supported: Boolean(msg.supported),
      };
      fullscreenListeners.forEach((fn) => fn(fsEvent));
      return;
    }

    if (msg.type === "lukit:tray-menu-click") {
      const trayEvent: TrayMenuClickEvent = {
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        itemId: typeof msg.itemId === "string" ? msg.itemId : "",
      };
      trayMenuClickListeners.forEach((fn) => fn(trayEvent));
      return;
    }

    if (msg.type === "lukit:display-changed") {
      const dispEvent: DisplayChangeEvent = {
        reason: typeof msg.reason === "string" ? msg.reason : "display-change",
      };
      displayChangeListeners.forEach((fn) => fn(dispEvent));
      return;
    }

    if (msg.type === "lukit:power-event") {
      const powerEvent: PowerEventInfo = {
        event: typeof msg.event === "string" ? msg.event : "resume",
      };
      powerEventListeners.forEach((fn) => fn(powerEvent));
      return;
    }

    if (msg.type === "lukit:input-keydown" && typeof msg.key === "string") {
      const rawMods =
        msg.modifiers && typeof msg.modifiers === "object"
          ? (msg.modifiers as Record<string, unknown>)
          : {};
      const keyEvent: HostInputKeyEvent = {
        key: msg.key,
        code: typeof msg.code === "string" ? msg.code : "",
        value: typeof msg.value === "string" ? msg.value : "",
        inputRev: typeof msg.inputRev === "number" ? msg.inputRev : 0,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        modifiers: {
          ctrl: Boolean(rawMods.ctrl),
          meta: Boolean(rawMods.meta),
          shift: Boolean(rawMods.shift),
          alt: Boolean(rawMods.alt),
        },
        repeat: Boolean(msg.repeat),
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
        timestamp:
          typeof msg.timestamp === "number" ? msg.timestamp : Date.now(),
      };
      inputKeyDownListeners.forEach((fn) => fn(keyEvent));
      return;
    }

    if (msg.type === "lukit:theme") {
      const theme: ThemeInfo = {
        theme: msg.theme === "light" ? "light" : "dark",
        resolvedTheme: msg.resolvedTheme === "light" ? "light" : "dark",
        material: msg.material === "acrylic" ? "acrylic" : "mica",
        accent: typeof msg.accent === "string" ? msg.accent : "#68c6f8",
      };
      themeListeners.forEach((fn) => fn(theme));
      return;
    }

    if (msg.type === "lukit:route") {
      const params =
        msg.params && typeof msg.params === "object"
          ? (msg.params as Record<string, unknown>)
          : {};
      const routeEvent: PluginRouteEvent = {
        route: typeof msg.route === "string" ? msg.route : "",
        params,
        pageId: typeof params.pageId === "string" ? params.pageId : undefined,
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
      };
      routeListeners.forEach((fn) => fn(routeEvent));
      return;
    }

    if (msg.type === "lukit:lifecycle") {
      const evt: HostLifecycleEvent = {
        state: msg.state === "shown" ? "shown" : "hidden",
        reason: typeof msg.reason === "string" ? msg.reason : "",
        pinned: Boolean(msg.pinned),
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        featureCode:
          typeof msg.featureCode === "string" ? msg.featureCode : null,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      lifecycleListeners.forEach((fn) => fn(evt));
      return;
    }

    if (msg.type === "lukit:pinned-changed") {
      const evt: HostPinnedChangedEvent = {
        pinned: Boolean(msg.pinned),
        enterSeq: typeof msg.enterSeq === "number" ? msg.enterSeq : 0,
        pluginId: typeof msg.pluginId === "string" ? msg.pluginId : null,
      };
      pinnedListeners.forEach((fn) => fn(evt));
      return;
    }

    if (msg.type === "lukit:clipboard-changed") {
      const evt: HostClipboardChangedEvent = {
        id: typeof msg.id === "string" ? msg.id : null,
        kind: typeof msg.kind === "string" ? msg.kind : null,
        updatedAt: typeof msg.updatedAt === "number" ? msg.updatedAt : Date.now(),
      };
      clipboardChangedListeners.forEach((fn) => fn(evt));
    }
  };

  type StandaloneHostWindow = Window & {
    __LUKIT_STANDALONE__?: {
      pluginId?: string;
      featureCode?: string;
      label?: string;
      mode?: PluginWindowMode;
    };
    __lukitNativeInvoke?: (action: string, payload: unknown) => Promise<unknown>;
  };

  const getStandaloneBridge = (): StandaloneHostWindow | null => {
    if (typeof window === "undefined") return null;
    const w = window as StandaloneHostWindow;
    return typeof w.__lukitNativeInvoke === "function" ? w : null;
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      const bridge = getStandaloneBridge();
      if (bridge?.__lukitNativeInvoke) {
        bridge
          .__lukitNativeInvoke("window.close", {
            label: bridge.__LUKIT_STANDALONE__?.label,
          })
          .catch(() => {});
      } else {
        postToHost({ type: "lukit:escape" });
      }
    }
  };

  if (typeof window !== "undefined") {
    window.addEventListener("message", onMessage);
    if (bindEscapeKey) {
      window.addEventListener("keydown", onKeyDown);
    }
  }

  function invoke<K extends LukitAction>(
    action: K,
    payload?: LukitPluginPermissionMap[K]["args"],
    timeoutMs?: number
  ): Promise<LukitPluginPermissionMap[K]["result"]> {
    const bridge = getStandaloneBridge();
    if (bridge?.__lukitNativeInvoke) {
      return bridge.__lukitNativeInvoke(
        action,
        payload ?? {}
      ) as Promise<LukitPluginPermissionMap[K]["result"]>;
    }
    return new Promise((resolve, reject) => {
      const reqId = seq++;
      // 交互式弹窗（文件选择、凭证录入、交互截图）默认不强制超时
      const isInteractive =
        action === "dialog.openFile" ||
        action === "dialog.saveFile" ||
        action === "secrets.requestInput" ||
        action === "screen.capture";
      const effectiveTimeout =
        timeoutMs ?? (isInteractive ? 0 : defaultTimeoutMs);

      const entry: PendingCall = {
        resolve: resolve as (v: unknown) => void,
        reject,
      };
      if (effectiveTimeout > 0) {
        entry.timer = setTimeout(() => {
          pending.delete(reqId);
          reject(new Error(`Lukit invoke timeout (${effectiveTimeout}ms): ${action}`));
        }, effectiveTimeout);
      }
      pending.set(reqId, entry);

      postToHost({
        type: "lukit:invoke",
        reqId,
        action,
        payload: payload ?? {},
      });
    });
  }

  return {
    invoke,

    /** 获取当前运行上下文（停靠 iframe 还是独立窗口） */
    getWindowContext(): StandaloneWindowContext {
      const bridge = getStandaloneBridge();
      if (bridge?.__LUKIT_STANDALONE__) {
        return {
          standalone: true,
          pluginId: bridge.__LUKIT_STANDALONE__.pluginId,
          featureCode: bridge.__LUKIT_STANDALONE__.featureCode,
          label: bridge.__LUKIT_STANDALONE__.label,
          mode: bridge.__LUKIT_STANDALONE__.mode,
        };
      }
      return { standalone: false };
    },

    /** 通知宿主退出当前插件并返回主搜索框（在独立窗口内则关闭当前独立窗口） */
    escape() {
      const bridge = getStandaloneBridge();
      if (bridge?.__lukitNativeInvoke) {
        bridge
          .__lukitNativeInvoke("window.close", {
            label: bridge.__LUKIT_STANDALONE__?.label,
          })
          .catch(() => {});
        return;
      }
      postToHost({ type: "lukit:escape" });
    },

    /** 订阅宿主原子进入/重入事件（lukit:enter），默认回放最近一次已缓存的进入快照 */
    onEnter(
      listener: (event: HostEnterEvent) => void,
      opts?: { replayLatest?: boolean }
    ): () => void {
      enterListeners.add(listener);
      if (opts?.replayLatest !== false && lastEnterEvent !== null) {
        listener(lastEnterEvent);
      }
      return () => enterListeners.delete(listener);
    },

    /** 订阅主搜索框透传给插件的实时输入 */
    onInput(listener: (value: string, meta: HostInputMeta) => void): () => void {
      inputListeners.add(listener);
      return () => inputListeners.delete(listener);
    },

    /** 订阅宿主生命周期可见性变化（lukit:lifecycle） */
    onLifecycle(listener: (event: HostLifecycleEvent) => void): () => void {
      lifecycleListeners.add(listener);
      return () => lifecycleListeners.delete(listener);
    },

    /** 订阅宿主钉住状态变化（lukit:pinned-changed） */
    onPinnedChange(listener: (event: HostPinnedChangedEvent) => void): () => void {
      pinnedListeners.add(listener);
      return () => pinnedListeners.delete(listener);
    },

    /** 订阅系统剪贴板变更推送（需 clipboardHistory.read 权限） */
    onClipboardChange(listener: (event: HostClipboardChangedEvent) => void): () => void {
      clipboardChangedListeners.add(listener);
      return () => clipboardChangedListeners.delete(listener);
    },

    /** 订阅宿主主题（dark/light、mica/acrylic、accent）变化 */
    onThemeChange(listener: (theme: ThemeInfo) => void): () => void {
      themeListeners.add(listener);
      return () => themeListeners.delete(listener);
    },

    /** 订阅宿主通过快捷键或深链下发的页面路由切换事件（lukit:route） */
    onRouteChange(listener: (event: PluginRouteEvent) => void): () => void {
      routeListeners.add(listener);
      return () => routeListeners.delete(listener);
    },

    /** 订阅同插件其他独立窗口通过 window.postMessage 发来的点对点消息 */
    onWindowMessage(listener: (event: PluginWindowMessageEvent) => void): () => void {
      windowMessageListeners.add(listener);
      return () => windowMessageListeners.delete(listener);
    },

    /** 订阅流式长驻 Sidecar 进程推送的 stdout / stderr / exit 事件 */
    onSidecarEvent(listener: (event: SidecarStreamEvent) => void): () => void {
      sidecarEventListeners.add(listener);
      return () => sidecarEventListeners.delete(listener);
    },

    /** 订阅独立窗口位置或尺寸变化事件（用于悬浮窗拖拽后持久化位置） */
    onBoundsChange(listener: (event: WindowBoundsChangeEvent) => void): () => void {
      windowBoundsListeners.add(listener);
      return () => windowBoundsListeners.delete(listener);
    },

    /** 订阅系统全屏应用状态变化事件（全屏游戏/视频/PPT 时自动隐藏悬浮窗） */
    onFullscreenChange(listener: (event: FullscreenStateInfo) => void): () => void {
      fullscreenListeners.add(listener);
      return () => fullscreenListeners.delete(listener);
    },

    /** 订阅插件在 Lukit 系统托盘中挂载的快捷子菜单点击事件 */
    onTrayMenuClick(listener: (event: TrayMenuClickEvent) => void): () => void {
      trayMenuClickListeners.add(listener);
      return () => trayMenuClickListeners.delete(listener);
    },

    /** 订阅显示器拓扑、DPI 或系统主题设置变化事件（用于重算任务栏坐标与深浅色） */
    onDisplayChange(listener: (event: DisplayChangeEvent) => void): () => void {
      displayChangeListeners.add(listener);
      return () => displayChangeListeners.delete(listener);
    },

    /** 订阅系统休眠/唤醒与电源状态变更事件（唤醒时可重置网速基线避免假峰值） */
    onPowerEvent(listener: (event: PowerEventInfo) => void): () => void {
      powerEventListeners.add(listener);
      return () => powerEventListeners.delete(listener);
    },

    /** 双向控制 Lukit 宿主顶部输入框（独立窗口模式下自动安全静默跳过） */
    input: {
      /** 设置宿主顶部输入框内容（传 "" 等价于清空） */
      set(value: string, options?: SetHostInputOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "set",
          value: String(value ?? ""),
          baseRev: lastAppliedInputRev,
          clientOpId: clientOpSeq++,
          focus: Boolean(options?.focus),
          select: Boolean(options?.select),
          silent: Boolean(options?.silent),
        });
      },
      /** 清空宿主顶部输入框内容 */
      clear(options?: Omit<SetHostInputOptions, "select">): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "clear",
          value: "",
          baseRev: lastAppliedInputRev,
          clientOpId: clientOpSeq++,
          focus: Boolean(options?.focus),
          silent: Boolean(options?.silent),
        });
      },
      /** 聚焦宿主顶部输入框（可选全选） */
      focus(options?: { select?: boolean }): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "focus",
          select: Boolean(options?.select),
        });
      },
      /** 使宿主顶部输入框失焦 */
      blur(): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "blur",
        });
      },
      /** 自定义当前插件停靠态下宿主输入框的占位提示（传 null 恢复默认） */
      setPlaceholder(placeholder: string | null): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({
          type: "lukit:input-control",
          action: "set-placeholder",
          placeholder,
        });
      },
      /** 配置当前停靠插件的宿主输入派发策略（防抖时长、IME 组合态过滤） */
      configure(options: ConfigureHostInputOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        const payload: Record<string, unknown> = {
          type: "lukit:input-control",
          action: "configure",
        };
        if (options.debounceMs !== undefined) {
          payload.debounceMs = options.debounceMs;
        }
        if (options.emitDuringComposition !== undefined) {
          payload.emitDuringComposition = options.emitDuringComposition;
        }
        if (options.forwardKeys !== undefined) {
          payload.forwardKeys = options.forwardKeys;
        }
        postToHost(payload);
      },
      /** 订阅宿主顶部输入框实时输入（onInput 的语义化别名） */
      onChange(listener: (value: string, meta: HostInputMeta) => void): () => void {
        inputListeners.add(listener);
        return () => inputListeners.delete(listener);
      },
      /** 订阅宿主顶部输入框按下 Enter（含修饰键）的提交事件 */
      onSubmit(listener: (event: HostInputSubmitEvent) => void): () => void {
        inputSubmitListeners.add(listener);
        return () => inputSubmitListeners.delete(listener);
      },
      /** 订阅宿主顶部输入框按需转发的按键事件（需通过 configure({ forwardKeys }) 声明） */
      onKeyDown(listener: (event: HostInputKeyEvent) => void): () => void {
        inputKeyDownListeners.add(listener);
        return () => inputKeyDownListeners.delete(listener);
      },
    },

    /** 释放监听器（单页插件卸载时调用） */
    dispose() {
      if (typeof window !== "undefined") {
        window.removeEventListener("message", onMessage);
        if (bindEscapeKey) {
          window.removeEventListener("keydown", onKeyDown);
        }
      }
      pending.forEach((entry) => {
        if (entry.timer) clearTimeout(entry.timer);
        entry.reject(new Error("Lukit client disposed"));
      });
      pending.clear();
      lastEnterEvent = null;
      enterListeners.clear();
      inputListeners.clear();
      inputSubmitListeners.clear();
      inputKeyDownListeners.clear();
      themeListeners.clear();
      routeListeners.clear();
      lifecycleListeners.clear();
      pinnedListeners.clear();
      clipboardChangedListeners.clear();
      windowMessageListeners.clear();
      sidecarEventListeners.clear();
      windowBoundsListeners.clear();
      fullscreenListeners.clear();
      trayMenuClickListeners.clear();
      displayChangeListeners.clear();
      powerEventListeners.clear();
    },

    clipboard: {
      read: () => invoke("clipboard.read"),
      write: (text: string) => invoke("clipboard.write", { text }),
      readImage: (opts?: ImageTransferOptions) => invoke("clipboard.readImage", opts),
      writeImage: (payload: { frameId?: string; base64?: string; dataUrl?: string }) =>
        invoke("clipboard.writeImage", payload),
      readFiles: () => invoke("clipboard.readFiles"),
      writeFiles: (paths: string[]) => invoke("clipboard.writeFiles", { paths }),
      /** 将图片（frameId/base64/dataUrl）写入插件临时缓存目录并以文件形式写入系统剪贴板（支持直接粘贴为文件，免目录授权） */
      writeImageFile: (payload: {
        frameId?: string;
        base64?: string;
        dataUrl?: string;
        fileName?: string;
      }) => invoke("clipboard.writeImageFile", payload),
    },

    clipboardHistory: {
      list: (opts?: {
        limit?: number;
        offset?: number;
        kind?: "text" | "image" | "files";
      }) => invoke("clipboardHistory.list", opts),
      search: (query: string, limit?: number) =>
        invoke("clipboardHistory.search", { query, limit }),
      getImage: (
        id: string,
        opts?: { full?: boolean; fileIndex?: number } & ImageTransferOptions
      ) => invoke("clipboardHistory.getImage", { id, ...opts }),
      pin: (id: string, pinned: boolean) =>
        invoke("clipboardHistory.pin", { id, pinned }),
      delete: (id: string) => invoke("clipboardHistory.delete", { id }),
      clear: (includePinned?: boolean) =>
        invoke("clipboardHistory.clear", { includePinned }),
      copy: (id: string) => invoke("clipboardHistory.copy", { id }),
      paste: (id: string) => invoke("clipboardHistory.paste", { id }),
    },

    dialog: {
      openFile: (opts?: OpenFileDialogOptions) => invoke("dialog.openFile", opts),
      saveFile: (opts: SaveFileDialogOptions) => invoke("dialog.saveFile", opts),
    },

    shell: {
      openExternal: (url: string) => invoke("shell.openExternal", { url }),
      revealInExplorer: (path: string) =>
        invoke("shell.revealInExplorer", { path }),
      exec: (command: string, args?: string[]) =>
        invoke("shell.exec", { command, args }),
    },

    http: {
      fetch: (opts: HttpFetchOptions) => invoke("http.fetch", opts),
    },

    ui: {
      notify: (
        message: string,
        optsOrDuration?: number | Omit<NotificationSendOptions, "body">
      ) =>
        invoke(
          "ui.notify",
          typeof optsOrDuration === "number"
            ? { message, durationMs: optsOrDuration }
            : { message, ...(optsOrDuration ?? {}) }
        ),
    },

    notification: {
      send: (opts: NotificationSendOptions) => invoke("notification.send", opts),
    },

    theme: {
      get: () => invoke("theme.get"),
    },

    window: {
      open: (opts?: OpenPluginWindowOptions) => invoke("window.open", opts),
      close: (label?: string) => invoke("window.close", label ? { label } : {}),
      setBounds: (bounds: {
        label?: string;
        x?: number;
        y?: number;
        width?: number;
        height?: number;
        unit?: "logical" | "physical";
      }) => invoke("window.setBounds", bounds),
      getBounds: (label?: string) => invoke("window.getBounds", label ? { label } : {}),
      setIgnoreCursorEvents: (ignore: boolean, label?: string) =>
        invoke("window.setIgnoreCursorEvents", label ? { ignore, label } : { ignore }),
      startDragging: (label?: string) =>
        invoke("window.startDragging", label ? { label } : {}),
      setAlwaysOnTop: (
        alwaysOnTop: boolean,
        labelOrOpts?: string | { label?: string; aboveTaskbar?: boolean }
      ) => {
        if (typeof labelOrOpts === "string") {
          return invoke("window.setAlwaysOnTop", { alwaysOnTop, label: labelOrOpts });
        }
        return invoke("window.setAlwaysOnTop", {
          alwaysOnTop,
          ...(labelOrOpts ?? {}),
        });
      },
      showContextMenu: (
        items: PluginContextMenuItem[],
        opts?: { label?: string; x?: number; y?: number }
      ) => invoke("window.showContextMenu", { items, ...(opts ?? {}) }),
      setExcludeFromCapture: (exclude: boolean, label?: string) =>
        invoke("window.setExcludeFromCapture", label ? { exclude, label } : { exclude }),
      setOpacity: (opacity: number, label?: string) =>
        invoke("window.setOpacity", label ? { opacity, label } : { opacity }),
      postMessage: (targetLabel: string, payload?: unknown, from?: string) =>
        invoke("window.postMessage", {
          targetLabel,
          payload,
          from: from ?? getStandaloneBridge()?.__LUKIT_STANDALONE__?.label,
        }),
      list: () => invoke("window.list"),
      hide: (opts?: string | { label?: string; target?: "main" | "plugin" }) =>
        invoke(
          "window.hide",
          typeof opts === "string"
            ? { label: opts, target: "plugin" }
            : opts ?? {}
        ),
      hideAndPaste: (payload: {
        text?: string;
        frameId?: string;
        base64?: string;
        dataUrl?: string;
        delayMs?: number;
        keepOpen?: boolean;
      }) => invoke("window.hideAndPaste", payload),
      /** 动态调整当前停靠插件的宿主窗口高度（独立窗口模式下自动安全静默跳过） */
      setHeight(height: number, options?: SetHostHeightOptions): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        if (!Number.isFinite(height)) return;
        postToHost({
          type: "lukit:resize",
          height: Math.ceil(height),
          mode: options?.mode === "window" ? "window" : "content",
        });
      },
      /** 恢复当前停靠插件为宿主默认高度 */
      resetHeight(): void {
        if (typeof window === "undefined" || getStandaloneBridge()) return;
        postToHost({ type: "lukit:resize", reset: true });
      },
      /** 自动监听指定容器（默认 document.body）的高度变化并实时同步给宿主窗口 */
      observeAutoHeight(
        target?: HTMLElement | null,
        options?: ObserveAutoHeightOptions
      ): () => void {
        if (
          typeof window === "undefined" ||
          typeof document === "undefined" ||
          getStandaloneBridge()
        ) {
          return () => {};
        }
        const el = target ?? document.body ?? document.documentElement;
        if (!el) return () => {};
        const padding =
          typeof options?.padding === "number" && Number.isFinite(options.padding)
            ? options.padding
            : 0;
        let lastSent: number | null = null;
        const measureAndSend = () => {
          const rectH = el.getBoundingClientRect().height;
          const scrollH = el.scrollHeight;
          let h = Math.max(0, Math.ceil(Math.max(rectH, scrollH) + padding));
          if (
            typeof options?.minHeight === "number" &&
            Number.isFinite(options.minHeight)
          ) {
            h = Math.max(Math.ceil(options.minHeight), h);
          }
          if (
            typeof options?.maxHeight === "number" &&
            Number.isFinite(options.maxHeight)
          ) {
            h = Math.min(Math.ceil(options.maxHeight), h);
          }
          if (
            lastSent !== null &&
            !(h === 0 && lastSent !== 0) &&
            !(lastSent === 0 && h !== 0) &&
            Math.abs(h - lastSent) <= 1
          ) {
            return;
          }
          lastSent = h;
          postToHost({ type: "lukit:resize", height: h, mode: "content" });
        };
        measureAndSend();
        if (typeof ResizeObserver === "undefined") {
          return () => {};
        }
        const ro = new ResizeObserver(() => measureAndSend());
        ro.observe(el);
        return () => ro.disconnect();
      },
    },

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
      cropFrame: (opts: { frameId: string; x: number; y: number; width: number; height: number }) =>
        invoke("screen.cropFrame", opts),
      releaseFrame: (opts?: { frameId?: string; all?: boolean }) =>
        invoke("screen.releaseFrame", opts ?? { all: true }),
      listWindows: (opts?: { includeMinimized?: boolean }) =>
        invoke("screen.listWindows", opts ?? {}),
      inspectElementAt: (x: number, y: number) =>
        invoke("screen.inspectElementAt", { x, y }),
    },

    system: {
      getFullscreenState: () => invoke("system.getFullscreenState"),
      getTaskbarAppearance: () => invoke("system.getTaskbarAppearance"),
      getPrivilegeStatus: () => invoke("system.getPrivilegeStatus"),
    },

    tray: {
      setMenu: (items: PluginTrayMenuItem[]) => invoke("tray.setMenu", { items }),
      updateMenuItem: (patch: PluginTrayMenuPatch | PluginTrayMenuPatch[]) =>
        invoke("tray.updateMenuItem", Array.isArray(patch) ? { items: patch } : patch),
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

    sidecar: {
      invoke: <T = unknown>(method: string, params?: Record<string, unknown>) =>
        invoke("sidecar.invoke", { method, params }) as Promise<T>,
      spawn: (opts?: SidecarSpawnOptions) => invoke("sidecar.spawn", opts ?? {}),
      ensure: (opts?: SidecarSpawnOptions) => invoke("sidecar.ensure", opts ?? {}),
      send: (sessionId: string, payload: string | Record<string, unknown>) =>
        invoke(
          "sidecar.send",
          typeof payload === "string"
            ? { sessionId, data: payload }
            : { sessionId, json: payload }
        ),
      kill: (sessionId?: string) =>
        invoke("sidecar.kill", sessionId ? { sessionId } : {}),
      list: () => invoke("sidecar.list"),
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
        openMode?: ShortcutOpenMode;
      }) => invoke("shortcuts.bind", opts),
      unbind: (opts?: {
        featureCode?: string;
        openMode?: ShortcutOpenMode;
        target?: string;
      }) => invoke("shortcuts.unbind", opts ?? {}),
    },

    crypto: {
      encrypt: (plaintext: string) => invoke("crypto.encrypt", { plaintext }),
      decrypt: (ciphertext: string) => invoke("crypto.decrypt", { ciphertext }),
    },
  };
}

export type LukitClient = ReturnType<typeof createLukitClient>;
