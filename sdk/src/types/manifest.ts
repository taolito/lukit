import type {
  OpenPluginWindowOptions,
  PluginFeatureEntryMode,
  PluginHeadlessActionSpec,
  PluginLifecycleMode,
  PluginPageDeclaration,
} from "./host_window";

/** 插件功能对任意文本的低优先级兜底匹配规则（over） */
export interface PluginOverMatchRule {
  minLength?: number;
  maxLength?: number;
  exclude?: string | string[];
  include?: string | string[];
  label?: string;
}

/** 插件功能对文件/目录附件的声明式匹配规则 */
export interface PluginFileMatchRule {
  fileType?: "file" | "directory" | "any";
  extensions?: string[];
  regex?: string;
  minLength?: number;
  maxLength?: number;
}

/** 0-WebView 插件自定义搜索行内预览声明（Kind A 本地索引 / Kind B 无头 Sidecar 实时求值） */
export interface PluginInlineProviderSpec {
  kind: "index" | "sidecar";
  sidecarMethod?: string;
  trigger?: "regex" | "prefix" | "over";
  minQueryLen?: number;
  debounceMs?: number;
  timeoutMs?: number;
  maxItems?: number;
  idleTimeoutSecs?: number;
}

/** 插件单个功能入口声明 */
export interface PluginFeature {
  code: string;
  explain: string;
  cmds?: string[];
  regexCmds?: string[];
  over?: boolean | PluginOverMatchRule | PluginOverMatchRule[];
  fileCmds?: PluginFileMatchRule[];
  imageCmd?: boolean;
  matchPluginName?: boolean;
  windowMode?: OpenPluginWindowOptions;
  entryMode?: PluginFeatureEntryMode;
  windowPageId?: string;
  headlessAction?: PluginHeadlessActionSpec;
  inlineProvider?: PluginInlineProviderSpec;
  suggestedShortcut?: string;
}

export interface PluginSettingOption {
  label: string;
  value: string;
}

/** 宿主自动渲染的声明式设置表单字段 */
export interface PluginSettingField {
  key: string;
  label: string;
  type: "text" | "password" | "textarea" | "number" | "boolean" | "select";
  description?: string;
  placeholder?: string;
  defaultValue?: unknown;
  sync?: boolean;
  secret?: boolean;
  options?: PluginSettingOption[];
}

/** 插件受控 Sidecar 原生子进程声明 */
export interface PluginSidecarSpec {
  entry?: string;
  entries?: Record<string, string>;
  timeoutMs?: number;
  singleton?: boolean;
  events?: string[];
}

/** 插件随宿主静默自启动能力声明（需用户在设置或任务管理器中显式开启） */
export interface PluginAutostartSpec {
  allow: boolean;
  mode?: "window" | "sidecar";
  pageId?: string;
  delayMs?: number;
  args?: string[];
  restartPolicy?: "never" | "on-failure";
}

/** 插件声明的系统文件关联条目 */
export interface PluginFileAssociation {
  extensions: string[];
  label?: string;
  mimeTypes?: string[];
  featureCode?: string;
  windowId?: string;
  defaultHandler?: boolean;
}

/** Lukit 插件权限字面量（保留 `(string & {})` 以兼容新版本宿主扩展权限） */
export type LukitPermission =
  | "attachment.read"
  | "clipboard.read"
  | "clipboard.readImage"
  | "clipboard.write"
  | "clipboard.writeImage"
  | "clipboardHistory.read"
  | "clipboardHistory.write"
  | "crypto"
  | "dialog.openFile"
  | "dialog.saveFile"
  | "fs.read"
  | "fs.trash"
  | "fs.write"
  | "http.fetch"
  | "input.simulate"
  | "media.read"
  | "notification.send"
  | "ocr.read"
  | "runtime.invoke"
  | "screen.capture"
  | "search.inline"
  | "secrets.manage"
  | "secrets.read"
  | "secrets.use"
  | "selection.read"
  | "shell.exec"
  | "shell.open"
  | "shell.openExternal"
  | "shell.revealInExplorer"
  | "sidecar.exec"
  | "storage.read"
  | "storage.write"
  | "sync.read"
  | "sync.write"
  | "system.fileAssociation"
  | "system.settings"
  | "system.wallpaper"
  | "tray.menu"
  | "window.create"
  | "window.hideAndPaste"
  | "window.overlay"
  | `http.fetch:${string}`
  | `shell.exec:${string}`
  | `runtime.${string}`
  | (string & {});

/** Lukit 插件 `manifest.json` 完整声明契约 */
export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  description?: string;
  detailDescription?: string;
  author?: string;
  entry?: string;
  styles?: string;
  icon?: string;
  placeholder?: string;
  screenshots?: string[];
  highlights?: string[];
  permissions?: LukitPermission[];
  runtimes?: string[];
  features?: PluginFeature[];
  pages?: PluginPageDeclaration[];
  settingsSchema?: PluginSettingField[];
  settingsEntry?: string;
  sidecar?: PluginSidecarSpec;
  windowMode?: OpenPluginWindowOptions;
  entryMode?: PluginFeatureEntryMode;
  windowPageId?: string;
  autostart?: PluginAutostartSpec;
  fileAssociations?: PluginFileAssociation[];
  suggestedShortcut?: string;
  seedInputFromAttachment?: "none" | "text" | "all";
  lifecycle?: PluginLifecycleMode;
  minHostVersion?: string;
}
