import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  FileType,
  RefreshCw,
} from "lucide-react";
import { SettingsCard } from "./FluentControls";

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
          <h2 className="win-pane-title">文件关联与仲裁</h2>
          <p className="win-pane-subtitle">
            管理各插件声明的文件扩展名、解决多插件冲突，并同步至系统默认打开方式
          </p>
        </div>
      </header>

      <SettingsCard
        icon={<FileType size={16} />}
        title="系统默认应用与关联概览"
        description={`已发现 ${items.length} 个已声明扩展名${
          conflictCount > 0 ? `，其中 ${conflictCount} 个存在多插件竞争` : ""
        }`}
        action={
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() => void loadList()}
              disabled={loading}
            >
              <RefreshCw size={14} />
              <span>{loading ? "刷新中..." : "刷新"}</span>
            </button>
            <button
              type="button"
              className="win-btn-secondary"
              onClick={() => void handleOpenSystemSettings()}
            >
              <ExternalLink size={14} />
              <span>系统默认应用</span>
            </button>
          </div>
        }
      />

      {statusMsg && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 6,
            padding: "8px 12px",
            borderRadius: 6,
            fontSize: 12,
            marginBottom: 8,
            background: "var(--surface-subtle, rgba(16, 185, 129, 0.12))",
            color: "var(--text-primary)",
          }}
        >
          <CheckCircle2 size={14} />
          <span>{statusMsg}</span>
        </div>
      )}

      {errorMsg && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 6,
            padding: "8px 12px",
            borderRadius: 6,
            fontSize: 12,
            marginBottom: 8,
            background: "rgba(239, 68, 68, 0.12)",
            color: "#ef4444",
          }}
        >
          <AlertTriangle size={14} />
          <span>{errorMsg}</span>
        </div>
      )}

      <div
        style={{
          display: "flex",
          gap: 8,
          alignItems: "center",
          marginBottom: 10,
          marginTop: 4,
        }}
      >
        <input
          type="text"
          className="win-input"
          placeholder="搜索扩展名或插件名称（如 png、md）"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          style={{ flex: 1, minWidth: 0 }}
        />
        <label
          style={{
            display: "flex",
            alignItems: "center",
            gap: 6,
            fontSize: 12,
            whiteSpace: "nowrap",
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={onlyConflicts}
            onChange={(e) => setOnlyConflicts(e.target.checked)}
          />
          <span>仅显示冲突 ({conflictCount})</span>
        </label>
      </div>

      {filtered.length === 0 ? (
        <div
          style={{
            padding: "24px 16px",
            textAlign: "center",
            fontSize: 13,
            opacity: 0.7,
            borderRadius: 8,
            border: "1px solid var(--border-subtle, rgba(128,128,128,0.2))",
          }}
        >
          {items.length === 0
            ? "当前没有已启用的插件声明 fileAssociations。"
            : "没有匹配当前筛选条件的文件扩展名。"}
        </div>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          {filtered.map((item) => {
            const selectedCandidate = item.candidates.find(
              (c) => c.pluginId === item.selectedPluginId
            );
            return (
              <div
                key={item.ext}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 12,
                  padding: "10px 12px",
                  borderRadius: 8,
                  border: item.hasConflict
                    ? "1px solid rgba(245, 158, 11, 0.45)"
                    : "1px solid var(--border-subtle, rgba(128,128,128,0.18))",
                  background: "var(--surface-card, transparent)",
                }}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0 }}>
                  <code
                    style={{
                      fontWeight: 600,
                      fontSize: 13,
                      padding: "2px 8px",
                      borderRadius: 4,
                      background: "rgba(128,128,128,0.12)",
                    }}
                  >
                    .{item.ext}
                  </code>
                  <span style={{ fontSize: 11, opacity: 0.75 }}>
                    {SOURCE_LABEL[item.source]}
                  </span>
                  {item.hasConflict && (
                    <span
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: 4,
                        fontSize: 11,
                        padding: "1px 6px",
                        borderRadius: 4,
                        background: "rgba(245, 158, 11, 0.16)",
                        color: "#d97706",
                      }}
                    >
                      <AlertTriangle size={11} />
                      {item.candidates.length} 个插件竞争
                    </span>
                  )}
                </div>

                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <select
                    className="win-select"
                    value={item.source === "user" ? item.selectedPluginId : "__auto__"}
                    onChange={(e) => void handleSelectDefault(item.ext, e.target.value)}
                    style={{ minWidth: 180 }}
                  >
                    <option value="__auto__">
                      自动（{selectedCandidate?.pluginName || item.selectedPluginId}）
                    </option>
                    {item.candidates.map((c) => (
                      <option key={c.pluginId} value={c.pluginId}>
                        {c.pluginName}
                        {c.isDefaultDeclared ? "（声明默认）" : ""}
                      </option>
                    ))}
                  </select>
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
    </>
  );
};
