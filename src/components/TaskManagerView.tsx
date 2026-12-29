import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface TaskManagerHostInfo {
  pid: number;
  memoryBytes: number;
  cpuPercent: number;
}

interface TaskManagerSidecarEntry {
  sessionId: string;
  pid: number;
  memoryBytes: number;
  cpuPercent: number;
  startedAtMs: number;
  restartPolicy?: string;
  restartCount?: number;
}

const HIGH_MEMORY_THRESHOLD_BYTES = 300 * 1024 * 1024;
const HIGH_CPU_THRESHOLD_PERCENT = 25;

interface TaskManagerWindowEntry {
  label: string;
  mode: string;
  visible: boolean;
  width: number;
  height: number;
}

interface TaskManagerPluginEntry {
  pluginId: string;
  name: string;
  version: string;
  enabled: boolean;
  autostartAllowed: boolean;
  autostartEnabled: boolean;
  autostartMode: string | null;
  status: string;
  windows: TaskManagerWindowEntry[];
  sidecars: TaskManagerSidecarEntry[];
  frameCount: number;
  frameBytes: number;
  totalMemoryBytes: number;
  totalCpuPercent: number;
}

interface TaskManagerSnapshot {
  host: TaskManagerHostInfo;
  plugins: TaskManagerPluginEntry[];
  totalSidecars: number;
  totalWindows: number;
  totalFrameBytes: number;
  sampledAtMs: number;
}

interface TaskManagerViewProps {
  filterQuery: string;
  /** 主窗口是否可见；隐藏时停止轮询，贯彻“隐藏即零唤醒” */
  active?: boolean;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function formatCpu(pct: number): string {
  if (!Number.isFinite(pct) || pct <= 0.05) return "0.0%";
  return `${pct.toFixed(1)}%`;
}

export default function TaskManagerView({ filterQuery, active = true }: TaskManagerViewProps) {
  const [snapshot, setSnapshot] = useState<TaskManagerSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busyPlugin, setBusyPlugin] = useState<string | null>(null);
  const [onlyRunning, setOnlyRunning] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const data = await invoke<TaskManagerSnapshot>("get_task_manager_snapshot");
      setSnapshot(data);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  useEffect(() => {
    if (!active) return;
    refresh();
    const timer = window.setInterval(refresh, 1500);
    return () => window.clearInterval(timer);
  }, [refresh, active]);

  const handleForceKill = useCallback(
    async (pluginId: string) => {
      setBusyPlugin(pluginId);
      try {
        await invoke("force_kill_plugin_runtime", {
          pluginId,
          disableAutostart: false,
        });
        await refresh();
      } catch (err) {
        setError(String(err));
      } finally {
        setBusyPlugin(null);
      }
    },
    [refresh]
  );

  const handleToggleAutostart = useCallback(
    async (pluginId: string, nextEnabled: boolean) => {
      setBusyPlugin(pluginId);
      try {
        await invoke("set_plugin_autostart", {
          pluginId,
          enabled: nextEnabled,
        });
        await refresh();
      } catch (err) {
        setError(String(err));
      } finally {
        setBusyPlugin(null);
      }
    },
    [refresh]
  );

