import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  ChevronDown,
  Info,
  Search,
  X,
} from "lucide-react";
import type { ThemeMode } from "../../types/config";

export interface SettingsCardProps {
  icon?: React.ReactNode;
  title: string;
  description?: string;
  action?: React.ReactNode;
  children?: React.ReactNode;
  disabled?: boolean;
  className?: string;
  settingId?: string;
}

/**
 * WinUI 3 标准设置卡：左侧 16px 图标 + 标题/副标题 + 右侧操作区，可选下方扩展区
 */
export const SettingsCard: React.FC<SettingsCardProps> = ({
  icon,
  title,
  description,
  action,
  children,
  disabled = false,
  className = "",
  settingId,
}) => {
  return (
    <div
      data-setting-id={settingId}
      className={`win-settings-card ${disabled ? "is-disabled" : ""} ${className}`.trim()}
    >
      <div className="win-settings-card-header">
        {icon && <span className="win-settings-card-icon">{icon}</span>}
        <div className="win-settings-card-text">
          <div className="win-settings-card-title">{title}</div>
          {description && (
            <div className="win-settings-card-desc">{description}</div>
          )}
        </div>
        {action && <div className="win-settings-card-action">{action}</div>}
      </div>
      {children && <div className="win-settings-card-body">{children}</div>}
    </div>
  );
};

export interface SettingsGroupProps {
  title?: string;
  action?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
  settingId?: string;
}

/**
 * Fluent 2 分组容器：可选小节标题 + 统一圆角卡片，内部连续子项以细分割线隔开
 */
export const SettingsGroup: React.FC<SettingsGroupProps> = ({
  title,
  action,
  children,
  className = "",
  settingId,
}) => {
  return (
    <div
      data-setting-id={settingId}
      className={`win-group ${className}`.trim()}
    >
      {(title || action) && (
        <div className="win-group-header">
          {title && <div className="win-group-title">{title}</div>}
          {action && <div className="win-group-header-action">{action}</div>}
        </div>
      )}
      <div className="win-group-surface">{children}</div>
    </div>
  );
};

export interface SettingsRowProps {
  icon?: React.ReactNode;
  title: string;
  description?: string;
  badge?: React.ReactNode;
  action?: React.ReactNode;
  children?: React.ReactNode;
  sub?: boolean;
  className?: string;
  settingId?: string;
}

/**
 * 分组容器内的单条设置行（支持常规行与缩进子项行）
 */
export const SettingsRow: React.FC<SettingsRowProps> = ({
  icon,
  title,
  description,
  badge,
  action,
  children,
  sub = false,
  className = "",
  settingId,
}) => {
  return (
    <div
      data-setting-id={settingId}
      className={`win-row ${sub ? "is-sub" : ""} ${className}`.trim()}
    >
      <div className="win-row-main">
        {icon && <span className="win-settings-card-icon">{icon}</span>}
        <div className="win-settings-card-text">
          <div className="win-row-title-line">
            <span className="win-settings-card-title">{title}</span>
            {badge}
          </div>
          {description && (
            <div className="win-settings-card-desc">{description}</div>
          )}
        </div>
        {action && <div className="win-settings-card-action">{action}</div>}
      </div>
      {children && <div className="win-row-extra">{children}</div>}
    </div>
  );
};

export interface SettingsExpanderProps {
  icon?: React.ReactNode;
  title: string;
  description?: string;
  badge?: React.ReactNode;
  action?: React.ReactNode;
  expanded: boolean;
  children: React.ReactNode;
  className?: string;
  settingId?: string;
}

/**
 * WinUI 3 SettingsExpander：父级控制行 + 内凹子项面板，明确表达「开启后才生效」的从属层级
 */
export const SettingsExpander: React.FC<SettingsExpanderProps> = ({
  icon,
  title,
  description,
  badge,
  action,
  expanded,
  children,
  className = "",
  settingId,
}) => {
  return (
    <div
      data-setting-id={settingId}
      className={`win-expander ${expanded ? "is-expanded" : ""} ${className}`.trim()}
    >
      <div className="win-expander-head">
        {icon && <span className="win-settings-card-icon">{icon}</span>}
        <div className="win-settings-card-text">
          <div className="win-row-title-line">
            <span className="win-settings-card-title">{title}</span>
            {badge}
          </div>
          {description && (
            <div className="win-settings-card-desc">{description}</div>
          )}
        </div>
        {action && <div className="win-settings-card-action">{action}</div>}
      </div>
      {expanded && <div className="win-expander-body">{children}</div>}
    </div>
  );
};

