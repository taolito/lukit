import React from "react";
import { X } from "lucide-react";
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
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onExitPlugin: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  value,
  dockedPlugin,
  solo = false,
  inputRef,
  onChange,
  onExitPlugin,
}) => {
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
    </div>
  );
};
