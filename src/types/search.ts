export type ItemCategory = "app" | "plugin" | "command";

export interface ClipboardFileEntry {
  path: string;
  name: string;
  ext: string;
  isDir: boolean;
  size: number;
}

export type ClipboardAttachment =
  | { kind: "text"; text: string }
  | {
      kind: "image";
      width: number;
      height: number;
      thumbDataUrl: string;
      dataUrl: string;
      filePath?: string | null;
    }
  | { kind: "files"; files: ClipboardFileEntry[]; previewDataUrl?: string | null };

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

export interface InlinePreview {
  text: string;
  copyValue: string;
  badge?: string | null;
  action?: "copy" | "open-plugin" | "headless" | null;
  pluginId?: string | null;
  featureCode?: string | null;
  params?: unknown;
}

export interface SearchResult {
  item: SearchItem;
  score: number;
  matchedIndices: number[];
  matchedByRegex?: boolean;
  matchedByOver?: boolean;
  matchedByAttachment?: boolean;
  inlinePreview?: InlinePreview | null;
}

export interface PluginSession {
  pluginId: string;
  featureCode: string;
  name: string;
  version: string;
  entryUrl: string;
  iconUrl?: string | null;
  placeholder?: string | null;
  seedInputFromAttachment?: "none" | "text" | "all";
  lifecycle?: "ephemeral" | "warm";
  permissions: string[];
  enterSeq?: number;
  route?: string | null;
  routeParams?: unknown;
  routeSeq?: number;
  attachment?: ClipboardAttachment | null;
  attachmentSeq?: number;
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
  hasAsyncInlineProviders?: boolean;
}
