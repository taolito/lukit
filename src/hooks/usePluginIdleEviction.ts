import { useEffect, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import type { LukitConfig } from "../types/config";
import type { PluginSession } from "../types/search";
import type { ActiveMode } from "../utils/launcherLayout";
import {
  getPluginSessionKey,
  WARM_PLUGIN_IDLE_TTL_MS,
  type MountedPluginEntry,
} from "../utils/pluginPool";

interface UsePluginIdleEvictionParams {
  mountedPlugins: MountedPluginEntry[];
  mode: ActiveMode;
  activePlugin: PluginSession | null;
  mainWindowVisible: boolean;
  modeRef: MutableRefObject<ActiveMode>;
  activePluginRef: MutableRefObject<PluginSession | null>;
  configRef: MutableRefObject<LukitConfig>;
  setMountedPlugins: Dispatch<SetStateAction<MountedPluginEntry[]>>;
  setMode: Dispatch<SetStateAction<ActiveMode>>;
  setActivePlugin: Dispatch<SetStateAction<PluginSession | null>>;
}

/**
 * 用完即走生命周期收敛 Hook：
 * 1) 非当前插件的 ephemeral 实例立即卸载；
 * 2) 主窗隐藏时，当前插件保留至 viewRetentionSeconds 后（ephemeral）或 5 分钟空闲后（warm）自动回收释放 WebView 内存。
 */
export function usePluginIdleEviction({
  mountedPlugins,
  mode,
  activePlugin,
  mainWindowVisible,
  modeRef,
  activePluginRef,
  configRef,
  setMountedPlugins,
  setMode,
  setActivePlugin,
}: UsePluginIdleEvictionParams) {
  useEffect(() => {
    if (mountedPlugins.length === 0) return;
    const retainedKey =
      mode === "plugin" && activePlugin
        ? getPluginSessionKey(activePlugin)
        : null;
    const visibleActiveKey = mainWindowVisible ? retainedKey : null;
    const retentionMs = Math.max(
      1000,
      (configRef.current.window?.viewRetentionSeconds ?? 30) * 1000
    );
    const now = Date.now();

    let needsStampUpdate = false;
    let earliestExpireMs = Number.POSITIVE_INFINITY;
    for (const entry of mountedPlugins) {
      if (visibleActiveKey && entry.key === visibleActiveKey) {
        if (entry.deactivatedAt != null) needsStampUpdate = true;
        continue;
      }
      if (entry.session.lifecycle === "ephemeral" && entry.key !== retainedKey) {
        earliestExpireMs = 0;
        break;
      }
      if (entry.deactivatedAt == null) {
        needsStampUpdate = true;
        continue;
      }
      const ttl =
        entry.session.lifecycle === "ephemeral"
          ? retentionMs
          : WARM_PLUGIN_IDLE_TTL_MS;
      const remaining = entry.deactivatedAt + ttl - now;
      if (remaining < earliestExpireMs) {
        earliestExpireMs = remaining;
      }
    }

    if (needsStampUpdate) {
      setMountedPlugins((prev) =>
        prev.map((entry) => {
          if (visibleActiveKey && entry.key === visibleActiveKey) {
            return entry.deactivatedAt != null
              ? { ...entry, deactivatedAt: null }
              : entry;
          }
          return entry.deactivatedAt == null
            ? { ...entry, deactivatedAt: now }
            : entry;
        })
      );
      return;
    }

    const runEvict = () => {
      const curRetainedKey =
        modeRef.current === "plugin" && activePluginRef.current
          ? getPluginSessionKey(activePluginRef.current)
          : null;
      const curVisibleKey = mainWindowVisible ? curRetainedKey : null;
      const curNow = Date.now();
      setMountedPlugins((prev) => {
        const next = prev.filter((entry) => {
          if (curVisibleKey && entry.key === curVisibleKey) return true;
          if (entry.session.lifecycle === "ephemeral") {
            if (entry.key !== curRetainedKey) return false;
            const expired =
              typeof entry.deactivatedAt === "number" &&
              curNow - entry.deactivatedAt >= retentionMs;
            return !expired;
          }
          const expired =
            typeof entry.deactivatedAt === "number" &&
            curNow - entry.deactivatedAt >= WARM_PLUGIN_IDLE_TTL_MS;
          return !expired;
        });
        return next.length === prev.length ? prev : next;
      });
    };

    if (earliestExpireMs <= 0) {
      runEvict();
      return;
    }

    if (!Number.isFinite(earliestExpireMs)) return;
    const timer = window.setTimeout(
      runEvict,
      Math.min(earliestExpireMs + 50, WARM_PLUGIN_IDLE_TTL_MS + 1000)
    );
    return () => window.clearTimeout(timer);
  }, [
    mountedPlugins,
    mode,
    activePlugin,
    mainWindowVisible,
    modeRef,
    activePluginRef,
    configRef,
    setMountedPlugins,
    setMode,
    setActivePlugin,
  ]);

  // 态一致性守卫：无论何种异步路径（空闲回收/LRU 淘汰/失效）将当前激活插件移出保活池，都可靠归位搜索模式
  useEffect(() => {
    if (mode !== "plugin" || !activePlugin) return;
    const activeKey = getPluginSessionKey(activePlugin);
    const stillMounted = mountedPlugins.some((entry) => entry.key === activeKey);
    if (!stillMounted) {
      setMode("search");
      setActivePlugin(null);
    }
  }, [mode, activePlugin, mountedPlugins, setMode, setActivePlugin]);
}
