import React from "react";
import { Search, Settings, Store } from "lucide-react";

interface SearchBarProps {
  query: string;
  compact?: boolean;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onOpenStore: () => void;
  onOpenSettings: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  query,
  compact = false,
  inputRef,
  onChange,
  onOpenStore,
  onOpenSettings,
}) => {
  return (
    <header
      className={`search-bar-wrap ${compact ? "is-compact" : ""}`}
      data-tauri-drag-region
    >
      <div className="search-bar">
        <Search size={20} strokeWidth={2.2} className="search-icon" />
        <input
          ref={inputRef}
          type="text"
          className="search-input"
          value={query}
          onChange={(e) => onChange(e.target.value)}
          placeholder="搜索应用、插件或命令（支持全拼 / 首字母）..."
          autoFocus
          spellCheck={false}
          autoComplete="off"
        />
        {!query && <span className="kbd-hint">Alt + Space</span>}
      </div>
      <button
        className="icon-btn round"
        onClick={onOpenStore}
        title="插件商店"
      >
        <Store size={18} />
      </button>
      <button
        className="icon-btn round"
        onClick={onOpenSettings}
        title="偏好设置与 MD3 配色方案"
      >
        <Settings size={18} />
      </button>
    </header>
  );
};
