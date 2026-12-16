export type ItemCategory = "app" | "plugin" | "command";

export interface SearchItem {
  id: string;
  title: string;
  subtitle: string;
  category: ItemCategory;
  icon: string;
  aliases: string[];
  frecency: number;
  exec?: string | null;
  args: string[];
  workingDir?: string | null;
}

export interface SearchResult {
  item: SearchItem;
  score: number;
  matchedIndices: number[];
}

export interface ExecuteResponse {
  itemId: string;
  message: string;
  shouldHide: boolean;
  openView?: string | null;
}

export interface IndexStats {
  totalCount: number;
  appCount: number;
  cachePath: string;
}