  const handleFocusWindow = useCallback(async (label: string) => {
    try {
      await invoke("focus_plugin_window_by_label", { label });
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const filteredPlugins = useMemo(() => {
    const list = snapshot?.plugins ?? [];
    const q = filterQuery.trim().toLowerCase();
    return list.filter((p) => {
      if (onlyRunning && p.status !== "running" && p.status !== "warm") return false;
      if (!q) return true;
      return (
        p.name.toLowerCase().includes(q) ||
        p.pluginId.toLowerCase().includes(q) ||
        p.status.toLowerCase().includes(q)
      );
    });
  }, [snapshot, filterQuery, onlyRunning]);

  const runningCount = useMemo(
    () => (snapshot?.plugins ?? []).filter((p) => p.status === "running").length,
    [snapshot]
  );

  const warmCount = useMemo(
    () => (snapshot?.plugins ?? []).filter((p) => p.status === "warm").length,
    [snapshot]
  );

  const warningCount = useMemo(
    () =>
      (snapshot?.plugins ?? []).filter(
        (p) =>
          p.totalMemoryBytes >= HIGH_MEMORY_THRESHOLD_BYTES ||
          p.totalCpuPercent >= HIGH_CPU_THRESHOLD_PERCENT
      ).length,
    [snapshot]
  );

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        height: "100%",
        padding: "12px 16px 14px",
        gap: "12px",
        overflow: "hidden",
        color: "var(--text-primary)",
      }}
    >
      {/* 顶部宿主与全局资源概览 */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(4, minmax(0, 1fr))",
          gap: "8px",
          flexShrink: 0,
        }}
      >
        <div
          style={{
            padding: "9px 12px",
            borderRadius: "8px",
            background: "var(--surface-subtle, rgba(255,255,255,0.04))",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
          }}
        >
          <div style={{ fontSize: "11px", opacity: 0.68 }}>Lukit 宿主进程</div>
          <div style={{ fontSize: "14px", fontWeight: 600, marginTop: "2px" }}>
            {snapshot ? `PID ${snapshot.host.pid}` : "—"}
          </div>
          <div style={{ fontSize: "11px", opacity: 0.72, marginTop: "2px" }}>
            {snapshot
              ? `CPU ${formatCpu(snapshot.host.cpuPercent)} · ${formatBytes(snapshot.host.memoryBytes)}`
              : "采样中..."}
          </div>
        </div>

        <div
          style={{
            padding: "9px 12px",
            borderRadius: "8px",
            background: "var(--surface-subtle, rgba(255,255,255,0.04))",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
          }}
        >
          <div style={{ fontSize: "11px", opacity: 0.68 }}>活跃插件 / 独立窗</div>
          <div style={{ fontSize: "14px", fontWeight: 600, marginTop: "2px" }}>
            {snapshot
              ? `${runningCount} 运行${warmCount > 0 ? ` · ${warmCount} 待机` : ""}`
              : "—"}
          </div>
          <div style={{ fontSize: "11px", opacity: 0.72, marginTop: "2px" }}>
            {snapshot ? `独立窗口 ${snapshot.totalWindows} 个` : "—"}
          </div>
        </div>

        <div
          style={{
            padding: "9px 12px",
            borderRadius: "8px",
            background: "var(--surface-subtle, rgba(255,255,255,0.04))",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
          }}
        >
          <div style={{ fontSize: "11px", opacity: 0.68 }}>常驻 Sidecar 进程</div>
          <div style={{ fontSize: "14px", fontWeight: 600, marginTop: "2px" }}>
            {snapshot ? `${snapshot.totalSidecars} 个` : "—"}
          </div>
          <div style={{ fontSize: "11px", opacity: 0.72, marginTop: "2px" }}>
            每 1.5 秒自动刷新
          </div>
        </div>

        <div
          style={{
            padding: "9px 12px",
            borderRadius: "8px",
            background: "var(--surface-subtle, rgba(255,255,255,0.04))",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
          }}
        >
          <div style={{ fontSize: "11px", opacity: 0.68 }}>零拷贝帧缓存</div>
          <div style={{ fontSize: "14px", fontWeight: 600, marginTop: "2px" }}>
            {snapshot ? formatBytes(snapshot.totalFrameBytes) : "—"}
          </div>
          <div style={{ fontSize: "11px", opacity: 0.72, marginTop: "2px" }}>
            强杀插件将一并释放
          </div>
        </div>
      </div>

      {/* 工具条 */}
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "8px",
          flexShrink: 0,
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
          <button
            type="button"
            onClick={() => setOnlyRunning((v) => !v)}
            style={{
              padding: "4px 10px",
              borderRadius: "6px",
              fontSize: "12px",
              cursor: "pointer",
              border: "1px solid var(--border-subtle, rgba(255,255,255,0.12))",
              background: onlyRunning
                ? "var(--accent-soft, rgba(96,165,250,0.22))"
                : "transparent",
              color: "var(--text-primary)",
            }}
          >
            {onlyRunning ? "仅显示活跃/待机 ✓" : "仅显示活跃/待机"}
          </button>
          <span style={{ fontSize: "12px", opacity: 0.65 }}>
            共 {filteredPlugins.length} 个插件
          </span>
          {warningCount > 0 && (
            <span
              style={{
                fontSize: "11px",
                padding: "2px 7px",
                borderRadius: "999px",
                background: "rgba(245, 158, 11, 0.18)",
                color: "#fbbf24",
                border: "1px solid rgba(245, 158, 11, 0.4)",
              }}
            >
              ⚠ {warningCount} 个插件资源占用偏高
            </span>
          )}
        </div>

