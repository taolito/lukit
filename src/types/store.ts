export type PluginWindowMode =
  | "fullscreen-overlay"
  | "floating"
  | "custom";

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

export interface PluginWindowSpec {
  mode?: PluginWindowMode;
  entry?: string | null;
  width?: number | null;
  height?: number | null;
  widthPercent?: number | null;
  heightPercent?: number | null;
  anchor?: PluginWindowAnchor | string | null;
  x?: number | null;
  y?: number | null;
  xPercent?: number | null;
  yPercent?: number | null;
  offsetX?: number | null;
  offsetY?: number | null;
  margin?: number | null;
  transparent?: boolean | null;
  alwaysOnTop?: boolean | null;
  hideOnBlur?: boolean | null;
  hideMainWindow?: boolean | null;
  decorations?: boolean | null;
  resizable?: boolean | null;
  skipTaskbar?: boolean | null;
  reusable?: boolean | null;
  shadow?: boolean | null;
  focus?: boolean | null;
  excludeFromCapture?: boolean | null;
  ignoreCursorEvents?: boolean | null;
  opacity?: number | null;
  display?: string | null;
}

export interface PluginSettingOption {
  label: string;
  value: string;
}

export interface PluginSettingField {
  key: string;
  label: string;
  type: "text" | "password" | "boolean" | "number" | "select";
  description?: string;
  placeholder?: string;
  defaultValue?: unknown;
  options?: PluginSettingOption[];
  secret?: boolean;
  sync?: boolean;
}

export interface PluginSettingsPayload {
  schema: PluginSettingField[];
  values: Record<string, unknown>;
  secretPreviews: Record<string, string>;
}

export interface StorePluginEntry {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string;
  downloadUrl: string;
  sha256: string;
  permissions: string[];
  category?: string;
  size?: string;
  cmds?: string[];
  regexCmds?: string[];
  features?: InstalledPluginFeatureSummary[];
  detailDescription?: string;
  detailPath?: string | null;
  detailUrl?: string | null;
  iconUrl?: string | null;
  downloads?: number | null;
  listedAt?: string | null;
  publishedAt?: string | null;
  updatedAt?: string | null;
  featured?: boolean;
  screenshots?: string[];
  screenshotThumbs?: string[];
  highlights?: string[];
  homepage?: string | null;
}

export interface StorePluginView extends StorePluginEntry {
  sourceName: string;
  installed: boolean;
  enabled: boolean;
}

export interface StoreFetchError {
  sourceName: string;
  error: string;
}

export interface StoreCatalogResponse {
  plugins: StorePluginView[];
  featured?: string[];
  errors: StoreFetchError[];
}

export interface PluginOverMatchRule {
  minLength?: number | null;
  maxLength?: number | null;
  exclude?: string[];
  include?: string[];
  label?: string | null;
}

export interface PluginFileMatchRule {
  fileType?: string | null;
  extensions?: string[];
  regex?: string | null;
  minLength?: number | null;
  maxLength?: number | null;
}

export interface InstalledPluginFeatureSummary {
  code: string;
  explain: string;
  isMain?: boolean;
  matchPluginName?: boolean;
  cmds: string[];
  regexCmds: string[];
  over?: PluginOverMatchRule[];
  fileCmds?: PluginFileMatchRule[];
  imageCmd?: boolean;
  windowMode?: PluginWindowSpec | null;
  suggestedShortcut?: string | null;
  boundShortcut?: string | null;
}

export interface InstalledPluginPageSummary {
  id: string;
  title: string;
  kind: "main" | "window";
  default: boolean;
  entry?: string | null;
  route?: string | null;
  params?: Record<string, unknown> | null;
  windowMode?: PluginWindowSpec | null;
  allowShortcut: boolean;
  suggestedShortcut?: string | null;
  boundShortcut?: string | null;
}

export interface InstalledPluginSummary {
  id: string;
  name: string;
  version: string;
  description: string;
  detailDescription?: string | null;
  iconUrl?: string | null;
  screenshots?: string[];
  highlights?: string[];
  author: string;
  permissions: string[];
  enabled: boolean;
  featureCount: number;
  cmds?: string[];
  regexCmds?: string[];
  defaultFeatureCode?: string;
  settingsSchema?: PluginSettingField[];
  hasSidecar?: boolean;
  windowMode?: PluginWindowSpec | null;
  suggestedShortcut?: string | null;
  settingsEntry?: string | null;
  boundShortcut?: string | null;
  features?: InstalledPluginFeatureSummary[];
  pages?: InstalledPluginPageSummary[];
}

export interface StorePluginDetail {
  detailDescription?: string | null;
  highlights: string[];
  screenshots: string[];
  screenshotThumbs: string[];
  features?: InstalledPluginFeatureSummary[];
  publishedAt?: string | null;
  updatedAt?: string | null;
}

export interface PluginInstallProgress {
  pluginId: string;
  downloaded: number;
  total?: number | null;
  percent?: number | null;
  phase: "downloading" | "verifying" | "installing" | string;
}
