import React from "react";
import { AppWindow, Check, Keyboard } from "lucide-react";
import { formatWindowModeLabel } from "../../utils/shortcuts";
import type { InstalledPluginPageSummary } from "../../types/store";
import type { UnifiedPluginModel } from "./helpers";

export interface RecordingShortcutTarget {
  pluginId: string;
  featureCode?: string | null;
  openMode?: "main" | "window" | null;
  label: string;
}

export interface PluginShortcutsCardProps {
  selectedPlugin: UnifiedPluginModel;
  shortcutSavedPageId?: string | null;
  recordingShortcutTarget: RecordingShortcutTarget | null;
  setRecordingShortcutTarget: React.Dispatch<
    React.SetStateAction<RecordingShortcutTarget | null>
  >;
  savingShortcut: boolean;
  handleBindPluginShortcut: (
    pluginId: string,
    displayLabel: string,
    hotkey: string | null,
    featureCode?: string | null,
    openMode?: "main" | "window" | null
  ) => Promise<void>;
}

export const PluginShortcutsCard: React.FC<PluginShortcutsCardProps> = ({
  selectedPlugin,
  shortcutSavedPageId = null,
  recordingShortcutTarget,
  setRecordingShortcutTarget,
  savingShortcut,
  handleBindPluginShortcut,
}) => {
  const declaredPages: InstalledPluginPageSummary[] =
    selectedPlugin.pages.length > 0
      ? selectedPlugin.pages
      : [
          {
            id: "main",
            title: "主界面",
            kind: "main",
            default: true,
            allowShortcut: true,
            suggestedShortcut: selectedPlugin.suggestedShortcut,
            boundShortcut: selectedPlugin.boundShortcut,
          },
        ];
  const bindablePages = declaredPages.filter((p) => p.allowShortcut);
  const hasWindowPage = declaredPages.some((p) => p.kind === "window");

  return (
    <div className="fluent-card store-settings-card">
      <div className="store-pane-header">
        <div
          className="store-detail-card-title"
          style={{ display: "flex", alignItems: "center", gap: 6 }}
        >
          <Keyboard size={14} />
          <span>页面全局快捷键</span>
        </div>
        <span
          className="store-pill"
          style={{ display: "inline-flex", alignItems: "center", gap: 4 }}
        >
          <AppWindow size={11} />
          {hasWindowPage
            ? `共 ${declaredPages.length} 个声明页面（含独立窗口）`
            : declaredPages.length > 1
            ? `共 ${declaredPages.length} 个主界面页面`
            : "仅主界面"}
        </span>
      </div>

      {bindablePages.length === 0 ? (
        <div className="store-muted-hint">无可绑定快捷键的页面</div>
      ) : (
        <div
          style={{
            display: "flex",
            flexDirection: "column",
            gap: 8,
          }}
        >
          {bindablePages.map((page) => {
            const isRec =
              recordingShortcutTarget?.pluginId === selectedPlugin.id &&
              recordingShortcutTarget?.featureCode === page.id;
            const pageLabel = `${selectedPlugin.name} · ${page.title}`;
            const modeBadge =
              page.kind === "window"
                ? page.windowMode
                  ? formatWindowModeLabel(page.windowMode)
                  : "独立窗口"
                : page.route
                ? `主界面 · ${page.route}`
                : "主界面";
            return (
              <div
                key={page.id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 10,
                  flexWrap: "wrap",
                  padding: "8px 10px",
                  borderRadius: 9,
                  background: "var(--layer-sub)",
                  border: "1px solid var(--stroke-soft)",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    flexDirection: "column",
                    gap: 3,
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 6,
                      flexWrap: "wrap",
                      fontSize: 12.5,
                      color: "var(--text-primary)",
                    }}
                  >
                    <span style={{ fontWeight: 500 }}>{page.title}</span>
                    <code
                      style={{
                        fontSize: 11,
                        color: "var(--text-tertiary)",
                      }}
                    >
                      {page.id}
                    </code>
                    <span className="store-pill">{modeBadge}</span>
                  </div>
                  <div
                    style={{
                      fontSize: 11.5,
                      color: "var(--text-tertiary)",
                    }}
                  >
                    热键：
                    {page.boundShortcut ? (
                      <span
                        className="kbd-chip"
                        style={{ marginLeft: 4, fontWeight: 600 }}
                      >
                        {page.boundShortcut}
                      </span>
                    ) : (
                      <span style={{ marginLeft: 4 }}>未绑定</span>
                    )}
                    {shortcutSavedPageId === page.id && (
                      <Check
                        size={12}
                        style={{
                          marginLeft: 6,
                          verticalAlign: "-2px",
                          color: "var(--accent)",
                        }}
                      />
                    )}
                  </div>
                </div>

                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 6,
                    flexWrap: "wrap",
                  }}
                >
                  <button
                    type="button"
                    className={isRec ? "fluent-btn primary" : "fluent-btn"}
                    disabled={savingShortcut || !selectedPlugin.enabled}
                    onClick={() =>
                      setRecordingShortcutTarget((prev) =>
                        prev?.pluginId === selectedPlugin.id &&
                        prev.featureCode === page.id
                          ? null
                          : {
                              pluginId: selectedPlugin.id,
                              featureCode: page.id,
                              openMode: page.kind,
                              label: pageLabel,
                            }
                      )
                    }
                  >
                    {isRec
                      ? "按下组合键（Esc 取消）"
                      : page.boundShortcut
                      ? "重新录制"
                      : "录制快捷键"}
                  </button>
                  {page.suggestedShortcut &&
                    page.suggestedShortcut !== page.boundShortcut && (
                      <button
                        type="button"
                        className="fluent-btn"
                        disabled={savingShortcut || !selectedPlugin.enabled}
                        onClick={() =>
                          handleBindPluginShortcut(
                            selectedPlugin.id,
                            pageLabel,
                            page.suggestedShortcut ?? null,
                            page.id,
                            page.kind
                          )
                        }
                      >
                        采用推荐 ({page.suggestedShortcut})
                      </button>
                    )}
                  {page.boundShortcut && (
                    <button
                      type="button"
                      className="text-danger-btn"
                      disabled={savingShortcut}
                      onClick={() =>
                        handleBindPluginShortcut(
                          selectedPlugin.id,
                          pageLabel,
                          null,
                          page.id,
                          page.kind
                        )
                      }
                    >
                      清除
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
