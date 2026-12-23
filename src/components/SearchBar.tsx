import React, { useEffect, useMemo, useRef, useState } from "react";
import { Ellipsis, File, Folder, Pin, PinOff, X } from "lucide-react";
import { FluentIcon, type FluentIconKind } from "./FluentIcons";
import type { ClipboardAttachment } from "../types/search";

type ExtBadgeGroup = "pdf" | "doc" | "sheet" | "archive" | "media" | "code" | "default";

function resolveFileExtBadge(rawExt?: string | null): {
  label: string;
  group: ExtBadgeGroup;
} | null {
  const clean = (rawExt ?? "").trim().replace(/^\.+/, "").toLowerCase();
  if (!clean) return null;
  let group: ExtBadgeGroup = "default";
  if (clean === "pdf") {
    group = "pdf";
  } else if (["doc", "docx", "rtf", "md", "txt", "odt"].includes(clean)) {
    group = "doc";
  } else if (["xls", "xlsx", "csv", "ods", "numbers"].includes(clean)) {
    group = "sheet";
  } else if (["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "dmg", "iso"].includes(clean)) {
    group = "archive";
  } else if (["mp4", "mov", "mkv", "avi", "webm", "mp3", "wav", "flac", "aac", "m4a"].includes(clean)) {
    group = "media";
  } else if (
    [
      "js", "ts", "jsx", "tsx", "json", "rs", "py", "go", "java", "c", "cpp", "h",
      "cs", "html", "css", "scss", "xml", "yaml", "yml", "toml", "sh", "bat", "ps1", "sql",
    ].includes(clean)
  ) {
    group = "code";
  }
  const upper = clean.toUpperCase();
  const label = upper.length > 4 ? upper.slice(0, 4) : upper;
  return { label, group };
}

export interface DockedPluginInfo {
  id: string;
  name: string;
  iconKind: FluentIconKind;
  iconUrl?: string | null;
  placeholder: string;
}

interface SearchBarProps {
  value: string;
  dockedPlugin: DockedPluginInfo | null;
  clipboardAttachment?: ClipboardAttachment | null;
  solo?: boolean;
  menuOpen: boolean;
  pinned?: boolean;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onInputKeyDown?: (e: React.KeyboardEvent<HTMLInputElement>) => void;
  onCompositionChange?: (composing: boolean, value: string) => void;
  onPasteAttachment?: () => void;
  onSplitClipboardAttachment?: () => void;
  onClearClipboardAttachment?: () => void;
  onExitPlugin: () => void;
  onToggleMenu: () => void;
  onCloseMenu: () => void;
  onTogglePin?: () => void;
  onOpenSettings: () => void;
  onOpenStore: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  value,
  dockedPlugin,
  clipboardAttachment = null,
  solo = false,
  menuOpen,
  pinned = false,
  inputRef,
  onChange,
  onInputKeyDown,
  onCompositionChange,
  onPasteAttachment,
  onSplitClipboardAttachment,
  onClearClipboardAttachment,
  onExitPlugin,
  onToggleMenu,
  onCloseMenu,
  onTogglePin,
  onOpenSettings,
  onOpenStore,
}) => {
  const menuWrapRef = useRef<HTMLDivElement | null>(null);
  const [dockedIconBroken, setDockedIconBroken] = useState(false);
  const [fileThumbBroken, setFileThumbBroken] = useState(false);

  useEffect(() => {
    setDockedIconBroken(false);
  }, [dockedPlugin?.iconUrl]);

  useEffect(() => {
    setFileThumbBroken(false);
  }, [clipboardAttachment]);

  useEffect(() => {
    if (!menuOpen) return;
    const handlePointerDown = (e: MouseEvent) => {
      if (
        menuWrapRef.current &&
        !menuWrapRef.current.contains(e.target as Node)
      ) {
        onCloseMenu();
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    return () => document.removeEventListener("mousedown", handlePointerDown);
  }, [menuOpen, onCloseMenu]);

  const clipboardPreview = useMemo(() => {
    if (!clipboardAttachment) return null;
    if (clipboardAttachment.kind === "text") {
      const trimmed = clipboardAttachment.text.trim();
      const singleLine = trimmed.replace(/\s+/g, " ");
      const isJsonLike =
        (trimmed.startsWith("{") && (trimmed.endsWith("}") || trimmed.includes(":"))) ||
        (trimmed.startsWith("[") && (trimmed.endsWith("]") || trimmed.includes('"')));
      const isColorLike =
        /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(trimmed) ||
        /^(?:rgba?|hsla?)\(\s*[\d.]+/i.test(trimmed);
      const isCodeLike =
        isJsonLike ||
        isColorLike ||
        /(?:=>|::|<\/[a-zA-Z]|\b(?:const|let|var|function|import|export|class|return|SELECT|INSERT|UPDATE|DELETE)\b)/i.test(
          trimmed
        ) ||
        /^(?:https?:\/\/|file:\/\/|[A-Za-z]:\\|\/[\w.-]+\/)/.test(trimmed);
      return {
        kind: "text" as const,
        text: singleLine || "(空白文本)",
        isMono: isCodeLike,
        tooltip: "点击转为文本，Backspace 或 × 删除",
      };
    }
    if (clipboardAttachment.kind === "image") {
      const dim = `${clipboardAttachment.width}×${clipboardAttachment.height}`;
      return {
        kind: "image" as const,
        thumbDataUrl: clipboardAttachment.thumbDataUrl,
        text: "图片",
        meta: dim,
        tooltip: `图片 (${dim})，Backspace 或 × 删除`,
      };
    }
    const files = clipboardAttachment.files;
    const first = files[0];
    const isSingleDir = files.length === 1 && Boolean(first?.isDir);
    const extBadge = !isSingleDir ? resolveFileExtBadge(first?.ext) : null;
    const label = first ? first.name : "文件";
    const meta = files.length > 1 ? `等 ${files.length} 项` : "";
    const tooltip = files.map((f) => f.path).join("\n");
    return {
      kind: "files" as const,
      isSingleDir,
      extBadge,
      previewDataUrl: clipboardAttachment.previewDataUrl ?? null,
      text: label,
      meta,
      tooltip: tooltip || "文件，Backspace 或 × 删除",
    };
  }, [clipboardAttachment]);

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Backspace") {
      if (dockedPlugin && value.length === 0) {
        e.preventDefault();
        onExitPlugin();
        return;
      }
      if (
        !dockedPlugin &&
        clipboardAttachment !== null &&
        (value.length === 0 ||
          (e.currentTarget.selectionStart === 0 &&
            e.currentTarget.selectionEnd === 0))
      ) {
        e.preventDefault();
        onClearClipboardAttachment?.();
        return;
      }
    }
    onInputKeyDown?.(e);
  };

  const handleInputPaste = (e: React.ClipboardEvent<HTMLInputElement>) => {
    if (dockedPlugin) return;
    const dt = e.clipboardData;
    if (!dt) return;
    const hasNonTextMedia =
      dt.files.length > 0 ||
      Array.from(dt.items || []).some((it) => it.kind === "file");
    const plainText = dt.getData("text/plain");
    if (hasNonTextMedia || plainText.length === 0) {
      e.preventDefault();
      onPasteAttachment?.();
    }
  };

  return (
    <div
      className={`search-bar ${solo ? "is-solo" : ""}`}
      data-tauri-drag-region
    >
      {dockedPlugin && (
        <button
          type="button"
          className="docked-plugin-badge"
          onClick={onExitPlugin}
          title={`退出 ${dockedPlugin.name} (Esc / Backspace)`}
        >
          {dockedPlugin.iconUrl && !dockedIconBroken ? (
            <img
              src={dockedPlugin.iconUrl}
              alt=""
              className="docked-plugin-icon-img"
              draggable={false}
              onError={() => setDockedIconBroken(true)}
            />
          ) : (
            <FluentIcon kind={dockedPlugin.iconKind} size={22} />
          )}
          <span className="docked-plugin-name">{dockedPlugin.name}</span>
          <span className="docked-plugin-close" aria-hidden="true">
            <X size={13} />
          </span>
        </button>
      )}

      {!dockedPlugin && clipboardPreview && (
        <div
          className="clipboard-attachment-pill"
          title={clipboardPreview.tooltip}
        >
          {clipboardPreview.kind === "text" ? (
            <button
              type="button"
              className="clipboard-attachment-body"
              onClick={() => onSplitClipboardAttachment?.()}
            >
              <span
                className={`clipboard-attachment-text${
                  clipboardPreview.isMono ? " is-mono" : ""
                }`}
              >
                {clipboardPreview.text}
              </span>
            </button>
          ) : clipboardPreview.kind === "image" ? (
            <div className="clipboard-attachment-body is-static">
              <img
                className="clipboard-attachment-thumb"
                src={clipboardPreview.thumbDataUrl}
                alt="剪贴板图片"
              />
              <span className="clipboard-attachment-text">
                {clipboardPreview.text}
              </span>
              <span className="clipboard-attachment-meta">
                {clipboardPreview.meta}
              </span>
            </div>
          ) : (
            <div className="clipboard-attachment-body is-static">
              {clipboardPreview.previewDataUrl && !fileThumbBroken ? (
                <img
                  className="clipboard-attachment-thumb"
                  src={clipboardPreview.previewDataUrl}
                  alt={clipboardPreview.text}
                  onError={() => setFileThumbBroken(true)}
                />
              ) : clipboardPreview.isSingleDir ? (
                <span className="clipboard-attachment-icon" aria-hidden="true">
                  <Folder size={15} />
                </span>
              ) : clipboardPreview.extBadge ? (
                <span
                  className={`clipboard-attachment-ext-badge is-${clipboardPreview.extBadge.group}${
                    clipboardPreview.extBadge.label.length >= 4 ? " is-compact" : ""
                  }`}
                  aria-hidden="true"
                >
                  {clipboardPreview.extBadge.label}
                </span>
              ) : (
                <span className="clipboard-attachment-icon" aria-hidden="true">
                  <File size={15} />
                </span>
              )}
              <span className="clipboard-attachment-text">
                {clipboardPreview.text}
              </span>
              {clipboardPreview.meta && (
                <span className="clipboard-attachment-meta">
                  {clipboardPreview.meta}
                </span>
              )}
            </div>
          )}
          <button
            type="button"
            className="clipboard-attachment-close"
            onClick={(e) => {
              e.stopPropagation();
              onClearClipboardAttachment?.();
            }}
            title="删除剪贴板内容"
            aria-label="删除剪贴板内容"
          >
            <X size={12} />
          </button>
        </div>
      )}

      <input
        ref={inputRef}
        type="text"
        className="search-input"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onCompositionStart={(e) =>
          onCompositionChange?.(true, (e.target as HTMLInputElement).value)
        }
        onCompositionEnd={(e) =>
          onCompositionChange?.(false, (e.target as HTMLInputElement).value)
        }
        onKeyDown={handleInputKeyDown}
        onPaste={handleInputPaste}
        placeholder={
          dockedPlugin
            ? dockedPlugin.placeholder
            : clipboardAttachment !== null
            ? "输入关键词筛选，或回车执行"
            : "搜索应用、插件或命令"
        }
        autoFocus
        spellCheck={false}
        autoComplete="off"
      />

      {value.length > 0 && (
        <button
          type="button"
          className="search-clear-btn"
          onClick={() => {
            onChange("");
            if (!dockedPlugin) {
              onClearClipboardAttachment?.();
            }
            inputRef.current?.focus();
          }}
          title="清空输入"
          aria-label="清空输入"
        >
          <X size={15} />
        </button>
      )}

      <div ref={menuWrapRef} className="search-menu-wrap">
        <button
          type="button"
          className={`search-menu-trigger ${menuOpen ? "is-open" : ""} ${pinned ? "is-pinned" : ""}`}
          onClick={onToggleMenu}
          title={pinned ? "已钉在前台 · 更多" : "更多"}
          aria-label="更多入口"
          aria-expanded={menuOpen}
          aria-haspopup="menu"
        >
          <Ellipsis size={17} />
          {pinned && <span className="search-menu-pin-dot" aria-hidden="true" />}
        </button>

        {menuOpen && (
          <div className="win11-flyout-menu" role="menu">
            <button
              type="button"
              role="menuitem"
              className="flyout-menu-item"
              onClick={() => {
                onCloseMenu();
                onOpenSettings();
              }}
            >
              <FluentIcon kind="settings" size={18} />
              <span>软件设置</span>
            </button>
            <button
              type="button"
              role="menuitem"
              className="flyout-menu-item"
              onClick={() => {
                onCloseMenu();
                onOpenStore();
              }}
            >
              <FluentIcon kind="store" size={18} />
              <span>插件商店</span>
            </button>
            <div className="flyout-menu-divider" role="separator" />
            <button
              type="button"
              role="menuitemcheckbox"
              aria-checked={pinned}
              className={`flyout-menu-item ${pinned ? "is-active" : ""}`}
              onClick={() => {
                onCloseMenu();
                onTogglePin?.();
              }}
            >
              {pinned ? <PinOff size={16} /> : <Pin size={16} />}
              <span>{pinned ? "取消钉住" : "钉在前台"}</span>
            </button>
          </div>
        )}
      </div>
    </div>
  );
};
