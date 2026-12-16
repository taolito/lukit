export type ItemCategory = "app" | "plugin" | "command";

export interface SearchItem {
  id: string;
  title: string;
  subtitle: string;
  category: ItemCategory;
  icon: string;
  aliases: string[];
  frecency: number;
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
}
