import type { CaptureRegion, FileDialogFilter, PngCompression, SidecarRestartPolicy } from "./media_screen";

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
  /** 配合 frameId 使用：在宿主侧直接裁剪帧内子区域后编码落盘 */
  region?: CaptureRegion;
  /** 配合 frameId（raw_rgba）使用：PNG 编码压缩策略（默认 balanced） */
  compression?: PngCompression;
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
  /** 配合 frameId 使用：在宿主侧直接裁剪帧内子区域后编码落盘 */
  region?: CaptureRegion;
  /** 配合 frameId（raw_rgba）使用：PNG 编码压缩策略（默认 balanced） */
  compression?: PngCompression;
  /** 可选：来自 dialog.pickSavePath 的已授权保存目标令牌（传入时跳过再次弹窗直接写入） */
  saveToken?: string;
  /** 配合 saveToken 使用：写入后是否保留令牌供后续覆盖写入（默认 false，一次性消费） */
  keepToken?: boolean;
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

export interface PickSavePathOptions {
  title?: string;
  defaultName?: string;
  filters?: FileDialogFilter[];
}

export interface PickSavePathResult {
  canceled: boolean;
  /** 一次性插件隔离保存目标令牌（10 分钟有效），供 dialog.writeSaveTarget 安全落盘 */
  saveToken?: string;
  path?: string;
  fileName?: string;
}

export interface WriteSaveTargetOptions {
  /** 来自 dialog.pickSavePath 的保存目标令牌 */
  saveToken: string;
  /** 写入后是否保留令牌供后续覆盖写入（默认 false，一次性消费） */
  keepToken?: boolean;
  /** 零拷贝截屏帧 ID（可配合 region 与 compression） */
  frameId?: string;
  region?: CaptureRegion;
  compression?: PngCompression;
  base64?: string;
  dataUrl?: string;
  text?: string;
}

export interface WriteSaveTargetResult {
  ok: boolean;
  path: string;
  fileName: string;
  bytesWritten: number;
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
