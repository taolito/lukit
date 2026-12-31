import type { AttachmentFileMeta, ThemeInfo } from "./sidecar_fs";
import type { DisplayInfo, DisplayRect } from "./media_screen";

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

/** 宿主设置面板修改插件声明式配置后推送的实时变更事件（lukit:settings-changed） */
export interface HostSettingsChangedEvent {
  pluginId: string;
  values: Record<string, unknown>;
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
  /** 失焦自动隐藏或关闭（进入系统任务栏的窗口 skipTaskbar: false 时固定不生效，需按 Esc 或显式关闭） */
  hideOnBlur?: boolean;
  hideMainWindow?: boolean;
  decorations?: boolean;
  resizable?: boolean;
  /** 是否隐藏任务栏图标（默认 true；须在 manifest.json 的 windowMode 中显式声明 skipTaskbar: false 方可进入系统任务栏） */
  skipTaskbar?: boolean;
  /** 任务栏分组策略（仅当 manifest.json 显式声明 skipTaskbar: false 时生效）："plugin"（默认按插件独立分组）| "window"（按窗口实例独立）| "host"（并入宿主分组）| 自定义分组标识 */
  taskbarGroup?: PluginWindowTaskbarGroup;
  /** 任务栏与窗口自定义图标（插件包内相对路径，支持 .png / .ico；省略时回退至 manifest.icon 或插件默认图标） */
  taskbarIcon?: string;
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
  /** 透传给独立窗口的任意 JSON 参数对象（v0.2.23+；随 lukit:enter 内存直传，冷/热启动均免落盘） */
  params?: unknown;
}

/** 进入系统任务栏时的分组策略（v0.2.59+） */
export type PluginWindowTaskbarGroup =
  | "plugin"
  | "window"
  | "host"
  | (string & {});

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

/** 独立窗口动态可交互区域矩形（区域内正常响应渲染与鼠标事件，区域外透明穿透给底层应用） */
export interface WindowHitTestRect {
  /** 相对当前独立窗口左上角的 X 坐标 */
  x: number;
  /** 相对当前独立窗口左上角的 Y 坐标 */
  y: number;
  width: number;
  height: number;
  /** 可选圆角半径，用于贴合圆角窗口边缘 */
  radius?: number;
}

export interface SetHitTestRectsOptions {
  /** 目标独立窗口标签（省略时默认当前窗口） */
  label?: string;
  /** 坐标空间：默认 "logical"（CSS 逻辑像素，宿主自动按当前显示器 DPI 换算） */
  coordinateSpace?: "logical" | "physical";
}

export interface StandaloneWindowContext {
  standalone: boolean;
  pluginId?: string;
  featureCode?: string;
  label?: string;
  mode?: PluginWindowMode;
  params?: unknown;
}

export interface SidecarInvokeOptions {
  method: string;
  params?: Record<string, unknown>;
}

/** 插件内嵌生命周期声明："warm"（默认，短时保活并按空闲 TTL 自动释放）| "ephemeral"（用完即走，退出立即卸载） */
export type PluginLifecycleMode = "warm" | "ephemeral";

/** 功能入口承载模式："inline"（默认宿主主窗内嵌）| "window"（直开独立窗口，跳过内嵌 iframe 挂载）| "headless"（0-WebView 无头直执行 Sidecar RPC） */
export type PluginFeatureEntryMode = "inline" | "window" | "headless";

/** 无头功能直执行声明（entryMode="headless" 时跳过 WebView/iframe，直接执行一次性 Sidecar RPC 并可选复制结果） */
export interface PluginHeadlessActionSpec {
  /** 目标 Sidecar JSON-RPC 方法名 */
  sidecarMethod: string;
  /** 透传给 Sidecar 的静态参数对象 */
  params?: Record<string, unknown>;
  /** 可选：从返回结果中提取指定字段（传 "." 表示根字符串）写入系统剪贴板 */
  copyField?: string;
}

/** 搜索结果行内即时预览（选中/回车可直接复制 copyValue，无需进入插件界面） */
export interface InlinePreview {
  text: string;
  copyValue: string;
  badge?: string | null;
  action?: "copy" | "open-plugin" | "headless" | null;
  pluginId?: string | null;
  featureCode?: string | null;
  params?: unknown;
}

/** `search.setInlineItems` 推送的 Kind A 本地行内预览索引条目 */
export interface PluginInlineIndexItem {
  id: string;
  title: string;
  subtitle?: string;
  keywords?: string[];
  copyValue: string;
  badge?: string | null;
  action?: "copy" | "open-plugin" | "headless";
  featureCode?: string;
  params?: unknown;
}

/** `host.getCapabilities` 返回的宿主版本、协议版本与支持能力清单 */
export interface HostCapabilities {
  hostVersion: string;
  protocolVersion: number;
  platform: string;
  arch: string;
  features: string[];
  actions: string[];
  runtimeCapabilities: string[];
}

/** 跨插件动作接力参数（可直达指定 targetPluginId 或交回主搜索框由用户挑选承接插件） */
export interface HostHandoffOptions {
  kind?: "text" | "image" | "files";
  text?: string;
  frameId?: string;
  region?: { x: number; y: number; width: number; height: number };
  dataUrl?: string;
  base64?: string;
  paths?: string[];
  targetPluginId?: string;
  featureCode?: string;
  route?: string;
  params?: unknown;
  closeSelf?: boolean;
  label?: string;
}

export interface HostHandoffResult {
  ok: boolean;
  kind: "text" | "image" | "files";
  targetPluginId?: string | null;
}

export interface RuntimePackageSummary {
  id: string;
  category: string;
  version: string;
  dir: string;
  entryBinaryPath?: string | null;
  installedAtMs: number;
  meta: unknown;
}

export interface RuntimeCapabilityStatus {
  capability: string;
  runtimeCategory: string;
  modelCategory: string;
  ready: boolean;
  installedRuntimes: RuntimePackageSummary[];
  installedModels: RuntimePackageSummary[];
}

/** `runtime.invoke` 调用宿主共享本地 AI / 二进制运行时能力的参数 */
export interface RuntimeInvokeOptions {
  /** 运行时能力标识（如 "ocr" / "tts" / "stt" / "llm" / "embedding" / "asr"） */
  capability: string;
  /** 目标运行时 RPC 方法名 */
  method: string;
  /** 透传给运行时的调用参数 */
  params?: Record<string, unknown>;
  /** 可选：指定已安装的运行时包 ID */
  runtimeId?: string;
  /** 可选：指定已安装的模型包 ID */
  modelId?: string;
  /** 可选：运行时常驻进程空闲自动回收超时（秒） */
  idleTimeoutSecs?: number;
  /** 可选：单次 RPC 超时时间（毫秒，默认 30000，范围 1000..180000） */
  timeoutMs?: number;
}
