import React from "react";
import {
  Keyboard,
  Plus,
  RotateCcw,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  X,
} from "lucide-react";
import type { LukitConfig } from "../../types/config";
import type { InstalledPluginSummary } from "../../types/store";
import {
  formatOpenModeBadge,
  type ParsedPluginShortcutTarget,
} from "../../utils/shortcuts";
import { SearchableComboBox, SettingsCard } from "./FluentControls";

export interface ShortcutsSectionProps {
  config: LukitConfig;
  recordingHotkey: boolean;
  setRecordingHotkey: React.Dispatch<React.SetStateAction<boolean>>;
  hotkeyFeedback: string | null;
  setHotkeyFeedback: React.Dispatch<React.SetStateAction<string | null>>;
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
  pluginHotkeyFeedback: string | null;
  setPluginHotkeyFeedback: React.Dispatch<React.SetStateAction<string | null>>;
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
  hotkeyFeedback,
  setHotkeyFeedback,
  installedPlugins,
  recordingPluginTarget,
  setRecordingPluginTarget,
  pluginHotkeyFeedback,
  setPluginHotkeyFeedback,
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
                  全局唤起热键与纯键盘导航操作，点击唤起键帽可重新录制
                </p>
              </div>
              {config.shortcut !== "Alt+Space" && (
                <button
                  type="button"
                  className="win-btn-secondary"
                  onClick={handleResetHotkey}
                >
                  <RotateCcw size={13} />
                  <span>恢复默认</span>
                </button>
              )}
            </header>

            <SettingsCard
              icon={<Keyboard size={16} />}
              title="唤起 / 隐藏主搜索框"
              description={
                recordingHotkey
                  ? "请按下新的组合键（如 Ctrl+Space），按 Esc 取消"
                  : hotkeyFeedback || "点击右侧键帽可自定义全局唤起快捷键"
              }
              action={
                <button
                  type="button"
                  className={`win-kbd-trigger ${recordingHotkey ? "is-recording" : ""}`}
                  onClick={(e) => {
                    e.currentTarget.blur();
                    setHotkeyFeedback(null);
                    setRecordingHotkey((v) => !v);
                  }}
                >
                  {recordingHotkey ? (
                    <kbd className="win-kbd is-accent">等待按键...</kbd>
                  ) : (
                    shortcutKeys.map((k) => (
                      <kbd key={k} className="win-kbd">
                        {k}
                      </kbd>
                    ))
                  )}
                </button>
              }
            />

            <div className="win-plugin-shortcuts-card">
              <div className="win-plugin-shortcuts-head">
                <div className="win-plugin-shortcuts-title-wrap">
                  <Sparkles size={15} className="win-muted-icon" />
                  <div>
                    <div className="win-plugin-shortcuts-title">
                      插件快捷键管理（{boundPluginShortcuts.length}）
                    </div>
                    <div className="win-plugin-shortcuts-desc">
                      集中管理所有插件绑定的全局热键，支持点击键帽重新录制、新增或解绑（窗口打开方式由插件声明决定）
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  className={
                    showAddPluginShortcut ? "win-btn-secondary" : "win-btn-primary"
                  }
                  onClick={() => {
                    setShowAddPluginShortcut((v) => !v);
                    setPluginHotkeyFeedback(null);
                  }}
                >
                  <Plus size={13} />
                  <span>{showAddPluginShortcut ? "收起新增" : "新增快捷键"}</span>
                </button>
              </div>

              {boundPluginShortcuts.length === 0 ? (
                <div className="win-plugin-shortcuts-empty">
                  暂未绑定任何插件快捷键，点击右上角「新增快捷键」绑定，或在插件设置页中通过 API 绑定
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
                          {!plugin && (
                            <span className="win-kbd-pill">未安装</span>
                          )}
                        </div>
                        <div className="win-plugin-shortcut-actions">
                          {confirmUnbindTargetKey === item.targetKey ? (
                            <div className="win-confirm-inline">
                              <button
                                type="button"
                                className="win-btn-warn"
                                onClick={() =>
                                  handleUnbindPluginShortcut(item, displayLabel)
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
                                  setPluginHotkeyFeedback(null);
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
                                  setPluginHotkeyFeedback(null);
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

              {showAddPluginShortcut && (
                installedPlugins.length === 0 ? (
                  <div className="win-plugin-shortcuts-empty">
                    当前暂无已安装的插件，请先在「插件商店」安装或启用插件后再绑定快捷键
                  </div>
                ) : (() => {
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
                      <div style={{ flex: "1 1 180px", minWidth: 165, maxWidth: 230 }}>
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
                        <div style={{ flex: "1 1 170px", minWidth: 155, maxWidth: 220 }}>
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
                          setPluginHotkeyFeedback("请按下要绑定的组合键（按 Esc 取消）");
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
              )}

              {pluginHotkeyFeedback && (
                <div className="win-inline-notice">{pluginHotkeyFeedback}</div>
              )}
            </div>

            <SettingsCard
              icon={<RotateCcw size={16} />}
              title="退出当前停靠插件"
              description="在设置、插件商店或停靠插件内按 Esc，或空输入按 Backspace 返回"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">Esc</kbd>
                  <kbd className="win-kbd">Backspace</kbd>
                </div>
              }
            />

            <SettingsCard
              icon={<ShieldCheck size={16} />}
              title="以管理员权限打开所选应用"
              description="在搜索结果或最近打开磁贴上按住 Ctrl 配合回车或单击，直接以管理员身份提权运行"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">Ctrl</kbd>
                  <kbd className="win-kbd">Enter</kbd>
                  <span style={{ fontSize: 11, color: "var(--text-tertiary)", margin: "0 2px" }}>/</span>
                  <kbd className="win-kbd">Ctrl</kbd>
                  <kbd className="win-kbd">单击</kbd>
                </div>
              }
            />

            <SettingsCard
              icon={<SlidersHorizontal size={16} />}
              title="7 列正方形网格导航"
              description="使用方向键在应用与插件磁贴间快速移动，按回车直接启动"
              action={
                <div className="win-kbd-group">
                  <kbd className="win-kbd">↑</kbd>
                  <kbd className="win-kbd">↓</kbd>
                  <kbd className="win-kbd">←</kbd>
                  <kbd className="win-kbd">→</kbd>
                  <kbd className="win-kbd">Enter</kbd>
                </div>
              }
            />
          </>
  );
};
