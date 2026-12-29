import type { PluginSession } from "../types/search";

export const MAX_MOUNTED_PLUGINS = 3;
/** "warm" 内嵌插件退出后在后台保活的最大空闲时长（5 分钟后自动回收释放 WebView 内存） */
export const WARM_PLUGIN_IDLE_TTL_MS = 5 * 60 * 1000;

export interface MountedPluginEntry {
  key: string;
  session: PluginSession;
  lastUsedSeq: number;
  /** 退出前台或主窗口隐藏的时间戳（null 表示当前仍在前台活跃） */
  deactivatedAt?: number | null;
}

export function getPluginSessionKey(
  session: Pick<PluginSession, "pluginId" | "entryUrl">
): string {
  return `${session.pluginId}::${session.entryUrl}`;
}

/**
 * 稳定 DOM 顺序的 LRU 内嵌插件保活池更新：
 * - 命中已有插件时**原地更新**（不改变数组索引），防止 React 对 <iframe> 祖先节点执行
 *   insertBefore / appendChild 移动导致 WebView2 静默重载后台已退出插件。
 * - 未命中且未满时直接追加至末尾，不移动任何已有节点。
 * - 未命中且已满时优先淘汰已失活的 ephemeral 条目，否则淘汰 lastUsedSeq 最小的条目并追加至末尾，
 *   所有存活条目的相对顺序保持严格单调递增，React 不会移动任何存活的 <iframe>。
 */
export function upsertMountedPlugin(
  prev: MountedPluginEntry[],
  nextSession: PluginSession,
  usageSeq: number,
  maxCount = MAX_MOUNTED_PLUGINS,
  nowMs = Date.now()
): MountedPluginEntry[] {
  const key = getPluginSessionKey(nextSession);
  const existingIdx = prev.findIndex((entry) => entry.key === key);
  // 切换至另一个插件时，为其余条目打上失活时间戳，并立即回收非激活的 ephemeral 插件（用完即走）
  const markOthers = (list: MountedPluginEntry[]) =>
    list
      .filter(
        (entry) =>
          entry.key === key || entry.session.lifecycle !== "ephemeral"
      )
      .map((entry) =>
        entry.key === key
          ? entry
          : entry.deactivatedAt == null
          ? { ...entry, deactivatedAt: nowMs }
          : entry
      );

  if (existingIdx !== -1) {
    const updated = prev.slice();
    updated[existingIdx] = {
      key,
      session: nextSession,
      lastUsedSeq: usageSeq,
      deactivatedAt: null,
    };
    return markOthers(updated);
  }

  let base = markOthers(prev);
  if (base.length >= maxCount) {
    let lruIdx = 0;
    for (let i = 1; i < base.length; i++) {
      if (base[i].lastUsedSeq < base[lruIdx].lastUsedSeq) {
        lruIdx = i;
      }
    }
    base = base.filter((_, idx) => idx !== lruIdx);
  }

  return [
    ...base,
    {
      key,
      session: nextSession,
      lastUsedSeq: usageSeq,
      deactivatedAt: null,
    },
  ];
}

/** 退出插件或切离插件模式时调用：ephemeral 立即卸载，warm 标记失活时间等待 TTL 回收 */
export function markPluginDeactivated(
  prev: MountedPluginEntry[],
  exitingKey?: string | null,
  nowMs = Date.now()
): MountedPluginEntry[] {
  let changed = false;
  const next: MountedPluginEntry[] = [];
  for (const entry of prev) {
    if (exitingKey && entry.key !== exitingKey) {
      next.push(entry);
      continue;
    }
    if (entry.session.lifecycle === "ephemeral") {
      changed = true;
      continue;
    }
    if (entry.deactivatedAt == null) {
      changed = true;
      next.push({ ...entry, deactivatedAt: nowMs });
    } else {
      next.push(entry);
    }
  }
  return changed ? next : prev;
}

/** 定时或主窗隐藏回收：卸载所有非激活 ephemeral 插件及空闲超时的 warm 插件 */
export function evictExpiredMountedPlugins(
  prev: MountedPluginEntry[],
  activeKey: string | null,
  nowMs = Date.now(),
  ttlMs = WARM_PLUGIN_IDLE_TTL_MS
): MountedPluginEntry[] {
  let changed = false;
  const next: MountedPluginEntry[] = [];
  for (const entry of prev) {
    if (activeKey && entry.key === activeKey) {
      next.push(entry);
      continue;
    }
    if (entry.session.lifecycle === "ephemeral") {
      changed = true;
      continue;
    }
    if (
      typeof entry.deactivatedAt === "number" &&
      nowMs - entry.deactivatedAt >= ttlMs
    ) {
      changed = true;
      continue;
    }
    next.push(entry);
  }
  return changed ? next : prev;
}
