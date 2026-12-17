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
}
