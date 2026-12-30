import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  ExternalLink,
  FileType,
  RefreshCw,
} from "lucide-react";
import {
  InlineBanner,
  SearchableComboBox,
  SettingsGroup,
  SettingsRow,
  WinToggleSwitch,
} from "./FluentControls";

export interface FileAssociationCandidate {
  pluginId: string;
  pluginName: string;
  label: string;
  featureCode?: string | null;
  windowId?: string | null;
  isDefaultDeclared: boolean;
}

export interface FileAssociationArbitrationItem {
  ext: string;
  candidates: FileAssociationCandidate[];
  selectedPluginId: string;
  hasConflict: boolean;
  source: "user" | "manifest" | "fallback";
}

const SOURCE_LABEL: Record<FileAssociationArbitrationItem["source"], string> = {
  user: "用户指定",
  manifest: "插件声明",
  fallback: "自动回退",
};

export const FileAssociationsSection: React.FC = () => {
  const [items, setItems] = useState<FileAssociationArbitrationItem[]>([]);
  const [loading, setLoading] = useState(false);
  const [onlyConflicts, setOnlyConflicts] = useState(false);
  const [query, setQuery] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const loadList = useCallback(async () => {
    setLoading(true);
    setErrorMsg(null);
    try {
      const data = await invoke<FileAssociationArbitrationItem[]>(
        "list_file_association_arbitration"
      );
      setItems(Array.isArray(data) ? data : []);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadList();
  }, [loadList]);

  const conflictCount = useMemo(
    () => items.filter((item) => item.hasConflict).length,
    [items]
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase().replace(/^\./, "");
    return items.filter((item) => {
      if (onlyConflicts && !item.hasConflict) return false;
      if (!q) return true;
      return (
        item.ext.includes(q) ||
        item.candidates.some(
          (c) =>
            c.pluginName.toLowerCase().includes(q) ||
            c.pluginId.toLowerCase().includes(q)
        )
      );
    });
  }, [items, onlyConflicts, query]);

  const handleSelectDefault = async (ext: string, value: string) => {
    setErrorMsg(null);
    setStatusMsg(null);
    try {
      const updated = await invoke<FileAssociationArbitrationItem[]>(
        "set_file_association_default",
        {
          ext,
          pluginId: value === "__auto__" ? null : value,
        }
      );
      setItems(Array.isArray(updated) ? updated : []);
      setStatusMsg(
        value === "__auto__"
          ? `已恢复 .${ext} 的自动默认路由`
          : `已将 .${ext} 默认接管插件设置为 ${value}`
      );
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRegisterPlugin = async (pluginId: string, pluginName: string) => {
    setErrorMsg(null);
    setStatusMsg(null);
    try {
      await invoke("register_file_associations", {
        pluginId,
        displayName: pluginName,
      });
      setStatusMsg(`已同步「${pluginName}」的系统文件关联注册`);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    }
  };

  const handleOpenSystemSettings = async () => {
    setErrorMsg(null);
    try {
      await invoke("open_default_apps_settings");
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <>
      <header className="win-pane-header">
        <div className="win-pane-header-text">
          <h2 className="win-pane-title">文件关联</h2>
          <p className="win-pane-subtitle">
            管理插件声明的文件扩展名仲裁规则，并同步至系统默认打开方式
          </p>
        </div>
        <div className="win-header-actions">
          <button
            type="button"
            className="win-btn-secondary"
            onClick={() => void loadList()}
            disabled={loading}
          >
            <RefreshCw size={13} className={loading ? "win-spin" : ""} />
            <span>{loading ? "刷新中..." : "刷新"}</span>
          </button>
          <button
            type="button"
            className="win-btn-secondary"
            onClick={() => void handleOpenSystemSettings()}
          >
            <ExternalLink size={13} />
            <span>系统默认应用</span>
          </button>
        </div>
      </header>

      {statusMsg && (
        <InlineBanner
          tone="success"
          message={statusMsg}
          onDismiss={() => setStatusMsg(null)}
        />
      )}

      {errorMsg && (
        <InlineBanner
          tone="error"
          message="文件关联操作失败"
          detail={errorMsg}
          onDismiss={() => setErrorMsg(null)}
        />
      )}

      <SettingsGroup settingId="file-associations">
        <SettingsRow
          icon={<FileType size={15} />}
          title="扩展名关联概览"
          description={`已发现 ${items.length} 个已声明扩展名${
            conflictCount > 0 ? `，其中 ${conflictCount} 个存在多插件竞争` : "，当前无冲突"
          }`}
          action={
            <div className="win-fa-conflict-toggle">
              <span className="win-fa-conflict-label">仅看冲突 ({conflictCount})</span>
              <WinToggleSwitch
                checked={onlyConflicts}
                onChange={setOnlyConflicts}
                ariaLabel="仅显示存在冲突的扩展名"
              />
            </div>
          }
        />

        <div className="win-fa-body">
          <input
            type="text"
            className="win-input"
            placeholder="搜索扩展名或插件名称（如 png、webp、md）"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />

          {filtered.length === 0 ? (
            <div className="win-empty-box">
              <span>
                {items.length === 0
                  ? "当前没有已启用的插件声明文件关联（fileAssociations）。"
                  : "没有匹配当前筛选条件的文件扩展名。"}
              </span>
            </div>
          ) : (
            <div className="win-fa-list">
              {filtered.map((item) => {
                const selectedCandidate = item.candidates.find(
                  (c) => c.pluginId === item.selectedPluginId
                );
                const options = [
                  {
                    value: "__auto__",
                    label: `自动（${selectedCandidate?.pluginName || item.selectedPluginId}）`,
                    badge: "自动",
                  },
                  ...item.candidates.map((c) => ({
                    value: c.pluginId,
                    label: c.pluginName,
                    badge: c.isDefaultDeclared ? "默认" : undefined,
                    subtitle: c.pluginId,
                  })),
                ];

                return (
                  <div
                    key={item.ext}
                    className={`win-fa-row ${item.hasConflict ? "is-conflict" : ""}`}
                  >
                    <div className="win-fa-meta">
                      <code className="win-fa-ext">.{item.ext}</code>
                      <span className="win-tag-pill">
                        {SOURCE_LABEL[item.source]}
                      </span>
                      {item.hasConflict && (
                        <span className="win-fa-conflict-badge">
                          <AlertTriangle size={11} />
                          <span>{item.candidates.length} 插件竞争</span>
                        </span>
                      )}
                    </div>

                    <div className="win-fa-controls">
                      <div className="win-fa-select-wrap">
                        <SearchableComboBox
                          options={options}
                          value={
                            item.source === "user"
                              ? item.selectedPluginId
                              : "__auto__"
                          }
                          onChange={(val) => void handleSelectDefault(item.ext, val)}
                          placeholder="选择默认插件..."
                          searchPlaceholder="筛选候选插件..."
                        />
                      </div>
                      {selectedCandidate && (
                        <button
                          type="button"
                          className="win-btn-secondary"
                          title={`将 .${item.ext} 对应的「${selectedCandidate.pluginName}」注册到系统打开方式`}
                          onClick={() =>
                            void handleRegisterPlugin(
                              selectedCandidate.pluginId,
                              selectedCandidate.pluginName
                            )
                          }
                        >
                          同步系统
                        </button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </SettingsGroup>
    </>
  );
};
