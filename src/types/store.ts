export type PluginWindowMode = "fullscreen-overlay" | "bottom-dock" | "floating";

export interface PluginWindowSpec {
  mode: PluginWindowMode;
  entry?: string | null;
  width?: number | null;
  height?: number | null;
  transparent?: boolean | null;
  alwaysOnTop?: boolean | null;
  hideOnBlur?: boolean | null;
  hideMainWindow?: boolean | null;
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

export interface StoreSource {
  id: string;
  name: string;
  url: string;
  enabled: boolean;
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
  detailDescription?: string;
}

export interface StorePluginView extends StorePluginEntry {
  sourceName: string;
  sourceUrl: string;
  installed: boolean;
  enabled: boolean;
}

export interface StoreFetchError {
  sourceName: string;
  sourceUrl: string;
  error: string;
}

export interface StoreCatalogResponse {
  plugins: StorePluginView[];
  errors: StoreFetchError[];
}

export interface InstalledPluginFeatureSummary {
  code: string;
  explain: string;
  cmds: string[];
  regexCmds: string[];
  windowMode?: PluginWindowSpec | null;
  suggestedShortcut?: string | null;
  boundShortcut?: string | null;
}

export interface InstalledPluginSummary {
  id: string;
  name: string;
  version: string;
  description: string;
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
  boundShortcut?: string | null;
  features?: InstalledPluginFeatureSummary[];
}
