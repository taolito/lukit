export type ThemeMode = "dark" | "light" | "system";
export type MaterialMode = "mica" | "acrylic";

export interface WindowConfig {
  width: number;
  height: number;
  hideOnBlur: boolean;
  viewRetentionSeconds: number;
}

export interface SearchConfig {
  pinyin: boolean;
  frecency: boolean;
  appsFirst: boolean;
}

export interface WebDavConfig {
  enabled: boolean;
  url: string;
  username: string;
  password: string;
  syncFolder: string;
  remotePath: string;
  encryptEnabled: boolean;
  maxPluginSyncKb: number;
  lastSyncAt: number | null;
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
  webdav: WebDavConfig;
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
    width: 760,
    height: 480,
    hideOnBlur: true,
    viewRetentionSeconds: 180,
  },
  webdav: {
    enabled: false,
    url: "",
    username: "",
    password: "",
    syncFolder: "lukit",
    remotePath: "lukit-sync.json",
    encryptEnabled: false,
    maxPluginSyncKb: 64,
    lastSyncAt: null,
  },
};
