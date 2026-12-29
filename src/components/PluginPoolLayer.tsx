import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import type { PluginSession } from "../types/search";
import type { MountedPluginEntry } from "../utils/pluginPool";
import {
  BAR_HEIGHT,
  DEFAULT_PLUGIN_INPUT_CONFIG,
  DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS,
  getPluginSessionKey,
  MIN_PLUGIN_CONTENT_HEIGHT,
  sameForwardKeys,
  type ActiveMode,
  type PluginInputConfig,
} from "../utils/launcherLayout";
import {
  PluginHostView,
  type HostInputConfigPatch,
  type HostInputControlOptions,
  type PluginHostViewHandle,
} from "./PluginHostView";

interface PluginPoolLayerProps {
  mountedPlugins: MountedPluginEntry[];
  mode: ActiveMode;
  activePlugin: PluginSession | null;
  committedPluginInput: string;
  resolvedTheme: "dark" | "light";
  material: "mica" | "acrylic";
  mainWindowVisible: boolean;
  maxPluginContentHeight: number;
  pluginHostHandlesRef: MutableRefObject<Map<string, PluginHostViewHandle>>;
  onBack: () => void;
  onNotify: (message: string, ms?: number) => boolean | void;
  onSetInput: (value: string, options?: HostInputControlOptions) => void;
  onFocusInput: (select?: boolean) => void;
  onBlurInput: () => void;
  setPluginPlaceholders: Dispatch<SetStateAction<Record<string, string>>>;
  setPluginInputConfigs: Dispatch<SetStateAction<Record<string, PluginInputConfig>>>;
  setPluginHeights: Dispatch<SetStateAction<Record<string, number>>>;
}

/** LRU 内嵌插件保活池渲染层（稳定 DOM 顺序，最多保留 3 个高频插件实例，绝不移动 iframe） */
export function PluginPoolLayer({
  mountedPlugins,
  mode,
  activePlugin,
  committedPluginInput,
  resolvedTheme,
  material,
  mainWindowVisible,
  maxPluginContentHeight,
  pluginHostHandlesRef,
  onBack,
  onNotify,
  onSetInput,
  onFocusInput,
  onBlurInput,
  setPluginPlaceholders,
  setPluginInputConfigs,
  setPluginHeights,
}: PluginPoolLayerProps) {
  return (
    <>
      {mountedPlugins.map(({ key: sessionKey, session }) => {
        const isCurrent =
          mode === "plugin" &&
          activePlugin !== null &&
          getPluginSessionKey(activePlugin) === sessionKey;
        return (
          <div
            key={sessionKey}
            style={{
              display: isCurrent ? "flex" : "none",
              flex: 1,
              minHeight: 0,
              flexDirection: "column",
            }}
          >
            <PluginHostView
              ref={(handle) => {
                if (handle) {
                  pluginHostHandlesRef.current.set(sessionKey, handle);
                } else {
                  pluginHostHandlesRef.current.delete(sessionKey);
                }
              }}
              session={session}
              pluginInput={isCurrent ? committedPluginInput : ""}
              resolvedTheme={resolvedTheme}
              material={material}
              active={isCurrent}
              mainWindowVisible={mainWindowVisible}
              onBack={onBack}
              onNotify={onNotify}
              onSetInput={onSetInput}
              onFocusInput={onFocusInput}
              onBlurInput={onBlurInput}
              onSetInputPlaceholder={(ph) => {
                setPluginPlaceholders((prev) => {
                  const next = { ...prev };
                  if (ph) {
                    next[sessionKey] = ph;
                  } else {
                    delete next[sessionKey];
                  }
                  return next;
                });
              }}
              onConfigureInput={(patch: HostInputConfigPatch) => {
                setPluginInputConfigs((prev) => {
                  const cur = prev[sessionKey] ?? DEFAULT_PLUGIN_INPUT_CONFIG;
                  const nextCfg: PluginInputConfig = {
                    debounceMs:
                      patch.debounceMs === undefined
                        ? cur.debounceMs
                        : patch.debounceMs === null
                        ? DEFAULT_PLUGIN_INPUT_DEBOUNCE_MS
                        : patch.debounceMs,
                    emitDuringComposition:
                      patch.emitDuringComposition === undefined
                        ? cur.emitDuringComposition
                        : patch.emitDuringComposition === null
                        ? false
                        : patch.emitDuringComposition,
                    forwardKeys:
                      patch.forwardKeys === undefined
                        ? cur.forwardKeys
                        : patch.forwardKeys === null
                        ? []
                        : patch.forwardKeys,
                  };
                  if (
                    cur.debounceMs === nextCfg.debounceMs &&
                    cur.emitDuringComposition === nextCfg.emitDuringComposition &&
                    sameForwardKeys(cur.forwardKeys, nextCfg.forwardKeys) &&
                    prev[sessionKey]
                  ) {
                    return prev;
                  }
                  return { ...prev, [sessionKey]: nextCfg };
                });
              }}
              onResizeHeight={(rawHeight, resizeMode) => {
                setPluginHeights((prev) => {
                  if (rawHeight === null) {
                    if (!(sessionKey in prev)) return prev;
                    const next = { ...prev };
                    delete next[sessionKey];
                    return next;
                  }
                  const rawContent =
                    resizeMode === "window" ? rawHeight - BAR_HEIGHT : rawHeight;
                  const clamped = Math.max(
                    MIN_PLUGIN_CONTENT_HEIGHT,
                    Math.min(maxPluginContentHeight, Math.ceil(rawContent))
                  );
                  const prevVal = prev[sessionKey];
                  if (
                    prevVal !== undefined &&
                    !(clamped === 0 && prevVal !== 0) &&
                    !(prevVal === 0 && clamped !== 0) &&
                    Math.abs(prevVal - clamped) <= 1
                  ) {
                    return prev;
                  }
                  return { ...prev, [sessionKey]: clamped };
                });
              }}
            />
          </div>
        );
      })}
    </>
  );
}