export type BannerTone = "success" | "error" | "warning" | "info";

export interface InlineBannerProps {
  tone: BannerTone;
  message: string;
  detail?: string | null;
  onDismiss?: () => void;
  className?: string;
}

/**
 * 统一内联反馈条（替代静默失败，用于测试连接、同步状态、快捷键冲突、更新结果等）
 */
export const InlineBanner: React.FC<InlineBannerProps> = ({
  tone,
  message,
  detail,
  onDismiss,
  className = "",
}) => {
  const Icon =
    tone === "success"
      ? CheckCircle2
      : tone === "error" || tone === "warning"
        ? AlertTriangle
        : Info;
  return (
    <div
      className={`win-inline-banner is-${tone} ${className}`.trim()}
      role={tone === "error" ? "alert" : "status"}
    >
      <Icon size={14} className="win-inline-banner-icon" />
      <div className="win-inline-banner-text">
        <div className="win-inline-banner-msg">{message}</div>
        {detail && <div className="win-inline-banner-detail">{detail}</div>}
      </div>
      {onDismiss && (
        <button
          type="button"
          className="win-inline-banner-close"
          onClick={onDismiss}
          aria-label="关闭提示"
        >
          <X size={12} />
        </button>
      )}
    </div>
  );
};

export interface WinToggleSwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  ariaLabel: string;
  disabled?: boolean;
}

/**
 * Windows 11 原生风格 ToggleSwitch：40x20px 胶囊开关 + 左侧「开 / 关」状态文本
 */
export const WinToggleSwitch: React.FC<WinToggleSwitchProps> = ({
  checked,
  onChange,
  ariaLabel,
  disabled = false,
}) => {
  return (
    <label
      className={`win-toggle-wrap ${disabled ? "is-disabled" : ""}`}
      aria-label={ariaLabel}
    >
      <span className="win-toggle-label">{checked ? "开" : "关"}</span>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={ariaLabel}
        disabled={disabled}
        className={`win-toggle-track ${checked ? "is-on" : ""}`}
        onClick={() => onChange(!checked)}
      >
        <span className="win-toggle-thumb" />
      </button>
    </label>
  );
};

export interface SegmentedOption<T extends string | number> {
  value: T;
  label: string;
}

export interface SegmentedControlProps<T extends string | number> {
  options: Array<SegmentedOption<T>>;
  value: T;
  onChange: (value: T) => void;
  fullWidth?: boolean;
}

/**
 * Fluent 2 分段选择控件：容器 9px 圆角，子项 7px 圆角，选中态 --accent 实心高亮
 */
