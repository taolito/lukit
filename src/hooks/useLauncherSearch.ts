import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { toDisplayText } from "../utils/whitespaceText";
import type {
  ClipboardAttachment,
  ExecuteResponse,
  PluginSession,
  SearchResult,
} from "../types/search";

let hasAsyncInlineProvidersFlag = false;

/** 由 bootstrap 与 index-updated 更新：无 Kind B 插件时搜索阶段 0 额外 IPC */
export function setHasAsyncInlineProviders(enabled: boolean): void {
  hasAsyncInlineProvidersFlag = enabled;
}
import {
  DEFAULT_PLUGIN_INPUT_CONFIG,
  getPluginSessionKey,
  toSearchAttachmentContext,
  type ActiveMode,
  type PluginInputConfig,
} from "../utils/launcherLayout";
import {
  markPluginDeactivated,
  upsertMountedPlugin,
  type MountedPluginEntry,
} from "../utils/pluginPool";

export interface UseLauncherSearchParams {
  mode: ActiveMode;
  modeRef: MutableRefObject<ActiveMode>;
  mainWindowVisible: boolean;
  activePluginRef: MutableRefObject<PluginSession | null>;
  isComposingRef: MutableRefObject<boolean>;
  pluginEnterSeqRef: MutableRefObject<number>;
  pluginInputConfigsRef: MutableRefObject<Record<string, PluginInputConfig>>;
  setMode: Dispatch<SetStateAction<ActiveMode>>;
  setActivePlugin: Dispatch<SetStateAction<PluginSession | null>>;
  setMountedPlugins: Dispatch<SetStateAction<MountedPluginEntry[]>>;
  setPluginInput: Dispatch<SetStateAction<string>>;
  setPluginInputImmediate: (nextValue: string) => void;
  schedulePluginInputCommit: (
    nextValue: string,
    sessionKey?: string | null
  ) => void;
  clearPluginInputTimer: () => void;
  scheduleInputFocus: (opts?: { select?: boolean; caretPos?: number }) => void;
  flashStatus: (msg: string, ms?: number) => boolean;
  unpinAndResetPinnedPlugin: () => void;
}

