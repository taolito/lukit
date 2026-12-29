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
  /** 抓屏时并行探测光标下的初始最深层 UI 元素（无全屏遮罩遮挡，一步命中） */
  includeInitialElement?: boolean;
  /** 配合 includeInitialElement 返回命中元素的可见祖先链 */
  includeAncestors?: boolean;
  /** 配合 includeInitialElement 返回命中元素的可见兄弟节点 */
  includeSiblings?: boolean;
  /** 后台预热宿主内存 UI 空间索引，供遮罩出现后微秒级 hit-test */
  preloadUiSnapshot?: boolean;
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
  /** includeInitialElement=true 时返回的初始光标下元素 */
  initialElement?: ElementRectInfo | null;
  /** 抓屏瞬间的全局物理光标坐标 */
  cursor?: { x: number; y: number } | null;
  /** 是否已触发后台 UI 树空间索引预热 */
  uiSnapshotPreloading?: boolean;
}

export interface DesktopWindowInfo {
  hwnd: string;
  title: string;
  processName: string;
  bounds: DisplayRect;
  zIndex: number;
  isMinimized: boolean;
}

/** `screen.inspectElementAt` 可选扩展参数（向后兼容：未传时保持轻量单元素探测） */
export interface InspectElementOptions {
  /** 是否顺带返回命中元素的可见祖先链矩形（自底向上） */
  includeAncestors?: boolean;
  /** 是否顺带返回同父级（或最近多子项容器）可见兄弟节点矩形 */
  includeSiblings?: boolean;
  /** 最大祖先返回数量（默认 24，上限 64） */
  maxAncestors?: number;
  /** 最大兄弟返回数量（默认 48，上限 128） */
  maxSiblings?: number;
  /** 穿透自身遮罩向下钻取最大深度（默认 24，上限 64） */
  maxDepth?: number;
  /** 单次 UIA 扩展采集时间预算（毫秒，默认 35，上限 150） */
  timeBudgetMs?: number;
  /** 是否走常驻 UIA 线程 latest-wins 单槽队列（默认 true） */
  latestWins?: boolean;
}

/** 祖先链或同级兄弟元素的轻量候选矩形 */
export interface ElementCandidateRect {
  bounds: DisplayRect;
  role?: UiElementRole | string;
  controlTypeId?: number;
  /** 相对命中元素的层级偏移：祖先为 -1/-2/...；兄弟为 0（同父级）或 -1/-2（自动上溯至最近多子项容器） */
  depthOffset: number;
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
  /** 命中元素自身的跨平台归一化语义角色（如 hyperlink / listItem / button / text / group） */
  role?: UiElementRole;
  /** 命中元素自身的平台原生控件类型 ID（Windows 下为 UIA_CONTROLTYPE_ID） */
  controlTypeId?: number;
  /** 可选：从命中元素向上追溯的可见祖先链矩形（仅 includeAncestors=true 时返回） */
  ancestors?: ElementCandidateRect[];
  /** 可选：同父级（或最近多子项容器）的可见兄弟节点矩形（仅 includeSiblings=true 时返回） */
  siblings?: ElementCandidateRect[];
}

/** 跨平台归一化 UI 元素语义角色（Windows UIA / macOS AX / Linux AT-SPI 统一抽象） */
export type UiElementRole =
  | "window"
  | "pane"
  | "group"
  | "document"
  | "button"
  | "splitButton"
  | "checkbox"
  | "radio"
  | "combobox"
  | "edit"
  | "text"
  | "image"
  | "hyperlink"
  | "list"
  | "listItem"
  | "menu"
  | "menuBar"
  | "menuItem"
  | "tab"
  | "tabItem"
  | "toolbar"
  | "tree"
  | "treeItem"
  | "table"
  | "dataGrid"
  | "dataItem"
  | "header"
  | "headerItem"
  | "titleBar"
  | "statusBar"
  | "scrollBar"
  | "slider"
  | "spinner"
  | "progressBar"
  | "calendar"
  | "thumb"
  | "toolTip"
  | "separator"
  | "semanticZoom"
  | "appBar"
  | "custom"
  | "unknown"
  | (string & {});

export interface UiTreeSnapshotOptions {
  /** 可选物理像素裁剪区域；省略时默认覆盖整个虚拟桌面 */
  bounds?: DisplayRect;
  /** 按 Z-Order 最多遍历的可见顶层窗口数（默认 8，范围 1..32） */
  maxWindows?: number;
  /** 单窗口最大遍历深度（默认 8，范围 1..20） */
  maxDepth?: number;
  /** 全局最大返回节点数（默认 1200，范围 64..5000） */
  maxNodes?: number;
  /** 硬性耗时预算（毫秒，默认 120，范围 20..2000），超时后优雅截断 */
  timeoutMs?: number;
  /** 是否附带可访问性名称 name 与类名 className（默认 false 以降低体积与耗时） */
  includeNames?: boolean;
  /** 是否包含离屏节点（默认 false） */
  includeOffscreen?: boolean;
  /** 最小子元素宽高（物理像素，默认 4，范围 1..64） */
  minSize?: number;
  /** 是否纳入任务栏（默认 true） */
  includeTaskbar?: boolean;
}

