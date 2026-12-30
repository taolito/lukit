import type {
  InstalledPluginSummary,
  PluginInstallProgress,
  StorePluginView,
} from "../../types/store";
import {
  inferCategory,
  isNewerVersion,
  isSafeImageUrl,
  parseIsoTimestamp,
  type UnifiedPluginModel,
} from "./helpers";

export function mapDiscoverPluginModels(
  remotePlugins: StorePluginView[],
  installedMap: Map<string, InstalledPluginSummary>
): UnifiedPluginModel[] {
  return remotePlugins.map((p) => {
    const local = installedMap.get(p.id);
    const cmds = p.cmds && p.cmds.length > 0 ? p.cmds : local?.cmds ?? [];
    const regexCmds =
      p.regexCmds && p.regexCmds.length > 0
        ? p.regexCmds
        : local?.regexCmds ?? [];
    const installedVersion = local?.version ?? null;
    const latestVersion = p.version || null;
    const isInstalled = Boolean(local) || p.installed;
    const hasUpdate = Boolean(
      isInstalled &&
        installedVersion &&
        latestVersion &&
        isNewerVersion(latestVersion, installedVersion)
    );
    return {
      id: p.id,
      name: p.name,
      version: p.version,
      installedVersion,
      latestVersion,
      hasUpdate,
      description: p.description || "Lukit 扩展插件",
      detailDescription:
        p.detailDescription ||
        local?.detailDescription ||
        p.description ||
        "暂无详细介绍",
      detailPath: p.detailPath ?? null,
      detailUrl: p.detailUrl ?? null,
      iconUrl:
        (isSafeImageUrl(p.iconUrl) ? p.iconUrl : null) ??
        (isSafeImageUrl(local?.iconUrl) ? local?.iconUrl ?? null : null),
      downloads:
        typeof p.downloads === "number" && Number.isFinite(p.downloads)
          ? p.downloads
          : null,
      listedAt: p.listedAt ?? null,
      publishedAt: p.publishedAt ?? null,
      updatedAt: p.updatedAt ?? p.publishedAt ?? p.listedAt ?? null,
      updatedTimestamp:
        parseIsoTimestamp(p.updatedAt) ??
        parseIsoTimestamp(p.publishedAt) ??
        parseIsoTimestamp(p.listedAt),
      screenshots: (
        p.screenshots && p.screenshots.length > 0
          ? p.screenshots
          : local?.screenshots ?? []
      ).filter((u) => isSafeImageUrl(u)),
      screenshotThumbs: (p.screenshotThumbs ?? []).filter((u) =>
        isSafeImageUrl(u)
      ),
      highlights:
        p.highlights && p.highlights.length > 0
          ? p.highlights
          : local?.highlights ?? [],
      homepage: p.homepage ?? null,
      author: p.author || "community",
      category: inferCategory(p.category, p.id, p.name, p.description, cmds),
      size: p.size || "轻量化包",
      cmds,
      regexCmds,
      permissions: p.permissions,
      sourceName: p.sourceName,
      downloadUrl: p.downloadUrl,
      sha256: p.sha256,
      installed: Boolean(local) || p.installed,
      enabled: local ? local.enabled : p.enabled,
      defaultFeatureCode: local?.defaultFeatureCode || "default",
      settingsSchema: local?.settingsSchema ?? [],
      hasSidecar: Boolean(local?.hasSidecar),
      windowMode: local?.windowMode ?? null,
      suggestedShortcut: local?.suggestedShortcut ?? null,
      settingsEntry: local?.settingsEntry ?? null,
      boundShortcut: local?.boundShortcut ?? null,
      features:
        local?.features && local.features.length > 0
          ? local.features
          : (p.features ?? []).map((f, idx) => ({
              ...f,
              isMain: f.isMain ?? idx === 0,
              matchPluginName: f.matchPluginName ?? idx === 0,
              cmds: f.cmds ?? [],
              regexCmds: f.regexCmds ?? [],
              over: f.over ?? [],
              fileCmds: f.fileCmds ?? [],
              imageCmd: Boolean(f.imageCmd),
            })),
      pages: local?.pages ?? [],
      remoteEntry: p,
    };
  });
}

