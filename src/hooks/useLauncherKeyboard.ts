import {
  useCallback,
  useEffect,
  type Dispatch,
  type KeyboardEvent as ReactKeyboardEvent,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import type { HostForwardKey, PluginHostViewHandle } from "../components/PluginHostView";
import type { ClipboardAttachment, PluginSession, SearchResult } from "../types/search";
import {
  DEFAULT_PLUGIN_INPUT_CONFIG,
  getPluginSessionKey,
  type ActiveMode,
  type PluginInputConfig,
} from "../utils/launcherLayout";

export interface UseLauncherKeyboardParams {
  mode: ActiveMode;
  menuOpen: boolean;
  displayedItems: SearchResult[];
  gridColumns: number;
  selectedIndex: number;
  query: string;
  clipboardAttachment: ClipboardAttachment | null;

  modeRef: MutableRefObject<ActiveMode>;
  activePluginRef: MutableRefObject<PluginSession | null>;
  isComposingRef: MutableRefObject<boolean>;
  pluginHostHandlesRef: MutableRefObject<Map<string, PluginHostViewHandle>>;
  pluginInputRef: MutableRefObject<string>;
  pluginInputTimerRef: MutableRefObject<number | null>;
  pluginSubmitSeqRef: MutableRefObject<number>;
  pluginInputConfigsRef: MutableRefObject<Record<string, PluginInputConfig>>;

  setMenuOpen: Dispatch<SetStateAction<boolean>>;
  setQuery: Dispatch<SetStateAction<string>>;
  setCommittedQuery: Dispatch<SetStateAction<string>>;
  setSearchActive: Dispatch<SetStateAction<boolean>>;
  setClipboardAttachment: Dispatch<SetStateAction<ClipboardAttachment | null>>;
  setSelectedIndex: Dispatch<SetStateAction<number>>;
  setCommittedPluginInput: Dispatch<SetStateAction<string>>;

  executeItem: (
    id: string,
    matchedByRule?: boolean,
    openInWindow?: boolean
  ) => Promise<void>;
  exitPluginMode: () => void;
  clearPluginInputTimer: () => void;
}

export function useLauncherKeyboard(p: UseLauncherKeyboardParams) {
  const {
    mode,
    menuOpen,
    displayedItems,
    gridColumns,
    selectedIndex,
    query,
    clipboardAttachment,
    modeRef,
    activePluginRef,
    isComposingRef,
    pluginHostHandlesRef,
    pluginInputRef,
    pluginInputTimerRef,
    pluginSubmitSeqRef,
    pluginInputConfigsRef,
    setMenuOpen,
    setQuery,
    setCommittedQuery,
    setSearchActive,
    setClipboardAttachment,
    setSelectedIndex,
    setCommittedPluginInput,
    executeItem,
    exitPluginMode,
    clearPluginInputTimer,
  } = p;

  // 全局 window 键盘监听：确保点击设置/商店下方任意非输入区域后，按 Esc 依然能立即退出
  useEffect(() => {
    const onGlobalKeyDown = async (e: KeyboardEvent) => {
      if (document.body.dataset.recordingHotkey === "true") {
        return;
      }
      // 中文等输入法正在拼写选词时，不拦截方向键、回车或 Esc，交由输入法候选框处理
      if (isComposingRef.current || e.isComposing || e.keyCode === 229) {
        return;
      }

      if (e.key === "Escape") {
        e.preventDefault();
        if (menuOpen) {
          setMenuOpen(false);
        } else if (mode !== "search") {
          exitPluginMode();
        } else if (query.length > 0 || clipboardAttachment !== null) {
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setSelectedIndex(0);
        } else {
          await invoke("hide_window");
        }
        return;
      }

      if (mode !== "search" || displayedItems.length === 0) return;

      if (e.key === "ArrowRight") {
        e.preventDefault();
        setSelectedIndex((prev) => (prev + 1) % displayedItems.length);
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        setSelectedIndex(
          (prev) => (prev - 1 + displayedItems.length) % displayedItems.length
        );
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev + gridColumns < displayedItems.length
            ? prev + gridColumns
            : (prev + 1) % displayedItems.length
        );
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((prev) =>
          prev >= gridColumns
            ? prev - gridColumns
            : (prev - 1 + displayedItems.length) % displayedItems.length
        );
      } else if (e.key === "Enter") {
        e.preventDefault();
        const target = displayedItems[selectedIndex];
        if (target) {
          await executeItem(
            target.item.id,
            Boolean(
              target.matchedByRegex || target.matchedByOver || target.matchedByAttachment
            ),
            e.ctrlKey || e.metaKey
          );
        }
      }
    };

    window.addEventListener("keydown", onGlobalKeyDown);
    return () => window.removeEventListener("keydown", onGlobalKeyDown);
  }, [
    mode,
    menuOpen,
    displayedItems,
    gridColumns,
    selectedIndex,
    query,
    clipboardAttachment,
    executeItem,
    exitPluginMode,
    clearPluginInputTimer,
  ]);

  const handleSearchInputKeyDown = useCallback(
    (e: ReactKeyboardEvent<HTMLInputElement>) => {
      if (modeRef.current !== "plugin" || !activePluginRef.current) return;
      if (document.body.dataset.recordingHotkey === "true") return;
      if (menuOpen) return;
      if (isComposingRef.current || e.nativeEvent.isComposing || e.keyCode === 229) {
        return;
      }

      const activeKey = getPluginSessionKey(activePluginRef.current);
      if (!activeKey) return;
      const hostHandle = pluginHostHandlesRef.current.get(activeKey);
      const modifiers = {
        ctrl: e.ctrlKey,
        meta: e.metaKey,
        shift: e.shiftKey,
        alt: e.altKey,
      };

      if (e.key === "Enter") {
        e.preventDefault();
        if (e.repeat) return;
        const currentVal = pluginInputRef.current;
        const hadPendingDebounce = pluginInputTimerRef.current !== null;
        if (hadPendingDebounce) {
          clearPluginInputTimer();
          setCommittedPluginInput(currentVal);
        }
        const seq = ++pluginSubmitSeqRef.current;
        hostHandle?.dispatchInputSubmit({
          value: currentVal,
          modifiers,
          seq,
          flushInput: hadPendingDebounce,
        });
        return;
      }

      const cfg =
        pluginInputConfigsRef.current[activeKey] ?? DEFAULT_PLUGIN_INPUT_CONFIG;
      if (cfg.forwardKeys.includes(e.key as HostForwardKey)) {
        e.preventDefault();
        hostHandle?.dispatchInputKeyDown({
          key: e.key as HostForwardKey,
          code: e.code,
          value: pluginInputRef.current,
          modifiers,
          repeat: e.repeat,
        });
      }
    },
    [menuOpen, clearPluginInputTimer]
  );

  return { handleSearchInputKeyDown };
}
