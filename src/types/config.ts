export type ThemeMode = "dark" | "light" | "system";
export type MaterialMode = "mica" | "acrylic";

export interface WindowConfig {
  width: number;
  height: number;
  hideOnBlur: boolean;
}

export interface SearchConfig {
  pinyin: boolean;
  frecency: boolean;
  appsFirst: boolean;
}

export interface LukitConfig {
  shortcut: string;
  theme: ThemeMode;
  material: MaterialMode;
  maxRecentItems: number;
  recentIds: string[];
  search: SearchConfig;
  colorScheme: string;
  window: WindowConfig;
}

export const DEFAULT_CONFIG: LukitConfig = {
  shortcut: "Alt+Space",
  theme: "dark",
  material: "mica",
  maxRecentItems: 5,
  recentIds: [],
  search: {
    pinyin: true,
    frecency: true,
    appsFirst: true,
  },
  colorScheme: "fluent",
  window: {
    width: 660,
    height: 480,
    hideOnBlur: true,
  },
};