export function mapInstalledPluginModels(
  installed: InstalledPluginSummary[],
  remotePlugins: StorePluginView[]
): UnifiedPluginModel[] {
  const remoteById = new Map<string, StorePluginView>();
  for (const r of remotePlugins) {
    remoteById.set(r.id, r);
  }
  return installed
    .map((item) => {
      const remote = remoteById.get(item.id) ?? null;
      const cmds =
        item.cmds && item.cmds.length > 0 ? item.cmds : remote?.cmds ?? [];
      const regexCmds =
        item.regexCmds && item.regexCmds.length > 0
          ? item.regexCmds
          : remote?.regexCmds ?? [];
      const installedVersion = item.version;
      const latestVersion = remote?.version ?? null;
      const hasUpdate = Boolean(
        latestVersion && isNewerVersion(latestVersion, installedVersion)
      );
      return {
        id: item.id,
        name: item.name,
        version: item.version,
        installedVersion,
        latestVersion,
        hasUpdate,
        description: item.description || item.id,
        detailDescription:
          item.detailDescription ||
          remote?.detailDescription ||
          item.description ||
          "本地已安装插件",
        detailPath: remote?.detailPath ?? null,
        detailUrl: remote?.detailUrl ?? null,
        iconUrl:
          (isSafeImageUrl(item.iconUrl) ? item.iconUrl : null) ??
          (isSafeImageUrl(remote?.iconUrl) ? remote?.iconUrl ?? null : null),
        downloads:
          typeof remote?.downloads === "number" &&
          Number.isFinite(remote.downloads)
            ? remote.downloads
            : null,
        listedAt: remote?.listedAt ?? null,
        publishedAt: remote?.publishedAt ?? null,
        updatedAt:
          remote?.updatedAt ?? remote?.publishedAt ?? remote?.listedAt ?? null,
        updatedTimestamp:
          parseIsoTimestamp(remote?.updatedAt) ??
          parseIsoTimestamp(remote?.publishedAt) ??
          parseIsoTimestamp(remote?.listedAt),
        screenshots: (
          item.screenshots && item.screenshots.length > 0
            ? item.screenshots
            : remote?.screenshots ?? []
        ).filter((u) => isSafeImageUrl(u)),
        screenshotThumbs: (remote?.screenshotThumbs ?? []).filter((u) =>
          isSafeImageUrl(u)
        ),
        highlights:
          item.highlights && item.highlights.length > 0
            ? item.highlights
            : remote?.highlights ?? [],
        homepage: remote?.homepage ?? null,
        author: item.author || remote?.author || "taolito",
        category: inferCategory(
          remote?.category,
          item.id,
          item.name,
          item.description,
          cmds
        ),
        size: remote?.size || "本地插件",
        cmds,
        regexCmds,
        permissions: item.permissions,
        sourceName: remote?.sourceName || "本地内置 / 已安装",
        downloadUrl: remote?.downloadUrl || "",
        sha256: remote?.sha256 || "",
        installed: true,
        enabled: item.enabled,
        defaultFeatureCode: item.defaultFeatureCode || "default",
        settingsSchema: item.settingsSchema ?? [],
        hasSidecar: Boolean(item.hasSidecar),
        windowMode: item.windowMode ?? null,
        suggestedShortcut: item.suggestedShortcut ?? null,
        settingsEntry: item.settingsEntry ?? null,
        boundShortcut: item.boundShortcut ?? null,
        features: item.features ?? [],
        pages: item.pages ?? [],
        remoteEntry: remote,
      };
    })
    .map((plugin, index) => ({ plugin, index }))
    .sort((a, b) => {
      const da = a.plugin.downloads ?? -1;
      const db = b.plugin.downloads ?? -1;
      if (db !== da) return db - da;
      return a.index - b.index;
    })
    .map((item) => item.plugin);
}

export function buildInstallPluginPayload(remote: StorePluginView) {
  return {
    id: remote.id,
    name: remote.name,
    version: remote.version,
    description: remote.description,
    author: remote.author,
    downloadUrl: remote.downloadUrl,
    sha256: remote.sha256,
    permissions: remote.permissions,
    category: remote.category ?? null,
    size: remote.size ?? null,
    cmds: remote.cmds ?? [],
    regexCmds: remote.regexCmds ?? [],
    detailDescription: remote.detailDescription ?? null,
    detailPath: remote.detailPath ?? null,
    detailUrl: remote.detailUrl ?? null,
    iconUrl: remote.iconUrl ?? null,
    downloads: remote.downloads ?? null,
    screenshots: remote.screenshots ?? [],
    screenshotThumbs: remote.screenshotThumbs ?? [],
    highlights: remote.highlights ?? [],
    homepage: remote.homepage ?? null,
  };
}

export function formatInstallProgressLabel(
  prog: PluginInstallProgress | undefined,
  compact = false
): string {
  if (!prog) return compact ? "安装中..." : "校验安装中...";
  if (prog.phase === "downloading") {
    if (typeof prog.percent === "number") {
      return compact ? `${prog.percent}%` : `下载中 ${prog.percent}%`;
    }
    if (prog.downloaded > 0) {
      const kb = Math.max(1, Math.round(prog.downloaded / 1024));
      return compact ? `${kb}KB` : `下载中 ${kb} KB`;
    }
    return "下载中...";
  }
  if (prog.phase === "verifying") return "校验中...";
  return "安装中...";
}
