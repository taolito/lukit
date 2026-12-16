import React from "react";
import { Search } from "lucide-react";

interface SearchBarProps {
  query: string;
  inputRef: React.RefObject<HTMLInputElement>;
  onChange: (value: string) => void;
}

export const SearchBar: React.FC<SearchBarProps> = ({
  query,
  inputRef,
  onChange,
}) => {
  return (
    <header className="search-bar" data-tauri-drag-region>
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
    </header>
  );
};
