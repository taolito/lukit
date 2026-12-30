export type ThemeMode = "dark" | "light" | "system";
export type MaterialMode = "mica" | "acrylic";
export type SyncProtocol = "webdav" | "git" | "s3";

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
  regexMatch: boolean;
  clipboardAutoFillSeconds: number;
}

export type OcrProviderMode = "auto" | "rapidocr" | "system";

export interface OcrConfig {
  provider: OcrProviderMode;
  modelId: string;
  idleTimeoutSeconds: number;
  skipCls: boolean;
}

export interface OcrEngineInfo {
  id: string;
  label: string;
  kind: "sidecar" | "system" | string;
  installed: boolean;
  ready: boolean;
  version?: string;
  modelId?: string;
  needsPreprocessing: boolean;
  supportsWordBoxes: boolean;
  supportsMultiLanguage: boolean;
}

export interface OcrCapabilities {
  activeEngine: string;
  configuredProvider: string;
  activeModelId?: string;
  needsPreprocessing: boolean;
  idleTimeoutSeconds: number;
  sidecarRunning: boolean;
  executionMode: "directml" | "cpu" | "system" | "none" | string;
  executionModeVerified: boolean;
  gpuAvailable: boolean;
  gpuName?: string;
  recommendedModelId: string;
  recommendationReason: string;
  availableEngines: OcrEngineInfo[];
}

export interface RuntimeArtifactFile {
  name: string;
  urls: string[];
  sha256: string;
  sizeBytes?: number | null;
  extractZip?: boolean;
}

export interface RuntimePackageSpec {
  id: string;
  category: string;
  name: string;
  version: string;
  description: string;
  platforms: string[];
  arches: string[];
  entryBinary?: string | null;
  meta?: Record<string, unknown>;
  files: RuntimeArtifactFile[];
}

export interface RuntimesManifestDocument {
  schemaVersion: number;
  updatedAt?: string | null;
  packages: RuntimePackageSpec[];
}

export interface InstalledRuntimePackage {
  id: string;
  category: string;
  version: string;
  dir: string;
  entryBinaryPath?: string | null;
  installedAtMs: number;
  meta?: Record<string, unknown>;
}

export interface RuntimeInstallProgressEvent {
  packageId: string;
  category: string;
  fileName: string;
  fileIndex: number;
  totalFiles: number;
  downloaded: number;
  total?: number | null;
  percent?: number | null;
  phase: string;
}

export interface WebDavConfig {
  enabled: boolean;
  protocol: SyncProtocol;
  url: string;
  username: string;
  password: string;
  syncFolder: string;
  remotePath: string;
  encryptEnabled: boolean;
  maxPluginSyncKb: number;
  lastSyncAt: number | null;
  autoSyncEnabled: boolean;
  autoSyncIntervalMinutes: number;
  gitRepoUrl: string;
  gitBranch: string;
  gitToken: string;
  s3Endpoint: string;
  s3Bucket: string;
  s3Region: string;
  s3AccessKey: string;
  s3SecretKey: string;
}

export interface SyncReport {
  syncedAt: number;
  pluginCount: number;
  totalBytes: number;
  remoteUrl: string;
  skipped?: boolean;
  localUpdated?: boolean;
  remotePushed?: boolean;
  mergedFields?: number;
  autoInstalledPlugins?: string[];
  missingPlugins?: string[];
}

export interface PullSyncResponse {
  config: LukitConfig;
  report: SyncReport;
}

export interface SyncEncryptionStatus {
  configured: boolean;
  keyFile: string;
  maxPluginSyncKb: number;
}

export interface SyncConnectionTestResult {
  ok: boolean;
  protocol: string;
  statusCode?: number | null;
  latencyMs: number;
  message: string;
  detail?: string | null;
  remoteExists?: boolean | null;
}

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  repoUrl: string;
  releasesUrl: string;
  issuesUrl: string;
  license: string;
  dataDir: string;
}

export interface UpdateCheckResult {
  currentVersion: string;
  latestVersion: string | null;
  hasUpdate: boolean;
  releaseName: string | null;
  releaseNotes: string | null;
  releaseUrl: string;
  publishedAt: string | null;
  message: string;
}

export interface CustomAppEntry {
  id: string;
  name: string;
  exec: string;
  args: string[];
  workingDir?: string | null;
  aliases: string[];
  description: string;
}

export interface CustomRegexRule {
  id: string;
  targetId: string;
  targetLabel: string;
  targetCategory: string;
  pattern: string;
  note: string;
  enabled: boolean;
}

export interface PickedLocalApp {
  path: string;
  name: string;
  workingDir?: string | null;
}

export interface SearchableTarget {
  id: string;
  title: string;
  subtitle: string;
  category: "app" | "plugin" | "command";
  icon: string;
}

export interface RegexValidationResult {
  valid: boolean;
  error?: string | null;
  matched?: boolean | null;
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
  ocr?: OcrConfig;
  launchAtLogin: boolean;
  autoUpdatePlugins: boolean;
  autoInstallPluginRuntimes: boolean;
  pluginShortcuts: Record<string, string>;
  customApps: CustomAppEntry[];
  customRegexRules: CustomRegexRule[];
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
    regexMatch: true,
    clipboardAutoFillSeconds: 10,
  },
  colorScheme: "fluent",
  window: {
    width: 820,
    height: 520,
    hideOnBlur: true,
    viewRetentionSeconds: 30,
  },
  webdav: {
    enabled: false,
    protocol: "webdav",
    url: "",
    username: "",
    password: "",
    syncFolder: "lukit",
    remotePath: "lukit-sync.json",
    encryptEnabled: false,
    maxPluginSyncKb: 64,
    lastSyncAt: null,
    autoSyncEnabled: false,
    autoSyncIntervalMinutes: 30,
    gitRepoUrl: "",
    gitBranch: "main",
    gitToken: "",
    s3Endpoint: "",
    s3Bucket: "",
    s3Region: "auto",
    s3AccessKey: "",
    s3SecretKey: "",
  },
  ocr: {
    provider: "auto",
    modelId: "",
    idleTimeoutSeconds: 90,
    skipCls: true,
  },
  launchAtLogin: true,
  autoUpdatePlugins: true,
  autoInstallPluginRuntimes: true,
  pluginShortcuts: {},
  customApps: [],
  customRegexRules: [],
};