export function SegmentedControl<T extends string | number>({
  options,
  value,
  onChange,
  fullWidth = false,
}: SegmentedControlProps<T>) {
  return (
    <div
      className={`win-segmented ${fullWidth ? "is-full" : ""}`}
      role="radiogroup"
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={String(opt.value)}
            type="button"
            role="radio"
            aria-checked={active}
            className={`win-segmented-item ${active ? "is-active" : ""}`}
            onClick={() => onChange(opt.value)}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

export interface ThemeThumbCardProps {
  mode: ThemeMode;
  label: string;
  active: boolean;
  onSelect: (mode: ThemeMode) => void;
}

/**
 * 可视化主题缩略图卡：48px 高迷你启动器窗口示意图（跟随系统为左深右浅对半切分）
 */
export const ThemeThumbCard: React.FC<ThemeThumbCardProps> = ({
  mode,
  label,
  active,
  onSelect,
}) => {
  return (
    <button
      type="button"
      className={`win-theme-card ${active ? "is-active" : ""}`}
      onClick={() => onSelect(mode)}
      aria-pressed={active}
    >
      <div className={`win-theme-preview is-${mode}`}>
        {mode === "system" ? (
          <>
            <div className="win-theme-half is-dark">
              <div className="win-mini-window is-dark">
                <div className="win-mini-bar" />
                <div className="win-mini-tiles">
                  <span />
                  <span />
                </div>
              </div>
            </div>
            <div className="win-theme-half is-light">
              <div className="win-mini-window is-light">
                <div className="win-mini-bar" />
                <div className="win-mini-tiles">
                  <span />
                  <span />
                </div>
              </div>
            </div>
          </>
        ) : (
          <div className={`win-mini-window is-${mode}`}>
            <div className="win-mini-bar" />
            <div className="win-mini-tiles">
              <span />
              <span />
              <span />
              <span />
            </div>
          </div>
        )}
      </div>

      <div className="win-theme-footer">
        <span className="win-theme-label">{label}</span>
        {active && (
          <span className="win-theme-check" aria-hidden="true">
            <Check size={11} strokeWidth={2.8} />
          </span>
        )}
      </div>
    </button>
  );
};

export interface SearchableComboOption {
  value: string;
  label: string;
  badge?: string;
  subtitle?: string;
}

export interface SearchableComboBoxProps {
  options: SearchableComboOption[];
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  searchPlaceholder?: string;
  emptyText?: string;
}

/**
 * Windows 11 设置风格带搜索框的下拉选择器（Fluent 2 ComboBox）
 */
export const SearchableComboBox: React.FC<SearchableComboBoxProps> = ({
  options,
  value,
  onChange,
  placeholder = "请选择...",
  searchPlaceholder = "输入关键词筛选...",
  emptyText = "未找到匹配项",
}) => {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const rootRef = useRef<HTMLDivElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);

  const selected = useMemo(
    () => options.find((o) => o.value === value) ?? null,
    [options, value]
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return options.slice(0, 120);
    return options
      .filter(
        (o) =>
          o.label.toLowerCase().includes(q) ||
          (o.subtitle && o.subtitle.toLowerCase().includes(q)) ||
          (o.badge && o.badge.toLowerCase().includes(q)) ||
          o.value.toLowerCase().includes(q)
      )
      .slice(0, 120);
  }, [options, query]);

  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => searchRef.current?.focus(), 16);
    const onPointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  return (
    <div
      ref={rootRef}
      className={`win-combobox ${open ? "is-open" : ""}`}
    >
      <button
        type="button"
        className="win-combobox-trigger"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        <span className="win-combobox-value">
          {selected ? (
            <>
              {selected.badge && (
                <span className="win-tag-pill">{selected.badge}</span>
              )}
              <span className="win-combobox-value-text">{selected.label}</span>
            </>
          ) : (
            <span className="win-combobox-placeholder">{placeholder}</span>
          )}
        </span>
        <ChevronDown size={14} className="win-combobox-chevron" />
      </button>

      {open && (
        <div className="win-combobox-flyout" role="listbox">
          <div className="win-combobox-search-wrap">
            <Search size={13} className="win-combobox-search-icon" />
            <input
              ref={searchRef}
              type="text"
              className="win-combobox-search-input"
              placeholder={searchPlaceholder}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            {query && (
              <button
                type="button"
                className="win-combobox-search-clear"
                onClick={() => {
                  setQuery("");
                  searchRef.current?.focus();
                }}
                aria-label="清空筛选"
              >
                <X size={12} />
              </button>
            )}
          </div>
          <div className="win-combobox-list">
            {filtered.length === 0 ? (
              <div className="win-combobox-empty">{emptyText}</div>
            ) : (
              filtered.map((opt) => {
                const isSelected = opt.value === value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    className={`win-combobox-option ${isSelected ? "is-selected" : ""}`}
                    onClick={() => {
                      onChange(opt.value);
                      setOpen(false);
                      setQuery("");
                    }}
                  >
                    <div className="win-combobox-option-main">
                      {opt.badge && (
                        <span className="win-tag-pill">{opt.badge}</span>
                      )}
                      <span className="win-combobox-option-label">
                        {opt.label}
                      </span>
                    </div>
                    {opt.subtitle && (
                      <span className="win-combobox-option-sub">
                        {opt.subtitle}
                      </span>
                    )}
                  </button>
                );
              })
            )}
          </div>
        </div>
      )}
    </div>
  );
};