export function useLauncherSearch({
  mode,
  modeRef,
  mainWindowVisible,
  activePluginRef,
  isComposingRef,
  pluginEnterSeqRef,
  pluginInputConfigsRef,
  setMode,
  setActivePlugin,
  setMountedPlugins,
  setPluginInput,
  setPluginInputImmediate,
  schedulePluginInputCommit,
  clearPluginInputTimer,
  scheduleInputFocus,
  flashStatus,
  unpinAndResetPinnedPlugin,
}: UseLauncherSearchParams) {
  const [query, setQuery] = useState("");
  const [committedQuery, setCommittedQuery] = useState("");
  const [clipboardAttachment, setClipboardAttachment] =
    useState<ClipboardAttachment | null>(null);
  const [recentItems, setRecentItems] = useState<SearchResult[]>([]);
  const [searchResults, setSearchResults] = useState<SearchResult[]>([]);
  const [searchActive, setSearchActive] = useState(false);
  const [selectedIndex, setSelectedIndex] = useState(0);

  const queryRef = useRef(query);
  const clipboardAttachmentRef = useRef<ClipboardAttachment | null>(
    clipboardAttachment
  );
  const searchTimerRef = useRef<number | null>(null);
  const inlineTimerRef = useRef<number | null>(null);
  const searchSeqRef = useRef<number>(0);
  const attachmentSeqRef = useRef<number>(0);
  const executeItemRef = useRef<
    (id: string, matchedByRegex?: boolean, asAdmin?: boolean) => Promise<void>
  >(async () => {});

  queryRef.current = query;
  clipboardAttachmentRef.current = clipboardAttachment;

  const isGlobalSearch = mode === "search";
  const hasCommittedQuery =
    committedQuery.trim().length > 0 || clipboardAttachment !== null;
  const hasQuery = hasCommittedQuery && searchActive;

  // 切出搜索态或主窗隐藏时立即取消待触发的搜索/Kind B 行内预览防抖定时并使在途请求失效，杜绝隐藏后唤醒 Sidecar
  useEffect(() => {
    if (mode === "search" && mainWindowVisible) return;
    searchSeqRef.current += 1;
    if (searchTimerRef.current !== null) {
      window.clearTimeout(searchTimerRef.current);
      searchTimerRef.current = null;
    }
    if (inlineTimerRef.current !== null) {
      window.clearTimeout(inlineTimerRef.current);
      inlineTimerRef.current = null;
    }
  }, [mode, mainWindowVisible]);

  useEffect(() => {
    return () => {
      if (searchTimerRef.current !== null) {
        window.clearTimeout(searchTimerRef.current);
        searchTimerRef.current = null;
      }
      if (inlineTimerRef.current !== null) {
        window.clearTimeout(inlineTimerRef.current);
        inlineTimerRef.current = null;
      }
    };
  }, []);

  const loadRecent = useCallback(async () => {
    try {
      const list = await invoke<SearchResult[]>("get_recent_items");
      setRecentItems(list);
    } catch (err) {
      console.error("[lukit] get_recent_items failed:", err);
    }
  }, []);

  const runSearch = useCallback(
    async (
      q: string,
      pluginsFirst = false,
      attachment: ClipboardAttachment | null = null
    ) => {
      const seq = ++searchSeqRef.current;
      if (inlineTimerRef.current !== null) {
        window.clearTimeout(inlineTimerRef.current);
        inlineTimerRef.current = null;
      }
      const attachmentCtx = toSearchAttachmentContext(attachment);
      if (!q.trim() && attachmentCtx === null) {
        setSearchActive(false);
        setSearchResults([]);
        setSelectedIndex(0);
        return;
      }
      try {
        const list = await invoke<SearchResult[]>("search_items", {
          query: q,
          limit: 30,
          pluginsFirst,
          attachment: attachmentCtx,
        });
        if (seq !== searchSeqRef.current) return;
        setSearchResults(list);
        setSearchActive(true);
        setSelectedIndex(0);

        // Kind B 异步无头行内预览：仅当已启用此类插件且无附件时防抖增量回填（不阻塞本地应用搜索）
        if (
          hasAsyncInlineProvidersFlag &&
          attachmentCtx === null &&
          q.trim().length >= 2
        ) {
          inlineTimerRef.current = window.setTimeout(() => {
            inlineTimerRef.current = null;
            invoke<SearchResult[]>("query_plugin_inline_previews", {
              query: q,
              limit: 6,
            })
              .then((previews) => {
                if (seq !== searchSeqRef.current || previews.length === 0) return;
                const previewCopyValues = new Set(
                  previews
                    .map((p) => p.inlinePreview?.copyValue)
                    .filter((v): v is string => typeof v === "string")
                );
                const filtered = list.filter(
                  (item) =>
                    !(
                      item.item.id.startsWith("cmd:inline-copy:") &&
                      item.inlinePreview &&
                      !item.inlinePreview.pluginId &&
                      previewCopyValues.has(item.inlinePreview.copyValue)
                    )
                );
                const next = [...previews, ...filtered];
                const insertedDelta = Math.max(0, next.length - list.length);
                setSearchResults(next);
                // 若用户已按方向键下移选中某个应用，前置插入预览时同步平移选中下标，避免回车误触
                setSelectedIndex((idx) => (idx > 0 ? idx + insertedDelta : 0));
              })
              .catch(() => {});
          }, 120);
        }
      } catch (err) {
        if (seq === searchSeqRef.current) {
          console.error("[lukit] search_items failed:", err);
        }
      }
    },
    []
  );

  const checkNewClipboard = useCallback(async () => {
    try {
      const nextAttachment = await invoke<ClipboardAttachment | null>(
        "consume_new_clipboard_attachment"
      );
      if (nextAttachment && modeRef.current === "search") {
        setClipboardAttachment(nextAttachment);
      }
    } catch (err) {
      console.error("[lukit] consume_new_clipboard_attachment failed:", err);
    }
  }, [modeRef]);

  const handlePasteClipboardAttachment = useCallback(async () => {
    if (modeRef.current !== "search") return;
    try {
      const nextAttachment = await invoke<ClipboardAttachment | null>(
        "read_clipboard_attachment"
      );
      if (!nextAttachment) return;
      if (nextAttachment.kind === "text") {
        const rawText = nextAttachment.text;
        const next = queryRef.current ? `${queryRef.current}${rawText}` : rawText;
        setQuery(next);
        setCommittedQuery(next);
        scheduleInputFocus({ caretPos: toDisplayText(next).length });
      } else {
        setClipboardAttachment(nextAttachment);
      }
    } catch (err) {
      console.error("[lukit] read_clipboard_attachment failed:", err);
    }
  }, [modeRef, scheduleInputFocus]);

  useEffect(() => {
    if (mode !== "search") return;
    if (searchTimerRef.current !== null) {
      window.clearTimeout(searchTimerRef.current);
      searchTimerRef.current = null;
    }
    const hasAttachment = clipboardAttachment !== null;
    const effectiveQuery =
      clipboardAttachment?.kind === "text" && committedQuery.trim().length === 0
        ? clipboardAttachment.text
        : committedQuery;
    const pluginsFirst = hasAttachment;
    runSearch(effectiveQuery, pluginsFirst, clipboardAttachment);
  }, [mode, committedQuery, clipboardAttachment, runSearch]);

  const handleSplitClipboardAttachment = useCallback(() => {
    const attached = clipboardAttachmentRef.current;
    if (attached === null || attached.kind !== "text") return;
    const rawText = attached.text;
    const current = queryRef.current;
    const combined = current ? `${rawText} ${current}` : rawText;
    setClipboardAttachment(null);
    setQuery(combined);
    setCommittedQuery(combined);
    scheduleInputFocus({ caretPos: toDisplayText(combined).length });
  }, [scheduleInputFocus]);

  const handleClearClipboardAttachment = useCallback(() => {
    setClipboardAttachment(null);
    scheduleInputFocus();
  }, [scheduleInputFocus]);

  const executeItem = useCallback(
    async (id: string, matchedByRegex = false, asAdmin = false) => {
      const attached = clipboardAttachmentRef.current;
      try {
        const resp = await invoke<ExecuteResponse>("execute_item", {
          id,
          asAdmin,
          input: queryRef.current || undefined,
          attachment: attached ?? undefined,
        });
        if (resp.openView === "store") {
          setMode("store");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "task-manager") {
          setMode("task-manager");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "settings") {
          setMode("settings");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          scheduleInputFocus();
        } else if (resp.openView === "plugin" && resp.pluginSession) {
          const enterSeq = ++pluginEnterSeqRef.current;
          const seedPolicy = resp.pluginSession.seedInputFromAttachment ?? "none";
          const carryInput =
            attached !== null
              ? seedPolicy === "all"
                ? attached.kind === "text"
                  ? attached.text
                  : attached.kind === "files"
                  ? attached.files.map((f) => f.path).join("\n")
                  : attached.filePath ?? ""
                : seedPolicy === "text" && attached.kind === "text"
                ? attached.text
                : ""
              : matchedByRegex
              ? queryRef.current
              : "";
          const nextSession: PluginSession = attached
            ? {
                ...resp.pluginSession,
                enterSeq,
                attachment: attached,
                attachmentSeq: ++attachmentSeqRef.current,
              }
            : {
                ...resp.pluginSession,
                enterSeq,
              };
          setActivePlugin(nextSession);
          setMountedPlugins((prev) =>
            upsertMountedPlugin(prev, nextSession, enterSeq)
          );
          setMode("plugin");
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate(carryInput);
          scheduleInputFocus();
        } else if (resp.shouldHide) {
          setMode("search");
          setActivePlugin(null);
          setQuery("");
          setCommittedQuery("");
          setSearchActive(false);
          setClipboardAttachment(null);
          setPluginInputImmediate("");
          setSearchResults([]);
          setSelectedIndex(0);
          loadRecent();
        } else {
          flashStatus(resp.message);
          loadRecent();
          if (queryRef.current.trim() || clipboardAttachmentRef.current !== null) {
            const cur = clipboardAttachmentRef.current;
            const eff =
              cur?.kind === "text" && queryRef.current.trim().length === 0
                ? cur.text
                : queryRef.current;
            runSearch(eff, cur !== null, cur);
          }
        }
      } catch (err) {
        flashStatus(`执行失败：${String(err)}`, 4000);
      }
    },
    [
      flashStatus,
      loadRecent,
      pluginEnterSeqRef,
      runSearch,
      scheduleInputFocus,
      setActivePlugin,
      setMode,
      setMountedPlugins,
      setPluginInputImmediate,
    ]
  );
  executeItemRef.current = executeItem;

  const openBuiltinView = useCallback(
    (targetMode: "settings" | "store" | "task-manager", commandId: string) => {
      if (modeRef.current === "plugin") {
        const exitingKey = activePluginRef.current
          ? getPluginSessionKey(activePluginRef.current)
          : null;
        unpinAndResetPinnedPlugin();
        if (exitingKey) {
          setMountedPlugins((prev) => markPluginDeactivated(prev, exitingKey));
        }
      }
      setMode(targetMode);
      setActivePlugin(null);
      setQuery("");
      setCommittedQuery("");
      setSearchActive(false);
      setClipboardAttachment(null);
      setPluginInputImmediate("");
      scheduleInputFocus();
      void invoke("execute_item", { id: commandId })
        .then(() => loadRecent())
        .catch(() => {});
    },
    [
      activePluginRef,
      loadRecent,
      modeRef,
      scheduleInputFocus,
      setActivePlugin,
      setMode,
      setMountedPlugins,
      setPluginInputImmediate,
      unpinAndResetPinnedPlugin,
    ]
  );

  const handleSearchValueChange = useCallback(
    (val: string) => {
      if (isGlobalSearch) {
        setQuery(val);
        if (!isComposingRef.current) {
          setCommittedQuery(val);
        }
      } else if (mode === "plugin") {
        setPluginInput(val);
        const activeKey = getPluginSessionKey(activePluginRef.current);
        const cfg =
          (activeKey ? pluginInputConfigsRef.current[activeKey] : undefined) ??
          DEFAULT_PLUGIN_INPUT_CONFIG;
        if (!isComposingRef.current || cfg.emitDuringComposition) {
          schedulePluginInputCommit(val, activeKey);
        } else {
          clearPluginInputTimer();
        }
      } else {
        setPluginInput(val);
      }
    },
    [
      activePluginRef,
      clearPluginInputTimer,
      isComposingRef,
      isGlobalSearch,
      mode,
      pluginInputConfigsRef,
      schedulePluginInputCommit,
      setPluginInput,
    ]
  );

  const handleSearchCompositionChange = useCallback(
    (composing: boolean, val: string) => {
      isComposingRef.current = composing;
      if (composing) {
        if (searchTimerRef.current !== null) {
          window.clearTimeout(searchTimerRef.current);
          searchTimerRef.current = null;
        }
        if (modeRef.current === "plugin") {
          const activeKey = getPluginSessionKey(activePluginRef.current);
          const cfg =
            (activeKey ? pluginInputConfigsRef.current[activeKey] : undefined) ??
            DEFAULT_PLUGIN_INPUT_CONFIG;
          if (!cfg.emitDuringComposition) {
            clearPluginInputTimer();
          }
        }
      } else if (isGlobalSearch) {
        setQuery(val);
        setCommittedQuery(val);
      } else if (modeRef.current === "plugin") {
        setPluginInput(val);
        schedulePluginInputCommit(
          val,
          getPluginSessionKey(activePluginRef.current)
        );
      }
    },
    [
      activePluginRef,
      clearPluginInputTimer,
      isComposingRef,
      isGlobalSearch,
      modeRef,
      pluginInputConfigsRef,
      schedulePluginInputCommit,
      setPluginInput,
    ]
  );

  return {
    query,
    setQuery,
    queryRef,
    committedQuery,
    setCommittedQuery,
    clipboardAttachment,
    setClipboardAttachment,
    clipboardAttachmentRef,
    recentItems,
    setRecentItems,
    searchResults,
    setSearchResults,
    searchActive,
    setSearchActive,
    selectedIndex,
    setSelectedIndex,
    isGlobalSearch,
    hasQuery,
    executeItemRef,
    loadRecent,
    runSearch,
    checkNewClipboard,
    handlePasteClipboardAttachment,
    handleSplitClipboardAttachment,
    handleClearClipboardAttachment,
    executeItem,
    openBuiltinView,
    handleSearchValueChange,
    handleSearchCompositionChange,
  };
}
