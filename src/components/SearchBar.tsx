import React, { useEffect, useMemo, useRef } from "react";
import { Ellipsis, X } from "lucide-react";
import { FluentIcon, type FluentIconKind } from "./FluentIcons";

export interface DockedPluginInfo {
  id: string;
  name: string;
  iconKind: FluentIconKind;
  placeholder: string;
}

interface SearchBarProps {
  value: string;
  dockedPlugin: DockedPluginInfo | null;
  clipboardAttachment?: string | null;
  solo?: boolean;
  menuOpen: boolean;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onCompositionChange?: (composing: boolean, value: string) => void;
  onSplitClipboardAttachment?: () => void;
  onClearClipboardAttachment?: () => void;
  onExitPlugin: () => void;
  onToggleMenu: () => void;
  onCloseMenu: () => void;
  onOpenSettings: () => void;
  onOpenStore: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  value,
  dockedPlugin,
  clipboardAttachment = null,
  solo = false,
  menuOpen,
  inputRef,
  onChange,
  onCompositionChange,
  onSplitClipboardAttachment,
  onClearClipboardAttachment,
  onExitPlugin,
  onToggleMenu,
  onCloseMenu,
  onOpenSettings,
  onOpenStore,
}) => {
  const menuWrapRef = useRef<HTMLDivElement | null>(null);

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
    const trimmed = clipboardAttachment.trim();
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
      text: singleLine || "(空白文本)",
      isMono: isCodeLike,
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
      }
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
          <FluentIcon kind={dockedPlugin.iconKind} size={22} />
          <span className="docked-plugin-name">{dockedPlugin.name}</span>
          <span className="docked-plugin-close" aria-hidden="true">
            <X size={13} />
          </span>
        </button>
      )}

      {!dockedPlugin && clipboardPreview && (
        <div
          className="clipboard-attachment-pill"
          title="点击拆分为普通文本放入搜索框；按 Backspace 或点击右侧 × 整块删除"
        >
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
        placeholder={
          dockedPlugin
            ? dockedPlugin.placeholder
            : clipboardAttachment !== null
            ? "追加关键词筛选插件，或直接回车..."
            : "搜索应用、插件或命令..."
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
          className={`search-menu-trigger ${menuOpen ? "is-open" : ""}`}
          onClick={onToggleMenu}
          title="更多入口（偏好设置 / 插件商店）"
          aria-label="更多入口"
          aria-expanded={menuOpen}
          aria-haspopup="menu"
        >
          <Ellipsis size={17} />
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
          </div>
        )}
      </div>
    </div>
  );
};
