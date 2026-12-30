import React from "react";
import {
  Keyboard,
  Plus,
  RotateCcw,
  Sparkles,
  X,
} from "lucide-react";
import type { LukitConfig } from "../../types/config";
import type { InstalledPluginSummary } from "../../types/store";
import type { SectionFeedback } from "../../hooks/useSettingsController";
import {
  formatOpenModeBadge,
  type ParsedPluginShortcutTarget,
} from "../../utils/shortcuts";
import {
  InlineBanner,
  SearchableComboBox,
  SettingsGroup,
  SettingsRow,
} from "./FluentControls";

export interface ShortcutsSectionProps {
  config: LukitConfig;
  recordingHotkey: boolean;
  setRecordingHotkey: React.Dispatch<React.SetStateAction<boolean>>;
  hotkeySaved?: boolean;
  feedback: SectionFeedback | null;
  onDismissFeedback: () => void;
  installedPlugins: InstalledPluginSummary[];
  recordingPluginTarget: {
    pluginId: string;
    featureCode: string | null;
    openMode: "main" | "window" | null;
    label: string;
  } | null;
  setRecordingPluginTarget: React.Dispatch<
    React.SetStateAction<{
      pluginId: string;
      featureCode: string | null;
      openMode: "main" | "window" | null;
      label: string;
    } | null>
  >;
  newShortcutPluginId: string;
  setNewShortcutPluginId: React.Dispatch<React.SetStateAction<string>>;
  newShortcutFeature: string;
  setNewShortcutFeature: React.Dispatch<React.SetStateAction<string>>;
  showAddPluginShortcut: boolean;
  setShowAddPluginShortcut: React.Dispatch<React.SetStateAction<boolean>>;
  confirmUnbindTargetKey: string | null;
  setConfirmUnbindTargetKey: React.Dispatch<React.SetStateAction<string | null>>;
  shortcutKeys: string[];
  boundPluginShortcuts: ParsedPluginShortcutTarget[];
  pluginById: Map<string, InstalledPluginSummary>;
  selectedAddPlugin: InstalledPluginSummary | null;
  handleUnbindPluginShortcut: (
    item: ParsedPluginShortcutTarget,
    label: string
  ) => Promise<void>;
  handleResetHotkey: () => Promise<void>;
}

