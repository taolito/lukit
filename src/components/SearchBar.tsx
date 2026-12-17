import React, { useEffect, useRef } from "react";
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
  solo?: boolean;
  menuOpen: boolean;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onCompositionChange?: (composing: boolean, value: string) => void;
  onExitPlugin: () => void;
  onToggleMenu: () => void;
  onCloseMenu: () => void;
  onOpenSettings: () => void;
  onOpenStore: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  value,
  dockedPlugin,
  solo = false,
  menuOpen,
  inputRef,
  onChange,
  onCompositionChange,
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

  const handleInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Backspace" && dockedPlugin && value.length === 0) {
      e.preventDefault();
      onExitPlugin();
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