        <button
          type="button"
          onClick={refresh}
          style={{
            padding: "4px 10px",
            borderRadius: "6px",
            fontSize: "12px",
            cursor: "pointer",
            border: "1px solid var(--border-subtle, rgba(255,255,255,0.12))",
            background: "transparent",
            color: "var(--text-primary)",
          }}
        >
          立即刷新
        </button>
      </div>

      {error && (
        <div
          style={{
            padding: "6px 10px",
            borderRadius: "6px",
            fontSize: "12px",
            background: "rgba(239, 68, 68, 0.14)",
            color: "#f87171",
            flexShrink: 0,
          }}
        >
          {error}
        </div>
      )}

      {/* 插件运行态与进程明细列表 */}
      <div
        style={{
          flex: 1,
          minHeight: 0,
          overflowY: "auto",
          display: "flex",
          flexDirection: "column",
          gap: "8px",
          paddingRight: "2px",
        }}
      >
        {filteredPlugins.length === 0 ? (
          <div className="empty-state">
            <span>{onlyRunning ? "当前没有运行中的插件进程或独立窗口" : "未找到匹配的已安装插件"}</span>
          </div>
        ) : (
          filteredPlugins.map((plugin) => {
            const isRunning = plugin.status === "running";
            const isWarm = plugin.status === "warm";
            const canForceKill = isRunning || isWarm;
            const isBusy = busyPlugin === plugin.pluginId;
            const highMem = plugin.totalMemoryBytes >= HIGH_MEMORY_THRESHOLD_BYTES;
            const highCpu = plugin.totalCpuPercent >= HIGH_CPU_THRESHOLD_PERCENT;
            const isWarning = highMem || highCpu;
            return (
              <div
                key={plugin.pluginId}
                style={{
                  padding: "10px 12px",
                  borderRadius: "8px",
                  background: isWarning
                    ? "rgba(245, 158, 11, 0.08)"
                    : "var(--surface-subtle, rgba(255,255,255,0.035))",
                  border: isWarning
                    ? "1px solid rgba(245, 158, 11, 0.55)"
                    : isRunning
                      ? "1px solid rgba(52, 211, 153, 0.35)"
                      : isWarm
                        ? "1px solid rgba(96, 165, 250, 0.3)"
                        : "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
                  display: "flex",
                  flexDirection: "column",
                  gap: "8px",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "10px",
                  }}
                >
                  <div style={{ minWidth: 0 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
                      <span style={{ fontWeight: 600, fontSize: "13px" }}>{plugin.name}</span>
                      <span style={{ fontSize: "11px", opacity: 0.6 }}>v{plugin.version}</span>
                      <span
                        style={{
                          fontSize: "11px",
                          padding: "1px 6px",
                          borderRadius: "999px",
                          background: isRunning
                            ? "rgba(16, 185, 129, 0.18)"
                            : isWarm
                              ? "rgba(96, 165, 250, 0.16)"
                              : plugin.enabled
                                ? "rgba(148, 163, 184, 0.16)"
                                : "rgba(239, 68, 68, 0.15)",
                          color: isRunning
                            ? "#34d399"
                            : isWarm
                              ? "#60a5fa"
                              : plugin.enabled
                                ? "var(--text-secondary)"
                                : "#f87171",
                        }}
                      >
                        {isRunning
                          ? "运行中"
                          : isWarm
                            ? "待机 (热复用)"
                            : plugin.enabled
                              ? "空闲"
                              : "已停用"}
                      </span>
                      {isWarning && (
                        <span
                          style={{
                            fontSize: "11px",
                            padding: "1px 6px",
                            borderRadius: "999px",
                            background: "rgba(245, 158, 11, 0.2)",
                            color: "#fbbf24",
                          }}
                          title="触发任务管理软告警阈值（内存 ≥ 300MB 或 CPU ≥ 25%），可按需强制关闭"
                        >
                          {highMem && highCpu
                            ? "高 CPU & 内存"
                            : highMem
                              ? "高内存 >300MB"
                              : "高 CPU >25%"}
                        </span>
                      )}
                    </div>
                    <div style={{ fontSize: "11px", opacity: 0.62, marginTop: "2px" }}>
                      {plugin.pluginId} · 窗口 {plugin.windows.length} · Sidecar {plugin.sidecars.length}
                      {plugin.frameCount > 0 ? ` · 帧缓存 ${plugin.frameCount} (${formatBytes(plugin.frameBytes)})` : ""}
                      {plugin.sidecars.length > 0
                        ? ` · CPU ${formatCpu(plugin.totalCpuPercent)} · 内存 ${formatBytes(plugin.totalMemoryBytes)}`
                        : ""}
                    </div>
                  </div>

                  <div style={{ display: "flex", alignItems: "center", gap: "8px", flexShrink: 0 }}>
                    {plugin.autostartAllowed && (
                      <label
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: "5px",
                          fontSize: "12px",
                          cursor: isBusy ? "wait" : "pointer",
                          opacity: isBusy ? 0.6 : 0.9,
                        }}
                        title={`随 Lukit 静默自启动（${plugin.autostartMode || "window"} 模式）`}
                      >
                        <input
                          type="checkbox"
                          checked={plugin.autostartEnabled}
                          disabled={isBusy}
                          onChange={(e) => handleToggleAutostart(plugin.pluginId, e.target.checked)}
                        />
                        <span>自启动</span>
                      </label>
                    )}

                    <button
                      type="button"
                      disabled={!canForceKill || isBusy}
                      onClick={() => handleForceKill(plugin.pluginId)}
                      style={{
                        padding: "4px 10px",
                        borderRadius: "6px",
                        fontSize: "12px",
                        cursor: canForceKill && !isBusy ? "pointer" : "not-allowed",
                        opacity: canForceKill ? 1 : 0.4,
                        border: "1px solid rgba(239, 68, 68, 0.45)",
                        background: canForceKill ? "rgba(239, 68, 68, 0.14)" : "transparent",
                        color: canForceKill ? "#f87171" : "var(--text-secondary)",
                      }}
                    >
                      强制关闭
                    </button>
                  </div>
                </div>

                {/* 独立窗口与 Sidecar 进程明细 */}
                {(plugin.windows.length > 0 || plugin.sidecars.length > 0) && (
                  <div
                    style={{
                      display: "flex",
                      flexWrap: "wrap",
                      gap: "6px",
                      paddingTop: "4px",
                      borderTop: "1px solid var(--border-subtle, rgba(255,255,255,0.06))",
                    }}
                  >
                    {plugin.windows.map((win) => (
                      <button
                        key={win.label}
                        type="button"
                        onClick={() => handleFocusWindow(win.label)}
                        title="点击聚焦该独立窗口"
                        style={{
                          padding: "3px 8px",
                          borderRadius: "5px",
                          fontSize: "11px",
                          cursor: "pointer",
                          border: "1px solid var(--border-subtle, rgba(255,255,255,0.12))",
                          background: "rgba(96, 165, 250, 0.12)",
                          color: "var(--text-primary)",
                        }}
                      >
                        窗口 {win.mode} · {win.width}×{win.height} {win.visible ? "(可见)" : "(隐藏)"}
                      </button>
                    ))}
                    {plugin.sidecars.map((sc) => (
                      <span
                        key={sc.sessionId}
                        style={{
                          padding: "3px 8px",
                          borderRadius: "5px",
                          fontSize: "11px",
                          border: "1px solid var(--border-subtle, rgba(255,255,255,0.1))",
                          background: "rgba(168, 85, 247, 0.12)",
                          color: "var(--text-primary)",
                        }}
                      >
                        Sidecar PID {sc.pid} · CPU {formatCpu(sc.cpuPercent)} · {formatBytes(sc.memoryBytes)}
                        {(sc.restartCount ?? 0) > 0 ? ` · 已自愈重启 ${sc.restartCount} 次` : ""}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
