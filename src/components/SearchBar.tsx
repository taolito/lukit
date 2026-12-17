import React from "react";
import { Search, Settings } from "lucide-react";

interface SearchBarProps {
  query: string;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
  onOpenSettings: () => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  query,
  inputRef,
  onChange,
  onOpenSettings,
}) => {
  return (
    <header className="search-bar-wrap" data-tauri-drag-region>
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
        <span className="kbd-hint">Alt + Space</span>
      </div>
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
