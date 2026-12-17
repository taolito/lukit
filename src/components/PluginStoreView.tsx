import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  Download,
  Globe,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import type {
  InstalledPluginSummary,
  StoreCatalogResponse,
  StorePluginView,
  StoreSource,
} from "../types/store";

type StoreTab = "discover" | "installed" | "sources";

interface PluginStoreViewProps {
  filterQuery: string;
}

export const PluginStoreView: React.FC<PluginStoreViewProps> = ({
  filterQuery,
}) => {
  const [tab, setTab] = useState<StoreTab>("discover");
  const [catalog, setCatalog] = useState<StoreCatalogResponse>({
    plugins: [],
    errors: [],
  });
  const [installed, setInstalled] = useState<InstalledPluginSummary[]>([]);
  const [sources, setSources] = useState<StoreSource[]>([]);
  const [loading, setLoading] = useState(false);
  const [installingId, setInstallingId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [newSourceName, setNewSourceName] = useState("");
  const [newSourceUrl, setNewSourceUrl] = useState("");

  const loadAll = useCallback(async () => {
    setLoading(true);
    setNotice(null);
    try {
      const [srcList, instList, cat] = await Promise.all([
        invoke<StoreSource[]>("get_stores"),
        invoke<InstalledPluginSummary[]>("list_installed_plugins"),
        invoke<StoreCatalogResponse>("fetch_store_plugins"),
      ]);
      setSources(srcList);
      setInstalled(instList);
      setCatalog(cat);
    } catch (err) {
      setNotice(`加载插件商店失败：${String(err)}`);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadAll();
  }, [loadAll]);

  const keyword = filterQuery.trim().toLowerCase();

  const filteredCatalog = useMemo(() => {
    if (!keyword) return catalog.plugins;
    return catalog.plugins.filter(
      (p) =>
        p.name.toLowerCase().includes(keyword) ||
        p.description.toLowerCase().includes(keyword) ||
        p.id.toLowerCase().includes(keyword)
    );
  }, [catalog.plugins, keyword]);

  const filteredInstalled = useMemo(() => {
    if (!keyword) return installed;
    return installed.filter(
      (p) =>
        p.name.toLowerCase().includes(keyword) ||
        p.description.toLowerCase().includes(keyword) ||
        p.id.toLowerCase().includes(keyword)
    );
  }, [installed, keyword]);

  const handleInstall = async (plugin: StorePluginView) => {
    setInstallingId(plugin.id);
    setNotice(`正在下载并校验 ${plugin.name} 的 SHA-256...`);
    try {
      await invoke<InstalledPluginSummary>("install_store_plugin", {
        plugin: {
          id: plugin.id,
          name: plugin.name,
          version: plugin.version,
          description: plugin.description,
          author: plugin.author,
          downloadUrl: plugin.downloadUrl,
          sha256: plugin.sha256,
          permissions: plugin.permissions,
        },
      });
      setNotice(`已校验并安装 ${plugin.name}`);
      await loadAll();
    } catch (err) {
      setNotice(`安装失败：${String(err)}`);
    } finally {
      setInstallingId(null);
    }
  };

  const handleToggleInstalled = async (pluginId: string, enabled: boolean) => {
    try {
      const updated = await invoke<InstalledPluginSummary[]>(
        "toggle_plugin_enabled",
        { pluginId, enabled }
      );
      setInstalled(updated);
      setNotice(enabled ? `已启用 ${pluginId}` : `已禁用 ${pluginId}`);
    } catch (err) {
      setNotice(`切换状态失败：${String(err)}`);
    }
  };

  const handleUninstall = async (pluginId: string) => {
    try {
      const updated = await invoke<InstalledPluginSummary[]>(
        "uninstall_plugin",
        { pluginId }
      );
      setInstalled(updated);
      setNotice(`已卸载 ${pluginId}`);
      await loadAll();
    } catch (err) {
      setNotice(`卸载失败：${String(err)}`);
    }
  };

  const handleAddSource = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newSourceUrl.trim()) return;
    try {
      const updated = await invoke<StoreSource[]>("add_store", {
        name: newSourceName,
        url: newSourceUrl,
      });
      setSources(updated);
      setNewSourceName("");
      setNewSourceUrl("");
      setNotice("已添加商店源，正在重新拉取...");
      await loadAll();
    } catch (err) {
      setNotice(`添加源失败：${String(err)}`);
    }
  };

  const handleToggleSource = async (id: string, enabled: boolean) => {
    try {
      const updated = await invoke<StoreSource[]>("toggle_store", {
        id,
        enabled,
      });
      setSources(updated);
      await loadAll();
    } catch (err) {
      setNotice(`更新源失败：${String(err)}`);
    }
  };

  const handleRemoveSource = async (id: string) => {
    try {
      const updated = await invoke<StoreSource[]>("remove_store", { id });
      setSources(updated);
      await loadAll();
    } catch (err) {
      setNotice(`移除源失败：${String(err)}`);
    }
  };

  return (
    <div className="store-view">
      <div className="store-subbar">
        <div className="segmented-group">
          <button
            type="button"
            className={`segmented-btn ${tab === "discover" ? "is-active" : ""}`}
            onClick={() => setTab("discover")}
          >
            发现插件 ({filteredCatalog.length})
          </button>
          <button
            type="button"
            className={`segmented-btn ${tab === "installed" ? "is-active" : ""}`}
            onClick={() => setTab("installed")}
          >
            已安装 ({filteredInstalled.length})
          </button>
          <button
            type="button"
            className={`segmented-btn ${tab === "sources" ? "is-active" : ""}`}
            onClick={() => setTab("sources")}
          >
            商店源 ({sources.length})
          </button>
        </div>

        <button
          type="button"
          className="fluent-btn"
          onClick={loadAll}
          disabled={loading}
          title="刷新全部源"
        >
          <RefreshCw size={13} className={loading ? "spin" : ""} />
          <span>刷新</span>
        </button>
      </div>

      {notice && <div className="store-notice">{notice}</div>}

      <div className="store-body">
        {tab === "discover" && (
          <>
            {catalog.errors.length > 0 && (
              <div className="store-warn">
                {catalog.errors.map((e, i) => (
                  <div key={i}>
                    源「{e.sourceName}」拉取异常：{e.error}
                  </div>
                ))}
              </div>
            )}
            {filteredCatalog.length === 0 ? (
              <div className="empty-state">
                <span>{keyword ? "未找到匹配的插件" : "暂无可用插件"}</span>
              </div>
            ) : (
              <div className="store-list">
                {filteredCatalog.map((p) => (
                  <div key={p.id} className="store-card">
                    <div className="store-card-info">
                      <div className="store-card-title">
                        <span>{p.name}</span>
                        <span className="store-pill">v{p.version}</span>
                        <span className="store-pill">{p.sourceName}</span>
                      </div>
                      <div className="store-desc">{p.description}</div>
                      {p.permissions.length > 0 && (
                        <div className="perm-row">
                          <ShieldCheck size={12} />
                          <span>权限：{p.permissions.join(", ")}</span>
                        </div>
                      )}
                    </div>
                    <button
                      type="button"
                      className={`fluent-btn ${p.installed ? "" : "primary"}`}
                      disabled={installingId === p.id}
                      onClick={() => handleInstall(p)}
                    >
                      {p.installed ? (
                        <>
                          <Check size={13} />
                          <span>重装</span>
                        </>
                      ) : (
                        <>
                          <Download size={13} />
                          <span>
                            {installingId === p.id ? "校验中..." : "安装"}
                          </span>
                        </>
                      )}
                    </button>
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {tab === "installed" && (
          <div className="store-list">
            {filteredInstalled.length === 0 ? (
              <div className="empty-state">
                <span>{keyword ? "未找到匹配的已安装插件" : "尚未安装插件"}</span>
              </div>
            ) : (
              filteredInstalled.map((p) => (
                <div key={p.id} className="store-card">
                  <div className="store-card-info">
                    <div className="store-card-title">
                      <span>{p.name}</span>
                      <span className="store-pill">v{p.version}</span>
                      <span className="store-pill">{p.featureCount} 触发词</span>
                    </div>
                    <div className="store-desc">{p.description || p.id}</div>
                  </div>
                  <div className="store-actions">
                    <button
                      type="button"
                      className={`fluent-btn ${p.enabled ? "primary" : ""}`}
                      onClick={() => handleToggleInstalled(p.id, !p.enabled)}
                    >
                      {p.enabled ? "已启用" : "已禁用"}
                    </button>
                    <button
                      type="button"
                      className="fluent-btn danger"
                      onClick={() => handleUninstall(p.id)}
                      title="卸载插件"
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                </div>
              ))
            )}
          </div>
        )}

        {tab === "sources" && (
          <div className="store-list">
            <form className="source-form" onSubmit={handleAddSource}>
              <input
                type="text"
                className="source-input"
                placeholder="源名称"
                value={newSourceName}
                onChange={(e) => setNewSourceName(e.target.value)}
              />
              <input
                type="url"
                className="source-input url"
                placeholder="https://example.com/store.json"
                value={newSourceUrl}
                onChange={(e) => setNewSourceUrl(e.target.value)}
                required
              />
              <button type="submit" className="fluent-btn primary">
                <Plus size={13} />
                <span>添加</span>
              </button>
            </form>

            {sources.map((s) => (
              <div key={s.id} className="store-card">
                <div className="store-card-info">
                  <div className="store-card-title">
                    <Globe size={13} />
                    <span>{s.name}</span>
                  </div>
                  <div className="store-desc">{s.url}</div>
                </div>
                <div className="store-actions">
                  <button
                    type="button"
                    className={`fluent-btn ${s.enabled ? "primary" : ""}`}
                    onClick={() => handleToggleSource(s.id, !s.enabled)}
                  >
                    {s.enabled ? "启用中" : "已停用"}
                  </button>
                  <button
                    type="button"
                    className="fluent-btn danger"
                    onClick={() => handleRemoveSource(s.id)}
                    title="删除源"
                  >
                    <Trash2 size={13} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};
