export type ItemCategory = "app" | "plugin" | "command";

export interface SearchItem {
  id: string;
  title: string;
  subtitle: string;
  category: ItemCategory;
  icon: string;
  aliases: string[];
  regexPatterns?: string[];
  frecency: number;
  exec?: string | null;
  args: string[];
  workingDir?: string | null;
}

export interface SearchResult {
  item: SearchItem;
  score: number;
  matchedIndices: number[];
  matchedByRegex?: boolean;
}

export interface PluginSession {
  pluginId: string;
  featureCode: string;
  name: string;
  version: string;
  entryUrl: string;
  permissions: string[];
  route?: string | null;
  routeParams?: unknown;
  routeSeq?: number;
}

export interface ExecuteResponse {
  itemId: string;
  message: string;
  shouldHide: boolean;
  openView?: string | null;
  pluginSession?: PluginSession | null;
}

export interface IndexStats {
  totalCount: number;
  appCount: number;
  cachePath: string;
  dataRoot: string;
}