export const ShortcutsSection: React.FC<ShortcutsSectionProps> = ({
  config,
  recordingHotkey,
  setRecordingHotkey,
  hotkeySaved = false,
  feedback,
  onDismissFeedback,
  installedPlugins,
  recordingPluginTarget,
  setRecordingPluginTarget,
  newShortcutPluginId,
  setNewShortcutPluginId,
  newShortcutFeature,
  setNewShortcutFeature,
  showAddPluginShortcut,
  setShowAddPluginShortcut,
  confirmUnbindTargetKey,
  setConfirmUnbindTargetKey,
  shortcutKeys,
  boundPluginShortcuts,
  pluginById,
  selectedAddPlugin,
  handleUnbindPluginShortcut,
  handleResetHotkey,
}) => {
  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">快捷键</h2>
          <p className="win-pane-subtitle">
            自定义全局唤起热键与插件直达快捷键
          </p>
        </div>
        {config.shortcut !== "Alt+Space" && (
          <button
            type="button"
            className="win-btn-secondary"
            onClick={() => void handleResetHotkey()}
          >
            <RotateCcw size={13} />
            <span>恢复默认</span>
          </button>
        )}
      </header>

      {feedback && (
        <InlineBanner
          tone={feedback.tone}
          message={feedback.message}
          detail={feedback.detail}
          onDismiss={onDismissFeedback}
        />
      )}

      <SettingsGroup title="全局唤起" settingId="shortcuts-main">
        <SettingsRow
          icon={<Keyboard size={15} />}
          title="唤起 / 隐藏主搜索框"
          description={
            recordingHotkey
              ? "请直接按下新组合键（Esc 取消）"
              : "点击右侧键帽录制自定义全局快捷键"
          }
          action={
            <button
              type="button"
              className={`win-kbd-trigger ${recordingHotkey ? "is-recording" : ""}`}
              onClick={(e) => {
                e.currentTarget.blur();
                setRecordingHotkey((v) => !v);
              }}
            >
              {recordingHotkey ? (
                <kbd className="win-kbd is-accent">等待按键...</kbd>
              ) : (
                <>
                  {shortcutKeys.map((k) => (
                    <kbd key={k} className="win-kbd">
                      {k}
                    </kbd>
                  ))}
                  {hotkeySaved && <span className="win-saved-tick">✓</span>}
                </>
              )}
            </button>
          }
        />
      </SettingsGroup>

      <SettingsGroup
        title={`插件快捷键（${boundPluginShortcuts.length}）`}
        settingId="shortcuts-plugins"
        action={
          <button
            type="button"
            className={showAddPluginShortcut ? "win-btn-secondary" : "win-btn-primary"}
            onClick={() => setShowAddPluginShortcut((v) => !v)}
          >
            <Plus size={13} />
            <span>{showAddPluginShortcut ? "收起新增" : "新增快捷键"}</span>
          </button>
        }
      >
        <div className="win-group-pad">
          {showAddPluginShortcut &&
            (installedPlugins.length === 0 ? (
              <div className="win-plugin-shortcuts-empty">
                当前暂无已安装插件，请先在「插件商店」安装并启用后再绑定。
              </div>
            ) : (
              (() => {
                const bindablePages = (selectedAddPlugin?.pages ?? []).filter(
                  (p) => p.allowShortcut
                );
                const fallbackDefaultPage =
                  bindablePages.find((p) => p.default) ?? bindablePages[0] ?? null;
                const activePage =
                  bindablePages.find((p) => p.id === newShortcutFeature) ??
                  fallbackDefaultPage;
                const pluginOptions = installedPlugins.map((p) => ({
                  value: p.id,
                  label: p.name,
                  badge: p.enabled ? undefined : "已禁用",
                  subtitle: p.id,
                }));
                const pageOptions = bindablePages.map((p) => ({
                  value: p.id,
                  label: p.title || p.id,
                  badge: p.kind === "window" ? "独立窗口" : "主界面",
                  subtitle: p.route ? `${p.id} · ${p.route}` : p.id,
                }));

                return (
                  <div className="win-plugin-shortcut-add">
                    <div className="win-combo-slot">
                      <SearchableComboBox
                        options={pluginOptions}
                        value={newShortcutPluginId}
                        onChange={(val) => {
                          setNewShortcutPluginId(val);
                          setNewShortcutFeature("");
                        }}
                        placeholder="选择插件..."
                        searchPlaceholder="搜索已安装插件..."
                        emptyText="未找到匹配插件"
                      />
                    </div>

                    {bindablePages.length > 1 ? (
                      <div className="win-combo-slot">
                        <SearchableComboBox
                          options={pageOptions}
                          value={activePage?.id ?? ""}
                          onChange={(val) => setNewShortcutFeature(val)}
                          placeholder="选择目标页面..."
                          searchPlaceholder="筛选页面..."
                          emptyText="无可选页面"
                        />
                      </div>
                    ) : (
                      activePage && (
                        <span className="win-kbd-pill">
                          {activePage.kind === "window" ? "独立窗口" : "主界面"}
                        </span>
                      )
                    )}

                    <button
                      type="button"
                      className="win-btn-primary"
                      disabled={
                        !selectedAddPlugin ||
                        !selectedAddPlugin.enabled ||
                        !activePage
                      }
                      onClick={() => {
                        if (!selectedAddPlugin || !activePage) return;
                        const label =
                          bindablePages.length > 1
                            ? `${selectedAddPlugin.name} · ${activePage.title}`
                            : `${selectedAddPlugin.name}（${activePage.kind === "window" ? "独立窗口" : "主界面"}）`;
                        setRecordingHotkey(false);
                        setRecordingPluginTarget({
                          pluginId: selectedAddPlugin.id,
                          featureCode: activePage.id,
                          openMode: activePage.kind,
                          label,
                        });
                      }}
                    >
                      <Keyboard size={13} />
                      <span>
                        {recordingPluginTarget ? "等待按键..." : "录制并绑定"}
                      </span>
                    </button>
                  </div>
                );
              })()
            ))}

          {boundPluginShortcuts.length === 0 ? (
            <div className="win-plugin-shortcuts-empty">
              <Sparkles size={13} className="win-muted-icon" />
              <span>暂无插件快捷键，点击右上角「新增快捷键」为常用插件绑定直达热键。</span>
            </div>
          ) : (
            <div className="win-plugin-shortcuts-list">
              {boundPluginShortcuts.map((item) => {
                const plugin = pluginById.get(item.pluginId);
                const pluginName = plugin?.name ?? item.pluginId;
                const matchedPage = plugin?.pages?.find(
                  (p) =>
                    (item.featureCode && p.id === item.featureCode) ||
                    (!item.featureCode && p.default)
                );
                const feat = item.featureCode
                  ? plugin?.features?.find((f) => f.code === item.featureCode)
                  : null;
                const pageTitle =
                  matchedPage?.title ||
                  feat?.explain ||
                  item.featureCode ||
                  "主界面";
                const displayLabel =
                  plugin && (plugin.pages?.length ?? 0) <= 1 && matchedPage?.default
                    ? pluginName
                    : `${pluginName} · ${pageTitle}`;
                const effectivePageId = matchedPage?.id ?? item.featureCode;
                const effectiveOpenMode: "main" | "window" =
                  matchedPage?.kind ??
                  (item.openMode === "window" ? "window" : "main");
                const isRec =
                  recordingPluginTarget?.pluginId === item.pluginId &&
                  recordingPluginTarget?.featureCode === effectivePageId &&
                  recordingPluginTarget?.openMode === effectiveOpenMode;
                const keys = item.hotkey.split("+").filter(Boolean);

                return (
                  <div key={item.targetKey} className="win-plugin-shortcut-row">
                    <div className="win-plugin-shortcut-meta">
                      <span className="win-plugin-shortcut-name">
                        {displayLabel}
                      </span>
                      <span className="win-kbd-pill">
                        {formatOpenModeBadge(effectiveOpenMode)}
                      </span>
                      {!plugin && <span className="win-kbd-pill">未安装</span>}
                    </div>
                    <div className="win-plugin-shortcut-actions">
                      {confirmUnbindTargetKey === item.targetKey ? (
                        <div className="win-confirm-inline">
                          <button
                            type="button"
                            className="win-btn-warn"
                            onClick={() =>
                              void handleUnbindPluginShortcut(item, displayLabel)
                            }
                          >
                            确认删除
                          </button>
                          <button
                            type="button"
                            className="win-btn-secondary"
                            onClick={() => setConfirmUnbindTargetKey(null)}
                          >
                            取消
                          </button>
                        </div>
                      ) : (
                        <>
                          <button
                            type="button"
                            className={`win-kbd-trigger ${isRec ? "is-recording" : ""}`}
                            title="点击重新录制该插件快捷键"
                            onClick={() => {
                              setRecordingHotkey(false);
                              setConfirmUnbindTargetKey(null);
                              setRecordingPluginTarget((prev) =>
                                prev &&
                                prev.pluginId === item.pluginId &&
                                prev.featureCode === effectivePageId &&
                                prev.openMode === effectiveOpenMode
                                  ? null
                                  : {
                                      pluginId: item.pluginId,
                                      featureCode: effectivePageId,
                                      openMode: effectiveOpenMode,
                                      label: displayLabel,
                                    }
                              );
                            }}
                          >
                            {isRec ? (
                              <kbd className="win-kbd is-accent">等待按键...</kbd>
                            ) : (
                              keys.map((k) => (
                                <kbd key={k} className="win-kbd">
                                  {k}
                                </kbd>
                              ))
                            )}
                          </button>
                          <button
                            type="button"
                            className="win-btn-secondary win-btn-icon-sm"
                            title="删除此快捷键"
                            onClick={() => {
                              setRecordingPluginTarget(null);
                              setRecordingHotkey(false);
                              setConfirmUnbindTargetKey(item.targetKey);
                            }}
                          >
                            <X size={12} />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </SettingsGroup>

      {/* 紧凑内置快捷键速查条，避免占满大块垂直空间 */}
      <div className="win-group">
        <div className="win-group-header">
          <div className="win-group-title">内置操作速查</div>
        </div>
        <div className="win-shortcuts-cheatsheet">
          <div className="win-cheat-item">
            <div className="win-cheat-label">返回 / 退出停靠视图</div>
            <div className="win-kbd-group">
              <kbd className="win-kbd">Esc</kbd>
              <kbd className="win-kbd">Backspace</kbd>
            </div>
          </div>
          <div className="win-cheat-item">
            <div className="win-cheat-label">管理员提权运行应用</div>
            <div className="win-kbd-group">
              <kbd className="win-kbd">Ctrl</kbd>
              <kbd className="win-kbd">Enter</kbd>
            </div>
          </div>
          <div className="win-cheat-item">
            <div className="win-cheat-label">网格方向键导航启动</div>
            <div className="win-kbd-group">
              <kbd className="win-kbd">↑↓←→</kbd>
              <kbd className="win-kbd">Enter</kbd>
            </div>
          </div>
        </div>
      </div>
    </>
  );
};