export interface UiTreeNode {
  id: number;
  /** 父节点在 nodes 中的下标；顶层窗口根节点为 -1 */
  parentIdx: number;
  /** 所属窗口在 windows 中的下标（即 Z-Order，0 为最前） */
  windowIdx: number;
  /** 相对窗口根节点的深度（0 为窗口自身） */
  depth: number;
  /** 物理屏幕坐标矩形（已裁剪至父窗口与 viewport 范围内） */
  bounds: DisplayRect;
  /** 跨平台归一化语义角色 */
  role: UiElementRole;
  /** 平台原生控件类型 ID（Windows 下为 UIA_CONTROLTYPE_ID） */
  controlTypeId?: number;
  name?: string;
  className?: string;
}

export interface UiTreeSnapshotResult {
  platform: "windows" | "macos" | "linux" | string;
  /** 数据来源："uia" | "win32" | "unsupported" */
  source: "uia" | "win32" | "unsupported" | string;
  elapsedMs: number;
  truncated: boolean;
  viewport: DisplayRect;
  windows: DesktopWindowInfo[];
  nodes: UiTreeNode[];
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
  /** 识别行置信度（0~1，系统 WinRT 引擎不提供） */
  confidence?: number;
  words: OcrWord[];
}

export type OcrEngineId = "auto" | "rapidocr" | "system" | string;

export interface OcrEngineInfo {
  id: OcrEngineId;
  label: string;
  kind: "sidecar" | "system" | string;
  installed: boolean;
  ready: boolean;
  version?: string;
  modelId?: string;
  /** 是否建议调用方做前置放大/反色预处理（WinRT=true，RapidOCR/PP-OCR=false） */
  needsPreprocessing: boolean;
  supportsWordBoxes: boolean;
  supportsMultiLanguage: boolean;
}

export interface OcrCapabilities {
  /** 当前实际生效的主引擎 ID（"rapidocr" | "system" | "none"） */
  activeEngine: OcrEngineId;
  /** 用户配置的引擎策略（"auto" | "rapidocr" | "system"） */
  configuredProvider: OcrEngineId;
  /** 当前激活的高精度模型 ID（仅 Sidecar 就绪时存在） */
  activeModelId?: string;
  /** 当前主引擎是否需要插件在识别前做放大/反色预处理 */
  needsPreprocessing: boolean;
  /** OCR Sidecar 空闲自动退出超时（秒） */
  idleTimeoutSeconds: number;
  /** OCR Sidecar 当前是否处于常驻运行状态 */
  sidecarRunning: boolean;
  availableEngines: OcrEngineInfo[];
}

export interface OcrRecognizeOptions {
  /** 来自 screen.capture({ encoding: "frame" }) 的零拷贝帧 ID（推荐） */
  frameId?: string;
  /** 已授权的本地图片路径（支持多格式解码，配合 region 可原生裁剪识别） */
  filePath?: string;
  /** 配合 frameId 或 filePath 使用：在宿主 Rust 侧直接裁剪子区域，跳过额外 IPC 往返 */
  region?: CaptureRegion;
  /** 来自插件私有 Blob 存储的键名（需同时声明 storage.read） */
  blobKey?: string;
  base64?: string;
  dataUrl?: string;
  /** 可选 BCP-47 语言标签（如 "zh-Hans-CN"、"en-US"、"ja"），默认使用系统语言列表 */
  lang?: string;
  /** 单次调用可选覆盖引擎策略："auto" | "rapidocr" | "system" */
  engine?: OcrEngineId;
  /** 是否跳过 180° 方向分类（默认跟随宿主配置，桌面截图建议 true） */
  skipCls?: boolean;
  /** 是否返回逐词坐标框（默认 true） */
  returnWordBox?: boolean;
}

export interface OcrResult {
  text: string;
  language: string;
  textAngle: number | null;
  width: number;
  height: number;
  /** 实际执行本次识别的引擎标识（如 "rapidocr" | "system"） */
  engine: OcrEngineId;
  /** 整图平均置信度（0~1，系统 WinRT 引擎不提供） */
  confidence?: number;
  /** 本次识别耗时（毫秒） */
  elapsedMs: number;
  lines: OcrLine[];
}

export interface UiProbeSnapshotMeta {
  snapshotId: string;
  nodeCount: number;
  windowCount: number;
  elapsedMs: number;
  source: "uia" | "win32" | "unsupported" | string;
  truncated: boolean;
  snapshot?: UiTreeSnapshotResult;
}

export interface UiProbeHitTestOptions extends InspectElementOptions {
  /** 最大祖先返回数量（默认 12，上限 32） */
  maxAncestors?: number;
  /** 内存索引未命中或命中粗粒度容器时是否回退到常驻 UIA 线程实时探测（默认 true） */
  fallbackToUia?: boolean;
  /** fallbackToUia 的兼容别名 */
  fallbackToLive?: boolean;
}

export interface UiProbeHitTestResult {
  element: ElementRectInfo | null;
  source: "snapshot" | "uia" | "miss" | string;
  snapshotId?: string;
}
