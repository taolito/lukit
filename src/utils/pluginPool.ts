import type { PluginSession } from "../types/search";

export const MAX_MOUNTED_PLUGINS = 3;

export interface MountedPluginEntry {
  key: string;
  session: PluginSession;
  lastUsedSeq: number;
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
 * - 未命中且已满时仅淘汰 lastUsedSeq 最小的条目并将新条目追加至末尾，
 *   所有存活条目的相对顺序保持严格单调递增，React 不会移动任何存活的 <iframe>。
 */
export function upsertMountedPlugin(
  prev: MountedPluginEntry[],
  nextSession: PluginSession,
  usageSeq: number,
  maxCount = MAX_MOUNTED_PLUGINS
): MountedPluginEntry[] {
  const key = getPluginSessionKey(nextSession);
  const existingIdx = prev.findIndex((entry) => entry.key === key);
  if (existingIdx !== -1) {
    const next = prev.slice();
    next[existingIdx] = {
      key,
      session: nextSession,
      lastUsedSeq: usageSeq,
    };
    return next;
  }

  let base = prev;
  if (prev.length >= maxCount) {
    let lruIdx = 0;
    for (let i = 1; i < prev.length; i++) {
      if (prev[i].lastUsedSeq < prev[lruIdx].lastUsedSeq) {
        lruIdx = i;
      }
    }
    base = prev.filter((_, idx) => idx !== lruIdx);
  }

  return [
    ...base,
    {
      key,
      session: nextSession,
      lastUsedSeq: usageSeq,
    },
  ];
}
